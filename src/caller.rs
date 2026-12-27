//! Which agent calls: the main one of a conversation, or one that it started. The program an agent runs in says it by
//! itself, each make in its own way; Claude Code only numbers its calls, and a hook tells who makes them.
//! And how long an answer may be, so that the program shows the agent all of it.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

/// How long a note is kept. The call follows it at once, or when the user has allowed it, and may be sent once more.
const KEPT: Duration = Duration::from_secs(60 * 60);

/// The most bytes of an answer that every program but Antigravity shows whole. The least is what Codex shows: 10,000 tokens, which it
/// counts as 4 bytes each (`truncation_policy` in its list of models, `approx_token_count` in its source, 0.179.0), and a few words
/// of its own stand before the answer. Claude Code shows 50,000 characters (its documentation, "MCP output limits"; tried with 2.1.358).
const SHOWN: usize = 39_000;

/// Antigravity shows 10,240 bytes (its documentation, "MCP" of the SDK; tried with 1.6.2) and puts a longer answer into a file.
const SHOWN_BY_ANTIGRAVITY: usize = 10_000;

/// The most bytes an answer may have for the program that sends this `_meta` with its call.
pub fn shown(meta: &Value) -> usize {
    if meta["antigravity.google/conversation_id"].is_string() { SHOWN_BY_ANTIGRAVITY } else { SHOWN }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Agent {
    /// The main agent, or a program that is no agent of a make known here.
    Main,
    /// One that another agent started.
    Sub,
    /// It runs in Claude Code, and no hook told of the call.
    NotTold,
}

/// What the hook of Claude Code told before a call.
struct Note {
    call: String,
    subagent: bool,
}

enum Asked {
    Keep(Note),
    Find(String, oneshot::Sender<Option<bool>>),
}

/// The notes, kept by one task.
pub struct Notes(mpsc::UnboundedSender<Asked>);

impl Notes {
    pub fn new() -> Self {
        let (asked, mut queue) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut kept = Kept::default();
            while let Some(asked) = queue.recv().await {
                match asked {
                    Asked::Keep(note) => kept.keep(note, Instant::now()),
                    // Nobody may be waiting for it any more.
                    Asked::Find(call, answer) => drop(answer.send(kept.subagent.get(&call).copied())),
                }
            }
        });
        Self(asked)
    }

    /// Keeps what counts of a hook's request; all else in it is passed over.
    pub fn keep(&self, body: &str) -> Result<(), String> {
        let told: Value = serde_json::from_str(body).map_err(|e| format!("not JSON: {e}"))?;
        let call = told["tool_use_id"].as_str().ok_or("not the note of a PreToolUse hook: tool_use_id is missing")?.to_string();
        let subagent = told["agent_id"].is_string();
        self.0.send(Asked::Keep(Note { call, subagent })).map_err(|_| "nobody keeps notes".into())
    }

    /// Which agent calls, by the `_meta` of its call.
    pub async fn agent(&self, meta: &Value) -> Agent {
        let codex = &meta["x-codex-turn-metadata"];
        let started_by_another = codex["parent_thread_id"].is_string()
            || codex["turn_trigger"] == "exec"
            || meta["antigravity.google/parent_conversation_id"].is_string();
        let subagent = match meta["claudecode/toolUseId"].as_str() {
            Some(call) => self.find(call).await,
            None => Some(started_by_another),
        };
        match subagent {
            Some(true) => Agent::Sub,
            Some(false) => Agent::Main,
            None => Agent::NotTold,
        }
    }

    async fn find(&self, call: &str) -> Option<bool> {
        let (answer, answered) = oneshot::channel();
        self.0.send(Asked::Find(call.to_string(), answer)).ok()?;
        answered.await.ok()?
    }
}

impl Agent {
    /// Why this agent does not change memories. The one place that decides it.
    pub fn refused(self) -> Option<&'static str> {
        match self {
            Self::Main => None,
            Self::Sub => Some(
                "Only the main agent changes memories; one that it started looks them up. Tell the agent that started you \
                 what should be saved or changed, in the words of who said it, and when that was.",
            ),
            Self::NotTold => Some(
                "Nothing was changed: only the main agent changes memories, and Claude Code does not say by itself which \
                 agent calls. In its settings.json the entry for this server is missing under hooks, PreToolUse: matcher \
                 \"mcp__<its name>__.*\", type \"http\", url of this server with /caller in place of /mcp, and its token. \
                 deploy/install.sh of Tabula puts it there. Tell the user; what only reads works without it.",
            ),
        }
    }
}

#[derive(Default)]
struct Kept {
    /// Whether a subagent makes the call.
    subagent: HashMap<String, bool>,
    /// The calls, the oldest first, each with its time.
    order: VecDeque<(Instant, String)>,
}

impl Kept {
    fn keep(&mut self, note: Note, now: Instant) {
        while let Some((at, call)) = self.order.front()
            && now.duration_since(*at) > KEPT
        {
            self.subagent.remove(call);
            self.order.pop_front();
        }
        self.order.push_back((now, note.call.clone()));
        self.subagent.insert(note.call, note.subagent);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn each_make_says_which_agent_calls() {
        let notes = Notes::new();
        notes.keep(r#"{"tool_use_id": "a", "session_id": "s", "tool_input": {"text": "t"}}"#).unwrap();
        notes.keep(r#"{"tool_use_id": "b", "session_id": "s", "agent_id": "x"}"#).unwrap();
        assert!(notes.keep(r#"{"session_id": "s"}"#).unwrap_err().contains("tool_use_id"));
        assert!(notes.keep("no").is_err());
        for (meta, agent) in [
            (json!({"claudecode/toolUseId": "a"}), Agent::Main),
            (json!({"claudecode/toolUseId": "a"}), Agent::Main), // sent once more
            (json!({"claudecode/toolUseId": "b"}), Agent::Sub),
            (json!({"claudecode/toolUseId": "c"}), Agent::NotTold),
            (json!({"x-codex-turn-metadata": {"thread_id": "1"}}), Agent::Main),
            (json!({"x-codex-turn-metadata": {"thread_id": "2", "parent_thread_id": "1"}}), Agent::Sub),
            (json!({"x-codex-turn-metadata": {"thread_id": "3", "turn_trigger": "user"}}), Agent::Main),
            (json!({"x-codex-turn-metadata": {"thread_id": "4", "turn_trigger": "exec"}}), Agent::Sub),
            (json!({"antigravity.google/conversation_id": "1"}), Agent::Main),
            (json!({"antigravity.google/conversation_id": "2", "antigravity.google/parent_conversation_id": "1"}), Agent::Sub),
            (Value::Null, Agent::Main),
        ] {
            assert_eq!(notes.agent(&meta).await, agent, "{meta}");
        }
    }

    #[test]
    fn an_answer_is_as_long_as_the_program_shows() {
        assert!(shown(&json!({"antigravity.google/conversation_id": "1"})) < 10_240);
        for meta in [json!({"claudecode/toolUseId": "a"}), json!({"x-codex-turn-metadata": {"thread_id": "1"}}), Value::Null] {
            assert!((30_000..40_000).contains(&shown(&meta)), "{meta}");
        }
    }

    #[test]
    fn a_note_goes_after_its_time() {
        let note = |call: &str| Note { call: call.into(), subagent: false };
        let (mut kept, start) = (Kept::default(), Instant::now());
        kept.keep(note("one"), start);
        kept.keep(note("two"), start + KEPT);
        assert_eq!(kept.subagent.len(), 2);
        kept.keep(note("three"), start + KEPT + Duration::from_secs(1));
        assert!(!kept.subagent.contains_key("one") && kept.subagent.len() == 2 && kept.order.len() == 2);
    }
}
