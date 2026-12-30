//! The seven tools: what an agent reads about each, and what each does.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::broad::{self, Broad};
use crate::embed::Embedder;
use crate::mcp::fence;
use crate::store::{Change, Hit, Memory, New, Owner, Place, Store, first_line};
use crate::wrong::Wrong;

/// How long a memory is meant to be, and the most characters it may have.
///
/// An agent can't count characters while it writes, but it can aim at a size in words. So it is told about 120 words, and only a
/// text well past that is refused; were both the same size, every near miss would be a failed call. A word of our memories has
/// 5.9 characters on average and 7.2 at the densest, so 120 words are at most about 864 characters. All 44 texts that an earlier
/// limit of 720 refused in three days had 722 to 835, and would have passed. The refusal names the words and never the
/// characters, since a limit that is named becomes the size that is aimed at, and the texts pile up just below it.
const WORDS: usize = 120;
const MOST: usize = 880;

/// From this likeness on a memory is named to the one who saves another: three in four of the memories that were later
/// made into one were at least this alike.
const VERY_NEAR: f32 = 0.70;

/// From this likeness on the nearest memory is read beside a new one, to see whether both say the same. Every pair of
/// memories that were later made into one was more alike than this.
const COMPARED: f32 = 0.55;

/// The tools that change nothing: all that a read-only token may use.
pub const READING: [&str; 3] = ["recall", "read", "list"];

/// The one change that does nothing when the same call comes a second time.
const SAFE_TO_REPEAT: &str = "link";

pub struct Tools {
    pub store: Owner,
    pub embedder: Embedder,
    pub broad: Broad,
}

/// What the tools say about themselves (MCP `tools/list`). Claude Code and Antigravity show an agent only their names at first,
/// unless a tool has the mark `alwaysLoad`.
pub fn descriptions() -> Vec<Value> {
    let id = json!({"type": "string", "description": "The memory's id"});
    let project = |what: &str| json!({"type": "string", "description": what});
    let global = |what: &str| json!({"type": "boolean", "description": what});
    let replaces = json!({"type": "array", "items": {"type": "string"}, "description": "The ids of the memories it takes the place of"});
    let source = json!({"type": "string", "description": "Where it comes from: who said it, when, in which session or file"});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
            "annotations": {"readOnlyHint": READING.contains(&name), "idempotentHint": READING.contains(&name) || name == SAFE_TO_REPEAT},
            "_meta": {"anthropic/alwaysLoad": true, "antigravity/alwaysLoad": true},
        })
    };
    vec![
        tool(
            "recall",
            "Looks up what is known: decisions, rules, lessons and facts. Take it before you decide, change, delete, hand over or answer something: what you are about to do may have been settled already. Give one plain question for each thing you want to know, for example [\"may I use a lock here?\", \"who may push?\"]; each is searched alone, by meaning, and gets its own answers. A rule that holds everywhere speaks of what is done and not of where, so ask about the act by itself as well. All projects are searched, and each memory says where it holds: in the project it names, or, marked global, in every one. Where a global one and a project's own differ, the project's holds there.",
            json!({
                "questions": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "One subject in each"},
                "exact": {"type": "boolean", "description": "Search for the words themselves instead of the meaning: a name, a number, a quote"},
                "project": project("Only this project's memories and the global ones"),
                "limit": {"type": "integer", "minimum": 1, "description": "The most answers for each question (10)"},
            }),
            &["questions"],
        ),
        tool(
            "read",
            "Memories whole, each with its text, where it comes from, its links, and what happened to it, also when it was replaced or forgotten. Give all ids you want to read in one call.",
            json!({
                "ids": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "The ids of the memories"},
                "old_texts": {"type": "boolean", "description": "Give the texts it had before in full, not only their first lines"},
            }),
            &["ids"],
        ),
        tool(
            "remember",
            "Saves a memory: one thing in one memory, its first line saying it plainly. When it takes the place of memories there are, name them in replaces: they are no longer found, stay in the history, and their place and links pass to the new one. The answer says so when it is probably a duplicate, and names memories that are very near it.",
            json!({
                "text": {"type": "string", "description": format!("The memory, in about {WORDS} words at most")},
                "replaces": replaces,
                "reason": {"type": "string", "description": "Why it replaces them"},
                "source": source,
                "global": global("true: it holds in every project, not only in yours"),
                "project": project("The project it belongs to. Without it, it goes where the memories nearest to it are, and the answer says so when that is not your project"),
            }),
            &["text"],
        ),
        tool(
            "change",
            "Changes a memory, which keeps its id. The old text goes to its history. Give only what changes. Give old and new to change one passage. To make several memories into one, change one of them and name the others in replaces.",
            json!({
                "id": id,
                "old": {"type": "string", "description": "One passage of the memory, exactly as it stands there, to change it alone"},
                "new": {"type": "string", "description": "What stands there instead"},
                "replaces": replaces,
                "reason": {"type": "string", "description": "Why it changes"},
                "source": source,
                "global": global("true: it now holds in every project; false: only in one, yours unless project names another"),
                "project": project("Move it to this project"),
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
            "Ties two memories that belong together; read shows each with the other. Tie a project's exception to the global memory it departs from: recall then shows it there.",
            json!({"id": id, "to": id}),
            &["id", "to"],
        ),
        tool(
            "list",
            "Goes through all memories page by page, the newest first, for a sweep over everything. To find something, use recall.",
            json!({
                "project": project("What is seen from this project; without it from your own, or all when your settings name none"),
                "global": global("true: only the global ones; false: only the others"),
                "offset": {"type": "integer", "minimum": 0, "description": "How many to pass over (0)"},
                "limit": {"type": "integer", "minimum": 1, "description": "The most to show (100)"},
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

    fn passage(&mut self) -> Result<Option<(String, String)>, String> {
        if self.0.contains_key("text") {
            return Err("change takes no text: give old and new to change one passage".into());
        }
        match (self.0.remove("old"), self.0.remove("new")) {
            (None, None) => Ok(None),
            (Some(Value::String(old)), Some(Value::String(new))) => Ok(Some((old, new))),
            (None, _) | (_, None) => Err("old and new: they go together: the passage as it stands, and what stands there instead".into()),
            (Some(Value::String(_)), _) => Err("new must be a text".into()),
            _ => Err("old must be a text".into()),
        }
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
    /// Runs a tool for an agent whose settings name `own_project` and whose program shows it an answer of up to `most` bytes; none
    /// when there is no such tool.
    pub async fn call(
        &self,
        name: &str,
        arguments: Map<String, Value>,
        own_project: Option<&str>,
        most: usize,
    ) -> Option<Result<String, Wrong>> {
        let given = Arguments(arguments);
        let own_project = own_project.map(str::to_string);
        Some(match name {
            "recall" => self.recall(given, most).await,
            "read" => self.read(given, most).await,
            "remember" => self.remember(given, own_project).await,
            "change" => self.change(given, own_project).await,
            "forget" => self.forget(given).await,
            "link" => self.link(given).await,
            "list" => self.list(given, own_project, most).await,
            _ => return None,
        })
    }

    async fn recall(&self, mut given: Arguments, most: usize) -> Result<String, Wrong> {
        let questions = given.texts("questions")?;
        let exact = given.flag("exact")?.unwrap_or(false);
        let project = given.text("project")?;
        let limit = given.number("limit", 1)?.unwrap_or(10);
        given.done()?;
        if questions.is_empty() {
            return Err("questions is missing: a list with one question for each thing you want to know".into());
        }
        let vectors = if exact { None } else { Some(self.embedder.questions(&questions).await?) };
        self.store.with(move |store| recalled(store, &questions, vectors.as_deref(), project, limit, most)).await
    }

    async fn read(&self, mut given: Arguments, most: usize) -> Result<String, Wrong> {
        let mut ids = given.texts("ids")?;
        // Hooks and older callers give one by itself.
        ids.extend(given.text("id")?);
        let old_texts = given.flag("old_texts")?.unwrap_or(false);
        given.done()?;
        if ids.is_empty() {
            return Err("ids is missing: a list with the id of each memory you want to read".into());
        }
        self.store.with(move |store| read(store, &ids, old_texts, most)).await
    }

    /// Refuses a text that makes no good memory, and says everything that is wrong with it.
    async fn check(&self, text: &str) -> Result<(), Wrong> {
        // A text that is short enough can always be asked about.
        let several = text.len() <= broad::LONGEST
            && self.broad.holds_several(text).await.map_err(|e| Wrong::Broke(format!("Nothing was saved: {e}")))?;
        Ok(judged(text, several)?)
    }

    async fn remember(&self, mut given: Arguments, own_project: Option<String>) -> Result<String, Wrong> {
        let text = given.needed("text")?;
        let replaces = given.texts("replaces")?;
        let (reason, source) = (given.text("reason")?, given.text("source")?);
        let (global, project) = (given.flag("global")?, given.text("project")?);
        given.done()?;
        if reason.is_some() && replaces.is_empty() {
            return Err("reason says why memories are replaced: name them in replaces".into());
        }
        self.check(&text).await?;
        let embedding = self.embedder.memories(&[&text]).await?.remove(0);
        let new = text.clone();
        let (mut answer, id, mut near) = self
            .store
            .with(move |store| {
                let told = project.is_some() || global == Some(true) || !replaces.is_empty();
                let picked = if told { None } else { store.nearest_project(&embedding, own_project.as_deref())? };
                let place = given_place(global, project.as_deref().or(picked.as_deref()), own_project.as_deref())?;
                let replaces = replaced(store, &replaces)?;
                let known = store.projects()?;
                let stored = store.remember(&New {
                    text: &text,
                    embedding: &embedding,
                    place,
                    own_project: own_project.as_deref(),
                    source: source.as_deref(),
                    replaces: &replaces,
                    reason: reason.as_deref(),
                })?;
                let answer = match picked.filter(|picked| own_project.as_ref() != Some(picked)) {
                    Some(picked) => elsewhere(&stored, &picked, own_project.as_deref()),
                    None => format!("saved {}{}", at(&stored, &known), instead_of(&replaces)),
                };
                let mut near = store.by_meaning(&embedding, stored.project.as_deref().or(own_project.as_deref()), 4)?;
                near.retain(|hit| hit.memory.id != stored.id);
                Ok::<_, Wrong>((answer, stored.id, near))
            })
            .await?;
        // The memory is saved, whatever becomes of this.
        if near.first().is_some_and(|hit| hit.score >= Some(COMPARED)) {
            match self.broad.says_the_same(&new, &near[0].memory.text).await {
                Ok(same) if same > broad::MAY_BE_THE_SAME => answer.push_str(&twice(&id, &near.remove(0).memory)),
                Ok(_) => {}
                Err(e) => answer.push_str(&format!("\nWhether it was there already could not be found out: {e}")),
            }
        }
        answer.push_str(&beside(&id, &near));
        Ok(answer)
    }

    async fn change(&self, mut given: Arguments, own_project: Option<String>) -> Result<String, Wrong> {
        let passage = given.passage()?;
        let id = given.needed("id")?;
        let (reason, source) = (given.text("reason")?, given.text("source")?);
        let replaces = given.texts("replaces")?;
        let (global, project) = (given.flag("global")?, given.text("project")?);
        given.done()?;
        let (id, passage) = self
            .store
            .with(move |store| {
                let id = store.find(&id)?;
                let passage = passage.map(|(old, new)| store.passage(&id, &old, &new)).transpose()?;
                Ok::<_, Wrong>((id, passage))
            })
            .await?;
        let passage = match passage {
            Some(passage) => {
                self.check(&passage.text).await?;
                let vector = self.embedder.memories(&[&passage.text]).await?.remove(0);
                Some((passage, vector))
            }
            None => None,
        };
        self.store
            .with(move |store| {
                let place = given_place(global, project.as_deref(), own_project.as_deref())?;
                let replaces = replaced(store, &replaces)?;
                let known = store.projects()?;
                let changed = store.change(
                    &id,
                    &Change {
                        passage: passage.as_ref().map(|(passage, vector)| (passage, vector.as_slice())),
                        place,
                        source: source.as_deref(),
                        replaces: &replaces,
                        reason: reason.as_deref(),
                    },
                )?;
                Ok(format!("changed {}{}", at(&changed, &known), instead_of(&replaces)))
            })
            .await
    }

    async fn forget(&self, mut given: Arguments) -> Result<String, Wrong> {
        let (id, reason) = (given.needed("id")?, given.needed("reason")?);
        given.done()?;
        self.store
            .with(move |store| {
                let id = store.find(&id)?;
                store.forget(&id, &reason)?;
                Ok(format!("forgotten {id}"))
            })
            .await
    }

    async fn link(&self, mut given: Arguments) -> Result<String, Wrong> {
        let (id, to) = (given.needed("id")?, given.needed("to")?);
        given.done()?;
        self.store
            .with(move |store| {
                let (id, to) = (store.find(&id)?, store.find(&to)?);
                let new = store.link(&id, &to)?;
                Ok(format!("{} {id} and {to}", if new { "linked" } else { "linked already:" }))
            })
            .await
    }

    async fn list(&self, mut given: Arguments, own: Option<String>, most: usize) -> Result<String, Wrong> {
        let (project, global) = (given.text("project")?, given.flag("global")?);
        let (offset, limit) = (given.number("offset", 0)?.unwrap_or(0), given.number("limit", 1)?.unwrap_or(100));
        given.done()?;
        self.store
            .with(move |store| {
                let mut answer = Vec::new();
                let project = view(store, project, own.as_deref(), &mut answer)?;
                let (page, total) = store.list(project.as_deref(), global, offset, limit)?;
                Ok(listed(&answer, page, offset, total, most))
            })
            .await
    }
}

/// Each memory whole, in the order asked. One that is not there is named in its place and holds back none of the others. As the
/// agent gets it, with the fence, the answer has at most `most` bytes, but never less than the first; what has no room is named.
fn read(store: &Store, ids: &[String], old_texts: bool, most: usize) -> Result<String, Wrong> {
    if let [id] = ids {
        return whole(store, id, old_texts);
    }
    let mut answer = String::new();
    for (n, id) in ids.iter().enumerate() {
        let between = if n > 0 { "\n" } else { "" };
        let one = format!("{between}## {}. {id}\n{}", n + 1, whole(store, id, old_texts).unwrap_or_else(|why| why.to_string()));
        let left_out = |from: usize| match &ids[from..] {
            [] => String::new(),
            ids => format!("\nLeft out, to be read in another call: {}", ids.join(", ")),
        };
        if n > 0 && fence(&format!("{answer}{one}{}", left_out(n + 1))).len() > most {
            return Ok(answer + &left_out(n));
        }
        answer.push_str(&one);
    }
    Ok(answer)
}

/// A memory with where it comes from, its links and its history.
fn whole(store: &Store, id: &str, old_texts: bool) -> Result<String, Wrong> {
    let id = store.find(id)?;
    let (memory, links, events) = store.read(&id)?;
    let mut answer = vec![format!("{}\ncreated {}", head(&memory), memory.created_at)];
    answer.extend(memory.source.map(|s| format!("source: {s}")));
    answer.push(memory.text);
    if !links.is_empty() {
        answer.push("\nLinks:".into());
    }
    answer.extend(links.iter().map(|other| format!("{} | {}", head(other), first_line(&other.text))));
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

/// What each question finds, by the meaning when it has a vector and by the words themselves otherwise. All projects are
/// searched unless one is named. As the agent gets it, with the fence, the answer has at most `most` bytes.
fn recalled(
    store: &Store,
    questions: &[String],
    vectors: Option<&[Vec<f32>]>,
    project: Option<String>,
    limit: usize,
    most: usize,
) -> Result<String, Wrong> {
    let mut answer = Vec::new();
    let project = view(store, project, None, &mut answer)?;
    let mut found = Vec::new();
    for (n, question) in questions.iter().enumerate() {
        let hits = match vectors {
            None => store.by_words(question, project.as_deref(), limit)?,
            Some(vectors) => store.by_meaning(&vectors[n], project.as_deref(), limit)?,
        };
        let mut finds = Vec::new();
        for Hit { memory, score } in hits {
            let score = score.map(|score| format!(" {score:.2}")).unwrap_or_default();
            let mut rest = memory.text.clone();
            if memory.project.is_none() {
                for own in store.linked_in(project.as_deref(), &memory)? {
                    rest.push_str(&format!("\n  linked to it in {}: {} | {}", place(&own), own.id, first_line(&own.text)));
                }
            }
            finds.push(Find { head: format!("{}{score} {}", memory.id, place(&memory)), id: memory.id, rest });
        }
        found.push((question.as_str(), finds));
    }
    let all: Vec<usize> = found.iter().map(|(_, finds)| finds.len()).collect();
    let whole = told(&answer, &found, &all);
    if fence(&whole).len() <= most {
        return Ok(whole);
    }
    // Too long: in turns each question gets its next best, until none has one that fits.
    let mut kept = vec![0; found.len()];
    let mut open: Vec<usize> = (0..found.len()).collect();
    while !open.is_empty() {
        open.retain(|&n| {
            if kept[n] == all[n] {
                return false;
            }
            kept[n] += 1;
            let fits = fence(&told(&answer, &found, &kept)).len() <= most;
            kept[n] -= usize::from(!fits);
            fits
        });
    }
    Ok(told(&answer, &found, &kept))
}

/// A memory that a question finds: what it is known by there, and its text with what is linked to it.
struct Find {
    id: String,
    head: String,
    rest: String,
}

/// The answer with the first `kept` of what each question finds. A memory is told where it comes first, and only named after that.
fn told(before: &[String], found: &[(&str, Vec<Find>)], kept: &[usize]) -> String {
    let mut answer = before.to_vec();
    let mut told: HashMap<&str, usize> = HashMap::new();
    for (n, ((question, finds), &kept)) in found.iter().zip(kept).enumerate() {
        answer.push(format!("## {}. {question}", n + 1));
        if finds.is_empty() {
            answer.push("nothing found".into());
        }
        for Find { id, head, rest } in &finds[..kept] {
            let first = *told.entry(id).or_insert(n);
            answer.push(if first < n { format!("{head} | see question {}", first + 1) } else { format!("{head} | {rest}") });
        }
        if kept < finds.len() {
            let how = if found.len() > 1 { ": ask it alone" } else { "" };
            answer.push(format!("{} more left out{how}", finds.len() - kept));
        }
    }
    answer.join("\n")
}

/// A page of the list. It ends before the memory with which the agent would get more than `most` bytes, but never before its first.
fn listed(before: &[String], mut page: Vec<Memory>, offset: usize, total: usize, most: usize) -> String {
    loop {
        let end = offset + page.len();
        let mut answer = before.to_vec();
        answer.push(match total {
            0 => "no memories".into(),
            total => format!("{total} memories, here {} from offset {offset}", page.len()),
        });
        answer.extend(page.iter().map(|m| format!("{} | {}", head(m), m.text)));
        if end < total {
            answer.push(format!("{} more: offset {end}", total - end));
        }
        let answer = answer.join("\n");
        if page.len() < 2 || fence(&answer).len() <= most {
            return answer;
        }
        page.pop();
    }
}

/// The project to look from. One that no memory is in is refused when the call gives it; when the agent's settings name it,
/// it may be new and the answer says so. Either way a slip does not look like an empty answer.
fn view(store: &Store, given: Option<String>, own: Option<&str>, answer: &mut Vec<String>) -> Result<Option<String>, Wrong> {
    let known = store.projects()?;
    match given.as_deref().or(own) {
        Some(project) if !known.iter().any(|k| k == project) => {
            let said = match known.as_slice() {
                [] => format!("no memory is in the project {project}, nor in any other yet"),
                known => format!("no memory is in the project {project}; there are: {}", known.join(", ")),
            };
            if given.is_some() {
                return Err(said.into());
            }
            answer.push(format!("{said}. Your settings name it; only global memories can be found."));
            Ok(Some(project.to_string()))
        }
        project => Ok(project.map(str::to_string)),
    }
}

fn replaced(store: &Store, starts: &[String]) -> Result<Vec<String>, Wrong> {
    let mut ids = starts.iter().map(|id| store.find(id)).collect::<Result<Vec<_>, _>>()?;
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// Where the call says that a memory belongs; none when it says nothing.
fn given_place<'a>(global: Option<bool>, project: Option<&'a str>, own: Option<&'a str>) -> Result<Option<Place<'a>>, Wrong> {
    match (global, project) {
        (Some(true), Some(_)) => Err("a memory is global or in one project, never both: give global: true or project".into()),
        (Some(true), None) => Ok(Some(Place::Global)),
        (_, Some(project)) => Ok(Some(Place::Project(project))),
        (Some(false), None) => own.map(|own| Some(Place::Project(own))).ok_or("not global, but in which project? Give project".into()),
        (None, None) => Ok(None),
    }
}

fn place(memory: &Memory) -> &str {
    memory.project.as_deref().unwrap_or("global")
}

/// `<id> <place>`, and what else sets the memory apart.
fn head(memory: &Memory) -> String {
    let mut head = format!("{} {}", memory.id, place(memory));
    if let Some(at) = &memory.gone_at {
        head.push_str(&format!(" gone since {at}"));
    }
    head
}

/// The memory's id and where it is. A project that is new is called so, since it may be a slip.
fn at(memory: &Memory, known: &[String]) -> String {
    let new = memory.project.as_ref().is_some_and(|p| !known.contains(p));
    format!("{}{}", head(memory), if new { " (a new project)" } else { "" })
}

/// Says that a memory went to a project that nobody named, and how it is moved.
fn elsewhere(stored: &Memory, picked: &str, own: Option<&str>) -> String {
    let (not_yours, right) = match own {
        Some(own) => (format!(", not in {own}"), own),
        None => (String::new(), "the right one"),
    };
    format!(
        "saved in {picked}{not_yours}, because the memories nearest to it are there: {}\nIf it belongs elsewhere, call change with id {} and project {right}.",
        head(stored),
        stored.id
    )
}

/// Shows the other memory for comparison, or its beginning if it is very long.
fn twice(id: &str, old: &Memory) -> String {
    let shown = &old.text[..old.text.floor_char_boundary(broad::LONGEST)];
    let rest = if shown.len() < old.text.len() { " That is its beginning; read shows the rest." } else { "" };
    format!(
        "\nMemory {id} appears to be similar to this other memory {}. Examine them. \
         If they say the same thing, merge them and keep the user's words from both as they are; otherwise no action is needed.{rest}\n{}",
        old.id,
        fence(shown)
    )
}

/// Refuses a text that is too long or, as the model found, holds `several` things.
fn judged(text: &str, several: bool) -> Result<(), String> {
    let long = text.chars().count() > MOST;
    let mut wrong = Vec::new();
    if long {
        let words = text.split_whitespace().count();
        wrong.push(format!("The text is too long: it has {words} words, and about {WORDS} of usual length are meant."));
    }
    if several {
        wrong.push("It holds more than one thing. Save each thing by itself, so that it is understood without the others.".into());
    } else if long {
        wrong.push("Say it in fewer words, or save it as several memories that are each understood alone; leave out no condition.".into());
    }
    if wrong.is_empty() { Ok(()) } else { Err(format!("Nothing was saved. {}", wrong.join(" "))) }
}

/// Names the memories that are very near the one just saved.
fn beside(id: &str, near: &[Hit]) -> String {
    let near = near.iter().filter(|hit| hit.score >= Some(VERY_NEAR)).take(3);
    let near: Vec<String> = near.map(|hit| format!("{} | {}", head(&hit.memory), first_line(&hit.memory.text))).collect();
    if near.is_empty() {
        return String::new();
    }
    format!(
        "\nVery near it are the memories below. If it takes the place of one, call change with id {id} and that one in replaces.\n{}",
        fence(&near.join("\n"))
    )
}

fn instead_of(replaced: &[String]) -> String {
    if replaced.is_empty() { String::new() } else { format!(", in the place of {}", replaced.join(", ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vector of length 1 along one of its numbers.
    fn along(n: usize) -> Vec<f32> {
        (0..768).map(|i| f32::from(u8::from(i == n))).collect()
    }

    /// A global rule, and what departs from it in alpha and in beta; with their ids.
    fn store() -> (Store, [String; 3]) {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let mut save = |text, n, place| {
            let (embedding, place) = (&along(n), Some(place));
            let new = New { text, embedding, place, own_project: None, source: None, replaces: &[], reason: None };
            store.remember(&new).unwrap().id
        };
        let rule = save("Every lamp is green.", 1, Place::Global);
        let alpha = save("The lamp is red.", 2, Place::Project("alpha"));
        let beta = save("The lamp is blue.", 3, Place::Project("beta"));
        store.link(&rule, &alpha).unwrap();
        store.link(&rule, &beta).unwrap();
        (store, [rule, alpha, beta])
    }

    /// The answer to a question that is most like the memory with this number.
    fn asked(store: &Store, n: usize, project: Option<&str>, limit: usize) -> Result<String, Wrong> {
        recalled(store, &["which lamp?".into()], Some(&[along(n)]), project.map(str::to_string), limit, usize::MAX)
    }

    #[test]
    fn change_takes_old_and_new_instead_of_text() {
        let change = descriptions().into_iter().find(|tool| tool["name"] == "change").unwrap();
        let fields = &change["inputSchema"]["properties"];
        assert_eq!(fields["old"]["type"], "string");
        assert_eq!(fields["new"]["type"], "string");
        assert!(fields.get("text").is_none());
        let passage = |args: Value| Arguments(args.as_object().unwrap().clone()).passage();
        assert_eq!(passage(json!({"old": "  ", "new": ""})), Ok(Some(("  ".into(), "".into()))));
        assert_eq!(passage(json!({"project": "alpha"})), Ok(None));
        for args in [json!({"old": "red"}), json!({"new": "blue"})] {
            assert!(passage(args).unwrap_err().contains("go together"));
        }
        assert!(passage(json!({"text": "a white lamp"})).unwrap_err().contains("give old and new"));
    }

    #[test]
    fn a_text_of_880_characters_is_taken_and_one_of_881_refused() {
        // 146 words, 880 characters and more bytes.
        let text = format!("{}lamps", "l\u{e9}mps ".repeat(145)) + "12345";
        assert_eq!((text.chars().count(), judged(&text, false)), (880, Ok(())));
        for several in [false, true] {
            let refused = judged(&format!("{text}6"), several).unwrap_err();
            assert!(refused.contains("it has 146 words, and about 120 ") && !refused.contains("88"), "{refused}");
        }
    }

    /// A store of a size in use: 1500 memories of up to 720 characters about 30 subjects, and three that every question finds.
    fn large_store() -> (Store, HashMap<String, String>) {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let mut texts = HashMap::new();
        for i in 0..1503 {
            let mut embedding = vec![0.0; 768];
            // Of one subject the first are the nearest; the three are less near than the first four of each subject.
            embedding[i % 30] = 1.0 - (i / 30) as f32 / 100.0;
            if i >= 1500 {
                embedding[..30].fill(0.965 - (i - 1500) as f32 / 1000.0);
            }
            let text = format!("Memory {i} \u{e9} {}end {i}.", "of a lamp. ".repeat(10 + i * 7 % 54));
            let new = New {
                text: &text,
                embedding: &embedding,
                place: Some(if i % 3 == 0 { Place::Global } else { Place::Project("alpha") }),
                own_project: None,
                source: None,
                replaces: &[],
                reason: None,
            };
            texts.insert(store.remember(&new).unwrap().id, text);
        }
        (store, texts)
    }

    /// What `count` questions find, each about a subject of its own.
    fn asked_many(store: &Store, count: usize, most: usize) -> String {
        let questions: Vec<String> = (0..count).map(|n| format!("What holds for the lamps of house {n}?")).collect();
        let vectors: Vec<Vec<f32>> = (0..count).map(along).collect();
        recalled(store, &questions, Some(&vectors), None, 10, most).unwrap()
    }

    #[test]
    fn many_questions_get_an_answer_that_is_shown_whole() {
        let (store, texts) = large_store();
        assert!(fence(&asked_many(&store, 15, usize::MAX)).chars().count() > 50_000, "this is what no program shows");
        for (meta, least) in [(Value::Null, 4), (json!({"antigravity.google/conversation_id": "1"}), 1)] {
            let most = crate::caller::shown(&meta);
            let answer = asked_many(&store, 15, most);
            let length = fence(&answer).len();
            assert!(length <= most && length > most - 1000, "{length} of {most}");
            let mut whole = std::collections::HashSet::new();
            let parts: Vec<&str> = answer.split("## ").skip(1).collect();
            assert_eq!(parts.len(), 15);
            for (n, part) in parts.iter().enumerate() {
                let mut lines: Vec<&str> = part.lines().skip(1).collect();
                let more = lines.pop().unwrap();
                assert!(lines[0].contains(&format!("| Memory {n} ")), "the best answer comes first: {part}");
                assert!(lines.len() >= least, "{part}");
                assert_eq!(more, format!("{} more left out: ask it alone", 10 - lines.len()));
                for line in lines {
                    let (head, rest) = line.split_once(" | ").unwrap();
                    let id = head.split(' ').next().unwrap();
                    match rest.strip_prefix("see question ") {
                        None => assert!(rest == texts[id] && whole.insert(id), "whole and once: {line}"),
                        Some(first) => {
                            let first: usize = first.parse().unwrap();
                            assert!(first <= n && parts[first - 1].contains(&format!("{head} | {}", texts[id])), "{line}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_few_questions_get_all_they_find() {
        let (store, _) = large_store();
        for count in 1..=5 {
            let answer = asked_many(&store, count, crate::caller::shown(&Value::Null));
            assert_eq!(answer, asked_many(&store, count, usize::MAX));
            assert!(!answer.contains("left out"));
        }
    }

    #[test]
    fn the_pages_of_a_list_are_shown_whole_and_leave_nothing_out() {
        let (store, texts) = large_store();
        for most in [39_000, 10_000] {
            let (mut offset, mut seen) = (0, Vec::new());
            while offset < texts.len() {
                let (page, total) = store.list(None, None, offset, 100).unwrap();
                let answer = listed(&[], page, offset, total, most);
                assert!(fence(&answer).len() <= most);
                let ids = answer.lines().filter(|l| l.contains(" | ")).filter_map(|l| l.split(' ').next());
                let ids: Vec<String> = ids.map(str::to_string).collect();
                assert!(answer.starts_with(&format!("1503 memories, here {} from offset {offset}\n", ids.len())), "{answer}");
                offset += ids.len();
                assert!(offset == total || answer.ends_with(&format!("\n{} more: offset {offset}", total - offset)), "{answer}");
                seen.extend(ids);
            }
            assert!(seen.iter().collect::<std::collections::HashSet<_>>().len() == 1503 && seen.len() == 1503);
        }
        let (page, total) = store.list(None, None, 0, 5).unwrap();
        assert!(listed(&[], page, 0, total, 10).starts_with("1503 memories, here 1 from offset 0\n"), "a page is never empty");
    }

    #[test]
    fn a_question_is_named_also_when_nothing_of_it_fits() {
        let (store, [rule, ..]) = store();
        let questions = ["one".to_string(), "two".to_string()];
        let answer = recalled(&store, &questions, Some(&[along(1), along(2)]), None, 1, 10).unwrap();
        let more = "1 more left out: ask it alone";
        assert_eq!(answer, format!("## 1. one\n{more}\n## 2. two\n{more}"));
        let whole = recalled(&store, &questions[..1], Some(&[along(1)]), None, 1, usize::MAX).unwrap();
        let limit = fence(&whole).len();
        assert!(recalled(&store, &questions[..1], Some(&[along(1)]), None, 1, limit).unwrap().contains(&rule));
        assert_eq!(recalled(&store, &questions[..1], Some(&[along(1)]), None, 1, limit - 1).unwrap(), "## 1. one\n1 more left out");
    }

    #[test]
    fn several_memories_are_read_in_one_call_each_as_alone() {
        let (mut store, [rule, alpha, beta]) = store();
        let new = New {
            text: "The lamp is violet.",
            embedding: &along(4),
            place: None,
            own_project: None,
            source: Some("the user"),
            replaces: std::slice::from_ref(&alpha),
            reason: Some("it was painted"),
        };
        let violet = store.remember(&new).unwrap().id;
        store.forget(&beta, "it is broken").unwrap();
        let alone = |id: &str| read(&store, &[id.to_string()], false, 0);
        let missing = "t-zzzzz".to_string();
        let ids = [alpha.clone(), missing.clone(), beta.clone(), rule.clone()];
        let answer = read(&store, &ids, false, usize::MAX).unwrap();
        let parts = [&alone(&alpha).unwrap(), &alone(&missing).unwrap_err().to_string(), &alone(&beta).unwrap(), &alone(&rule).unwrap()];
        let parts: Vec<String> = parts.iter().zip(&ids).enumerate().map(|(n, (part, id))| format!("## {}. {id}\n{part}", n + 1)).collect();
        assert_eq!(answer, parts.join("\n"));
        assert!(parts[0].contains(&format!("replaced by {violet} | it was painted")), "{answer}");
        assert!(parts[1].contains("There is no memory 't-zzzzz'"), "{answer}");
        assert!(parts[2].contains("forgotten | it is broken") && parts[3].contains("\nLinks:\n"), "{answer}");
        // What has no room is named, and the first is always there.
        let limit = fence(&answer).len();
        assert_eq!(read(&store, &ids, false, limit).unwrap(), answer);
        let shorter = read(&store, &ids, false, limit - 1).unwrap();
        assert_eq!(shorter, format!("{}\nLeft out, to be read in another call: {rule}", parts[..3].join("\n")));
        let first = format!("{}\nLeft out, to be read in another call: {missing}, {beta}, {rule}", parts[0]);
        assert_eq!(read(&store, &ids, false, 0).unwrap(), first);
    }

    #[test]
    fn all_projects_are_searched_and_each_answer_says_where_it_holds() {
        let (store, [rule, alpha, beta]) = store();
        assert_eq!(asked(&store, 3, None, 1).unwrap(), format!("## 1. which lamp?\n{beta} 1.00 beta | The lamp is blue."));
        let words = recalled(&store, &["lamp is".into()], None, None, 10, usize::MAX).unwrap();
        for found in [format!("{rule} global | "), format!("{alpha} alpha | "), format!("{beta} beta | ")] {
            assert!(words.contains(&found), "{found} is not in {words}");
        }
    }

    #[test]
    fn a_global_memory_shows_what_departs_from_it_in_each_project() {
        let (store, [rule, alpha, beta]) = store();
        let line = |project, id, text| format!("\n  linked to it in {project}: {id} | {text}");
        let (alphas, betas) = (line("alpha", alpha, "The lamp is red."), line("beta", beta, "The lamp is blue."));
        let whole = format!("## 1. which lamp?\n{rule} 1.00 global | Every lamp is green.");
        assert_eq!(asked(&store, 1, None, 1).unwrap(), format!("{whole}{alphas}{betas}"));
        assert_eq!(asked(&store, 1, Some("beta"), 1).unwrap(), format!("{whole}{betas}"));
    }

    #[test]
    fn a_memory_goes_where_the_ten_nearest_are() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        // How alike a memory is to the one that is saved: the length of its vector along the same number.
        let mut save = |count, alike, place| {
            for _ in 0..count {
                let embedding: Vec<f32> = along(1).iter().map(|v| v * alike).collect();
                let new = New {
                    text: "x",
                    embedding: &embedding,
                    place: Some(place),
                    own_project: None,
                    source: None,
                    replaces: &[],
                    reason: None,
                };
                store.remember(&new).unwrap();
            }
            store.nearest_project(&along(1), Some("alpha")).unwrap()
        };
        assert_eq!(save(9, 0.1, Place::Project("alpha")), None, "alpha has too few to tell");
        assert_eq!(save(1, 0.1, Place::Project("alpha")).unwrap(), "alpha");
        assert_eq!(save(20, 0.9, Place::Global).unwrap(), "alpha", "global ones do not count");
        assert_eq!(save(4, 0.5, Place::Project("beta")).unwrap(), "alpha", "four of ten are in beta");
        assert_eq!(save(1, 0.5, Place::Project("beta")).unwrap(), "beta", "as many in each, the nearest in beta");
        assert_eq!(store.nearest_project(&along(1), None).unwrap().unwrap(), "beta");
        assert_eq!(store.nearest_project(&along(1), Some("a new one")).unwrap(), None);
    }

    #[test]
    fn similar_memories_are_shown_for_examination() {
        let (store, [rule, ..]) = store();
        let notice = format!(
            "\nMemory the-new-one appears to be similar to this other memory {rule}. Examine them. \
             If they say the same thing, merge them and keep the user's words from both as they are; otherwise no action is needed."
        );
        let answer = twice("the-new-one", &store.read(&rule).unwrap().0);
        assert_eq!(answer, format!("{notice}\n{}", fence("Every lamp is green.")));
        let mut long = store.read(&rule).unwrap().0;
        long.text = "\u{e9}".repeat(40_000);
        let answer = twice("the-new-one", &long);
        assert!(answer.starts_with(&notice) && answer.contains("read shows the rest") && answer.len() < 5_000, "{answer}");
    }

    #[test]
    fn only_what_is_very_near_is_named_beside_a_new_memory() {
        let (store, [rule, alpha, _]) = store();
        let hit = |id: &str, score| Hit { memory: store.read(id).unwrap().0, score: Some(score) };
        let answer = beside("the-new-one", &[hit(&rule, 0.71), hit(&alpha, 0.69)]);
        assert!(answer.contains(&rule) && answer.contains("id the-new-one") && !answer.contains(&alpha), "{answer}");
        assert_eq!(beside("the-new-one", &[hit(&alpha, 0.69)]), "");
    }

    #[test]
    fn a_memory_saved_elsewhere_says_so_first_and_how_it_is_moved() {
        let (store, [_, alpha, _]) = store();
        let stored = store.read(&alpha).unwrap().0;
        let why = "because the memories nearest to it are there";
        assert_eq!(
            elsewhere(&stored, "alpha", Some("beta")),
            format!(
                "saved in alpha, not in beta, {why}: {alpha} alpha\nIf it belongs elsewhere, call change with id {alpha} and project beta."
            )
        );
        assert!(elsewhere(&stored, "alpha", None).starts_with(&format!("saved in alpha, {why}: ")));
    }

    #[test]
    fn a_named_project_narrows_the_search() {
        let (store, [_, alpha, beta]) = store();
        let answer = asked(&store, 2, Some("beta"), 10).unwrap();
        assert!(!answer.contains(&format!("{alpha} 1.00")) && answer.contains(&format!("{beta} 0.00 beta | ")), "{answer}");
        assert_eq!(
            asked(&store, 2, Some("gamma"), 10).unwrap_err().to_string(),
            "no memory is in the project gamma; there are: alpha, beta"
        );
    }

    #[test]
    fn a_store_without_memories_announces_no_list() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        assert_eq!(asked(&store, 1, Some("gamma"), 10).unwrap_err().to_string(), "no memory is in the project gamma, nor in any other yet");
        assert_eq!(listed(&[], Vec::new(), 0, 0, usize::MAX), "no memories");
    }
}
