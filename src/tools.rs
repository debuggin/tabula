//! The seven tools: what an agent reads about each, and what each does.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::embed::Embedder;
use crate::store::{Change, Hit, Memory, New, Store, first_line};

/// The kinds of link an agent can make.
const KINDS: [&str; 7] = ["refines", "corrects", "depends-on", "implements", "part-of", "generalises", "related"];

/// The tools that change nothing: all that a read-only token may use.
pub const READING: [&str; 3] = ["recall", "read", "list"];

pub struct Tools {
    pub store: Store,
    pub embedder: Embedder,
}

/// What the tools say about themselves (MCP `tools/list`).
pub fn descriptions() -> Vec<Value> {
    let id = json!({"type": "string", "description": "The memory's id, or as much of its beginning as names one memory"});
    let project = |what: &str| json!({"type": "string", "description": what});
    let pinned = json!({"type": "boolean", "description": "Marks a memory that matters all the time; list can show only these"});
    let source = json!({"type": "string", "description": "Where it comes from: who said it, when, in which session or file"});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
            "annotations": {"readOnlyHint": READING.contains(&name)},
        })
    };
    vec![
        tool(
            "recall",
            "Looks up what is known: decisions, rules, lessons and facts. Give one plain question for each thing you want to know, for example [\"may I use a lock here?\", \"who may push?\"]; each is searched alone, by meaning, and gets its own answers. A question about several things at once finds little.",
            json!({
                "questions": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "One subject in each"},
                "exact": {"type": "boolean", "description": "Search for the words themselves instead of the meaning: a name, a number, a quote"},
                "project": project("Search in this project; without it in your own, or in all when your settings name none"),
                "limit": {"type": "integer", "minimum": 1, "description": "The most answers for each question (10)"},
            }),
            &["questions"],
        ),
        tool(
            "read",
            "One memory whole: its text, where it comes from, its links, and what happened to it, also when it was replaced or forgotten.",
            json!({
                "id": id,
                "old_texts": {"type": "boolean", "description": "Give the texts it had before in full, not only their first lines"},
            }),
            &["id"],
        ),
        tool(
            "remember",
            "Saves a memory: one thing in one memory, its first line saying it plainly. When it takes the place of memories there are, name them in replaces: they are no longer found, stay in the history, and their project, pin and links pass to the new one.",
            json!({
                "text": {"type": "string"},
                "replaces": {"type": "array", "items": {"type": "string"}, "description": "The ids of the memories it takes the place of"},
                "reason": {"type": "string", "description": "Why it replaces them"},
                "source": source,
                "project": project("The project it belongs to; without it your own"),
                "pinned": pinned,
            }),
            &["text"],
        ),
        tool(
            "change",
            "Changes a memory, which keeps its id. The old text goes to its history. Give only what changes.",
            json!({
                "id": id,
                "text": {"type": "string", "description": "The whole new text"},
                "reason": {"type": "string", "description": "Why it changes"},
                "source": source,
                "project": project("Move it to this project"),
                "pinned": pinned,
            }),
            &["id"],
        ),
        tool(
            "forget",
            "Takes a memory out of what is found, with the reason. Its text stays in the history. For one that is outdated, use remember with replaces.",
            json!({"id": id, "reason": {"type": "string", "description": "Why it no longer holds"}}),
            &["id", "reason"],
        ),
        tool(
            "link",
            "Says how two memories belong together. It reads as a sentence: from refines to.",
            json!({"from": id, "kind": {"type": "string", "enum": KINDS}, "to": id}),
            &["from", "kind", "to"],
        ),
        tool(
            "list",
            "Goes through all memories page by page, the newest first, for a sweep over everything. To find something, use recall.",
            json!({
                "project": project("Only this project; without it your own, or all when your settings name none"),
                "pinned": {"type": "boolean", "description": "Only the pinned ones, or only the others"},
                "offset": {"type": "integer", "minimum": 0, "description": "How many to pass over (0)"},
                "limit": {"type": "integer", "minimum": 1, "description": "How many to show (100)"},
            }),
            &[],
        ),
    ]
}

/// The arguments of one call. Each is taken by its name; one that is left over is unknown to the tool.
struct Arguments(Map<String, Value>);

impl Arguments {
    fn text(&mut self, name: &str) -> Result<Option<String>, String> {
        match self.0.remove(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s)),
            Some(Value::String(_)) => Err(format!("{name} is empty")),
            Some(_) => Err(format!("{name} must be a text")),
        }
    }

    fn needed(&mut self, name: &str) -> Result<String, String> {
        self.text(name)?.ok_or_else(|| format!("{name} is missing"))
    }

    fn texts(&mut self, name: &str) -> Result<Vec<String>, String> {
        let wrong = || format!("{name} must be a list of texts, none of them empty");
        match self.0.remove(name) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => {
                items.iter().map(|i| i.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string).ok_or_else(wrong)).collect()
            }
            Some(_) => Err(wrong()),
        }
    }

    fn flag(&mut self, name: &str) -> Result<Option<bool>, String> {
        match self.0.remove(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(b)),
            Some(_) => Err(format!("{name} must be true or false")),
        }
    }

    fn number(&mut self, name: &str, least: usize) -> Result<Option<usize>, String> {
        match self.0.remove(name) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => match v.as_u64().map(|n| n as usize) {
                Some(n) if n >= least => Ok(Some(n)),
                _ => Err(format!("{name} must be a whole number from {least} on")),
            },
        }
    }

    fn done(self) -> Result<(), String> {
        match self.0.keys().next() {
            None => Ok(()),
            Some(_) => Err(format!("unknown: {}", self.0.keys().cloned().collect::<Vec<_>>().join(", "))),
        }
    }
}

impl Tools {
    /// Runs a tool for an agent whose settings name `own_project`; none when there is no such tool.
    pub fn call(&self, name: &str, arguments: Map<String, Value>, own_project: Option<&str>) -> Option<Result<String, String>> {
        let given = Arguments(arguments);
        Some(match name {
            "recall" => self.recall(given, own_project),
            "read" => self.read(given),
            "remember" => self.remember(given, own_project),
            "change" => self.change(given),
            "forget" => self.forget(given),
            "link" => self.link(given),
            "list" => self.list(given, own_project),
            _ => return None,
        })
    }

    /// The project to look in. One that no memory is in is refused, so that a slip does not look like an empty answer.
    fn known_project(&self, given: Option<String>, own: Option<&str>) -> Result<Option<String>, String> {
        let Some(project) = given.or_else(|| own.map(str::to_string)) else { return Ok(None) };
        let known = self.store.projects()?;
        if known.contains(&project) {
            return Ok(Some(project));
        }
        Err(format!("no memory is in a project {project}; there are: {}", known.join(", ")))
    }

    fn recall(&self, mut given: Arguments, own: Option<&str>) -> Result<String, String> {
        let questions = given.texts("questions")?;
        let exact = given.flag("exact")?.unwrap_or(false);
        let project = given.text("project")?;
        let limit = given.number("limit", 1)?.unwrap_or(10);
        given.done()?;
        if questions.is_empty() {
            return Err("questions is missing: a list with one question for each thing you want to know".into());
        }
        let project = self.known_project(project, own)?;
        let mut told: HashMap<String, usize> = HashMap::new();
        let mut answer = Vec::new();
        for (n, question) in questions.iter().enumerate() {
            let hits = match exact {
                true => self.store.by_words(question, project.as_deref(), limit)?,
                false => self.store.by_meaning(&self.embedder.embed(question)?, project.as_deref(), limit)?,
            };
            answer.push(format!("## {}. {question}", n + 1));
            if hits.is_empty() {
                answer.push("nothing found".into());
            }
            for Hit { memory, score } in hits {
                let mut head = memory.id.clone();
                if let Some(score) = score {
                    head.push_str(&format!(" {score:.2}"));
                }
                if project.is_none() {
                    head.push_str(&format!(" {}", memory.project.as_deref().unwrap_or("no project")));
                }
                let first = *told.entry(memory.id).or_insert(n);
                answer.push(if first == n { format!("{head} | {}", memory.text) } else { format!("{head} | see question {}", first + 1) });
            }
        }
        Ok(answer.join("\n"))
    }

    fn read(&self, mut given: Arguments) -> Result<String, String> {
        let id = given.needed("id")?;
        let old_texts = given.flag("old_texts")?.unwrap_or(false);
        given.done()?;
        let id = self.store.find(&id)?;
        let (memory, links, events) = self.store.read(&id)?;
        let mut answer = vec![format!("{}\ncreated {}", head(&memory), memory.created_at)];
        answer.extend(memory.source.map(|s| format!("source: {s}")));
        answer.push(memory.text);
        if !links.is_empty() {
            answer.push("\nLinks:".into());
        }
        for link in links {
            let other = format!("{} | {}", head(&link.other), first_line(&link.other.text));
            answer.push(if link.outgoing { format!("this {} {other}", link.kind) } else { format!("{} this: {other}", link.kind) });
        }
        if !events.is_empty() {
            answer.push("\nHistory:".into());
        }
        for event in events {
            let mut line = match (&event.other_id, event.memory_id == id) {
                (Some(other), true) => format!("{} {} by {other}", event.at, event.event),
                (Some(_), false) => format!("{} {}: {}", event.at, event.event, event.memory_id),
                (None, _) => format!("{} {}", event.at, event.event),
            };
            line.extend(event.reason.map(|r| format!(" | {r}")));
            line.extend(
                event.old_text.map(|t| if old_texts { format!("\nold text:\n{t}") } else { format!("\nold text: {}", first_line(&t)) }),
            );
            answer.push(line);
        }
        Ok(answer.join("\n"))
    }

    fn remember(&self, mut given: Arguments, own_project: Option<&str>) -> Result<String, String> {
        let text = given.needed("text")?;
        let replaces = given.texts("replaces")?;
        let (reason, source, project) = (given.text("reason")?, given.text("source")?, given.text("project")?);
        let pinned = given.flag("pinned")?;
        given.done()?;
        if reason.is_some() && replaces.is_empty() {
            return Err("reason says why memories are replaced: name them in replaces".into());
        }
        let mut replaces = replaces.iter().map(|id| self.store.find(id)).collect::<Result<Vec<_>, _>>()?;
        replaces.sort();
        replaces.dedup();
        let known = self.store.projects()?;
        let stored = self.store.remember(&New {
            text: &text,
            embedding: &self.embedder.embed(&text)?,
            project: project.as_deref(),
            own_project,
            pinned,
            source: source.as_deref(),
            replaces: &replaces,
            reason: reason.as_deref(),
        })?;
        let mut answer = format!("saved {}", self.place(&stored, &known));
        if !replaces.is_empty() {
            answer.push_str(&format!(", in the place of {}", replaces.join(", ")));
        }
        Ok(answer)
    }

    fn change(&self, mut given: Arguments) -> Result<String, String> {
        let id = given.needed("id")?;
        let (text, reason) = (given.text("text")?, given.text("reason")?);
        let (source, project) = (given.text("source")?, given.text("project")?);
        let pinned = given.flag("pinned")?;
        given.done()?;
        let id = self.store.find(&id)?;
        let embedding = text.as_deref().map(|t| self.embedder.embed(t)).transpose()?;
        let known = self.store.projects()?;
        let changed = self.store.change(
            &id,
            &Change {
                text: text.as_deref().zip(embedding.as_deref()),
                project: project.as_deref(),
                pinned,
                source: source.as_deref(),
                reason: reason.as_deref(),
            },
        )?;
        Ok(format!("changed {}", self.place(&changed, &known)))
    }

    /// The memory's id and where it is. A project that is new is called so, since it may be a slip.
    fn place(&self, memory: &Memory, known: &[String]) -> String {
        let new = memory.project.as_ref().is_some_and(|p| !known.contains(p));
        format!("{}{}", head(memory), if new { " (a new project)" } else { "" })
    }

    fn forget(&self, mut given: Arguments) -> Result<String, String> {
        let (id, reason) = (given.needed("id")?, given.needed("reason")?);
        given.done()?;
        let id = self.store.find(&id)?;
        self.store.forget(&id, &reason)?;
        Ok(format!("forgotten {id}"))
    }

    fn link(&self, mut given: Arguments) -> Result<String, String> {
        let (from, kind, to) = (given.needed("from")?, given.needed("kind")?, given.needed("to")?);
        given.done()?;
        if !KINDS.contains(&kind.as_str()) {
            return Err(format!("kind must be one of {}", KINDS.join(", ")));
        }
        let (from, to) = (self.store.find(&from)?, self.store.find(&to)?);
        let new = self.store.link(&from, &to, &kind)?;
        Ok(format!("{}{from} {kind} {to}", if new { "linked: " } else { "linked already: " }))
    }

    fn list(&self, mut given: Arguments, own: Option<&str>) -> Result<String, String> {
        let (project, pinned) = (given.text("project")?, given.flag("pinned")?);
        let (offset, limit) = (given.number("offset", 0)?.unwrap_or(0), given.number("limit", 1)?.unwrap_or(100));
        given.done()?;
        let project = self.known_project(project, own)?;
        let (page, total) = self.store.list(project.as_deref(), pinned, offset, limit)?;
        let end = offset + page.len();
        let mut answer = vec![format!("{total} memories, here {} from offset {offset}", page.len())];
        answer.extend(page.iter().map(|m| format!("{} | {}", head(m), m.text)));
        if end < total {
            answer.push(format!("{} more: offset {end}", total - end));
        }
        Ok(answer.join("\n"))
    }
}

/// `<id> <project>`, and what else sets the memory apart.
fn head(memory: &Memory) -> String {
    let mut head = format!("{} {}", memory.id, memory.project.as_deref().unwrap_or("no project"));
    if memory.pinned {
        head.push_str(" pinned");
    }
    if let Some(at) = &memory.gone_at {
        head.push_str(&format!(" gone since {at}"));
    }
    head
}
