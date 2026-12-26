//! The memories, their links and their history, in one SQLite file.
//!
//! One task owns it and does the work it is sent, one piece after the other.
//! A memory that is replaced or forgotten stays in the file and is no longer found; `history` says when and why.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use tokio::sync::{mpsc, oneshot};

use crate::embed::{Embedder, WAY};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS memories (
    n INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    project TEXT,
    text TEXT NOT NULL,
    embedding BLOB NOT NULL,
    pinned INTEGER NOT NULL,
    source TEXT,
    created_at TEXT NOT NULL,
    gone_at TEXT
) STRICT;
CREATE TABLE IF NOT EXISTS links (
    a_id TEXT NOT NULL REFERENCES memories(id),
    b_id TEXT NOT NULL REFERENCES memories(id),
    created_at TEXT NOT NULL,
    PRIMARY KEY (a_id, b_id),
    CHECK (a_id < b_id)
) STRICT;
CREATE INDEX IF NOT EXISTS links_b ON links(b_id);
CREATE TABLE IF NOT EXISTS history (
    n INTEGER PRIMARY KEY,
    memory_id TEXT NOT NULL REFERENCES memories(id),
    at TEXT NOT NULL,
    event TEXT NOT NULL,
    other_id TEXT REFERENCES memories(id),
    reason TEXT,
    old_text TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS history_memory ON history(memory_id);
CREATE INDEX IF NOT EXISTS history_other ON history(other_id);
CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(text, content='memories', content_rowid='n');
CREATE TRIGGER IF NOT EXISTS memories_fts_insert AFTER INSERT ON memories BEGIN
    INSERT INTO memories_fts(rowid, text) VALUES (new.n, new.text);
END;
CREATE TRIGGER IF NOT EXISTS memories_fts_update AFTER UPDATE OF text ON memories BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, text) VALUES ('delete', old.n, old.text);
    INSERT INTO memories_fts(rowid, text) VALUES (new.n, new.text);
END;
";

pub struct Memory {
    pub id: String,
    /// None: it is global.
    pub project: Option<String>,
    pub text: String,
    pub pinned: bool,
    pub source: Option<String>,
    pub created_at: String,
    pub gone_at: Option<String>,
}

pub struct Hit {
    pub memory: Memory,
    /// How alike the question and the memory are, up to 1; none when it was found by its words.
    pub score: Option<f32>,
}

/// Where a memory holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place<'a> {
    Global,
    Project(&'a str),
}

impl<'a> Place<'a> {
    fn of(memory: &'a Memory) -> Self {
        memory.project.as_deref().map_or(Self::Global, Self::Project)
    }

    fn project(self) -> Option<&'a str> {
        match self {
            Self::Global => None,
            Self::Project(name) => Some(name),
        }
    }
}

pub struct Event {
    pub memory_id: String,
    pub at: String,
    pub event: String,
    pub other_id: Option<String>,
    pub reason: Option<String>,
    pub old_text: Option<String>,
}

pub struct New<'a> {
    pub text: &'a str,
    pub embedding: &'a [f32],
    pub place: Option<Place<'a>>,
    /// The caller's own project, for a memory that says no place and replaces none.
    pub own_project: Option<&'a str>,
    pub pinned: Option<bool>,
    pub source: Option<&'a str>,
    pub replaces: &'a [String],
    pub reason: Option<&'a str>,
}

pub struct Change<'a> {
    /// The new text with its vector.
    pub text: Option<(&'a str, &'a [f32])>,
    pub place: Option<Place<'a>>,
    pub pinned: Option<bool>,
    pub source: Option<&'a str>,
    pub replaces: &'a [String],
    pub reason: Option<&'a str>,
}

/// What a memory is found by.
struct Found {
    n: i64,
    project: Option<String>,
    vector: Vec<f32>,
}

pub struct Store {
    db: Connection,
    /// Every memory that can be found; read anew after each change.
    found: Vec<Found>,
}

/// So many memories, those most like a new one, say which project it belongs to: with ten, 98.6 in 100 of 1,110 memories went
/// where they belong.
const NEAREST: usize = 10;

type Work = Box<dyn FnOnce(&mut Store) + Send>;

/// The store as the others see it: they send it work and await the answer.
pub struct Owner(mpsc::UnboundedSender<Work>);

impl Owner {
    pub fn new(mut store: Store) -> Self {
        let (queue, mut waiting) = mpsc::unbounded_channel::<Work>();
        tokio::spawn(async move {
            while let Some(work) = waiting.recv().await {
                // SQLite knows only calls that wait for the disk, so they are kept off the threads that serve.
                let done = tokio::task::spawn_blocking(move || {
                    work(&mut store);
                    store
                });
                store = done.await.expect("a panic ends the program");
            }
        });
        Self(queue)
    }

    pub async fn with<T: Send + 'static>(&self, work: impl FnOnce(&mut Store) -> T + Send + 'static) -> T {
        let (answer, done) = oneshot::channel();
        // Whoever asked may be gone.
        let work: Work = Box::new(move |store| _ = answer.send(work(store)));
        self.0.send(work).expect("the store's task lives as long as its queue");
        done.await.expect("every piece of work is answered")
    }
}

const COLUMNS: &str = "m.id, m.project, m.text, m.pinned, m.source, m.created_at, m.gone_at";

/// What an agent of the project ?1 sees: the project's memories and the global ones; without a project, all.
const SEEN: &str = "m.gone_at IS NULL AND (?1 IS NULL OR m.project IS NULL OR m.project = ?1)";

fn memory(row: &Row) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: row.get(0)?,
        project: row.get(1)?,
        text: row.get(2)?,
        pinned: row.get(3)?,
        source: row.get(4)?,
        created_at: row.get(5)?,
        gone_at: row.get(6)?,
    })
}

fn failed(e: rusqlite::Error) -> String {
    format!("the store failed: {e}")
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn blob(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// How alike two vectors of length 1 are.
fn likeness(one: &[f32], other: &[f32]) -> f32 {
    // Eight sums side by side: the processor does them at once.
    let mut sums = [0.0; 8];
    for (a, b) in one.as_chunks::<8>().0.iter().zip(other.as_chunks::<8>().0) {
        for n in 0..8 {
            sums[n] += a[n] * b[n];
        }
    }
    sums.iter().sum()
}

fn found(db: &Connection) -> Result<Vec<Found>, String> {
    let mut query = db.prepare_cached("SELECT n, project, embedding FROM memories WHERE gone_at IS NULL").map_err(failed)?;
    query
        .query_map([], |r| {
            let vector = r.get_ref(2)?.as_blob()?.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            Ok(Found { n: r.get(0)?, project: r.get(1)?, vector })
        })
        .and_then(Iterator::collect)
        .map_err(failed)
}

fn by_id(db: &Connection, id: &str) -> Result<Memory, String> {
    db.query_row(&format!("SELECT {COLUMNS} FROM memories m WHERE m.id = ?1"), [id], memory).map_err(failed)
}

/// The memories linked to this one, in the order they were linked.
fn links(db: &Connection, id: &str) -> Result<Vec<Memory>, String> {
    let mut query = db
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM links l JOIN memories m ON m.id = iif(l.a_id = ?1, l.b_id, l.a_id)
             WHERE l.a_id = ?1 OR l.b_id = ?1 ORDER BY l.created_at, m.id"
        ))
        .map_err(failed)?;
    query.query_map([id], memory).and_then(Iterator::collect).map_err(failed)
}

/// The memory, refused when it is gone.
fn living(db: &Connection, id: &str) -> Result<Memory, String> {
    let found = by_id(db, id)?;
    if found.gone_at.is_none() {
        return Ok(found);
    }
    let newer: Option<String> = db
        .query_row("SELECT other_id FROM history WHERE memory_id = ?1 AND event = 'replaced' ORDER BY n DESC LIMIT 1", [id], |r| r.get(0))
        .optional()
        .map_err(failed)?;
    Err(match newer {
        Some(newer) => format!("{id} was replaced by {newer}"),
        None => format!("{id} was forgotten"),
    })
}

fn record(db: &Connection, id: &str, event: &str, other: Option<&str>, reason: Option<&str>, old_text: Option<&str>) -> Result<(), String> {
    db.execute(
        "INSERT INTO history (memory_id, at, event, other_id, reason, old_text) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, now(), event, other, reason, old_text],
    )
    .map(drop)
    .map_err(failed)
}

/// The place that was given, or the one that all these memories have.
fn common_place<'a>(given: Option<Place<'a>>, memories: impl Iterator<Item = &'a Memory>) -> Result<Option<Place<'a>>, String> {
    if given.is_some() {
        return Ok(given);
    }
    let theirs: HashSet<Place> = memories.map(Place::of).collect();
    match theirs.len() {
        0 | 1 => Ok(theirs.into_iter().next()),
        _ => Err("these memories are not all in one place: say where the one that stays belongs, with project or with global: true".into()),
    }
}

/// `id` takes the place of `old`: they are gone, and their links to living memories pass to it.
fn take_place(db: &Connection, id: &str, old: &[Memory], reason: Option<&str>) -> Result<(), String> {
    let at = now();
    for memory in old {
        db.execute("UPDATE memories SET gone_at = ?2 WHERE id = ?1", params![memory.id, at]).map_err(failed)?;
        record(db, &memory.id, "replaced", Some(id), reason, None)?;
    }
    for memory in old {
        db.execute(
            "INSERT OR IGNORE INTO links (a_id, b_id, created_at)
             SELECT min(m.id, ?2), max(m.id, ?2), ?3 FROM links l JOIN memories m ON m.id = iif(l.a_id = ?1, l.b_id, l.a_id)
             WHERE (l.a_id = ?1 OR l.b_id = ?1) AND m.id <> ?2 AND m.gone_at IS NULL",
            params![memory.id, id, at],
        )
        .map_err(failed)?;
    }
    Ok(())
}

impl Store {
    pub fn open(file: &Path) -> Result<Self, String> {
        let db = Connection::open(file).map_err(|e| format!("open {}: {e}", file.display()))?;
        let foreign: bool = db
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'memories')
                    AND NOT EXISTS (SELECT 1 FROM pragma_table_info('memories') WHERE name = 'text')",
                [],
                |r| r.get(0),
            )
            .map_err(failed)?;
        if foreign {
            return Err(format!("{} has another layout; it must be converted first", file.display()));
        }
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;").map_err(failed)?;
        db.execute_batch(SCHEMA).map_err(failed)?;
        let found = found(&db)?;
        Ok(Self { db, found })
    }

    /// Makes every vector anew when they were made in another way than the embedder's; says how many.
    pub async fn renew_vectors(&mut self, embedder: &Embedder) -> Result<usize, String> {
        let way: i64 = self.db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(failed)?;
        if way == WAY {
            return Ok(0);
        }
        let texts: Vec<(i64, String)> = {
            let mut query = self.db.prepare("SELECT n, text FROM memories").map_err(failed)?;
            query.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).and_then(Iterator::collect).map_err(failed)?
        };
        let vectors = embedder.memories(&texts.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>()).await?;
        self.write(|db| {
            for ((n, _), vector) in texts.iter().zip(&vectors) {
                db.execute("UPDATE memories SET embedding = ?2 WHERE n = ?1", params![n, blob(vector)]).map_err(failed)?;
            }
            db.pragma_update(None, "user_version", WAY).map_err(failed)
        })?;
        Ok(vectors.len())
    }

    fn write<T>(&mut self, work: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        let change = self.db.transaction().map_err(failed)?;
        let done = work(&change)?;
        change.commit().map_err(failed)?;
        self.found = found(&self.db)?;
        Ok(done)
    }

    /// The whole id of the one memory whose id begins with `start`.
    pub fn find(&self, start: &str) -> Result<String, String> {
        let start = start.trim().to_ascii_lowercase();
        if start.is_empty() || !start.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            return Err(format!("'{start}' is not an id"));
        }
        let db = &self.db;
        let mut query =
            db.prepare(&format!("SELECT {COLUMNS} FROM memories m WHERE m.id >= ?1 AND m.id < ?1 || 'g' ORDER BY m.id")).map_err(failed)?;
        let mut found = query.query_map([&start], memory).and_then(Iterator::collect::<Result<Vec<_>, _>>).map_err(failed)?;
        match found.len() {
            0 => Err(format!("no memory has the id {start}")),
            1 => Ok(found.remove(0).id),
            n => {
                let lines: Vec<String> = found.iter().map(|m| format!("{} | {}", m.id, first_line(&m.text))).collect();
                Err(format!("{n} memories have an id that begins with {start}:\n{}", lines.join("\n")))
            }
        }
    }

    pub fn projects(&self) -> Result<Vec<String>, String> {
        let db = &self.db;
        let mut query = db.prepare("SELECT DISTINCT project FROM memories WHERE project IS NOT NULL ORDER BY 1").map_err(failed)?;
        query.query_map([], |r| r.get(0)).and_then(Iterator::collect).map_err(failed)
    }

    /// The memories seen from `project` that are most like the question, the best first.
    pub fn by_meaning(&self, question: &[f32], project: Option<&str>, limit: usize) -> Result<Vec<Hit>, String> {
        let seen = |f: &&Found| project.is_none() || f.project.is_none() || f.project.as_deref() == project;
        let mut scores: Vec<(f32, i64)> = self.found.iter().filter(seen).map(|f| (likeness(question, &f.vector), f.n)).collect();
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        scores.truncate(limit);
        let mut query = self.db.prepare_cached(&format!("SELECT {COLUMNS} FROM memories m WHERE m.n = ?1")).map_err(failed)?;
        scores.into_iter().map(|(score, n)| Ok(Hit { memory: query.query_row([n], memory).map_err(failed)?, score: Some(score) })).collect()
    }

    /// The project that most of the memories nearest to this vector are in; of two with as many, the one with the nearest.
    /// None while there are too few memories to tell by: in all projects, or in the caller's own, which could not be the most.
    pub fn nearest_project(&self, embedding: &[f32], own: Option<&str>) -> Option<String> {
        if own.is_some() && self.found.iter().filter(|f| f.project.as_deref() == own).count() < NEAREST {
            return None;
        }
        let mut near: Vec<(f32, &str)> =
            self.found.iter().filter_map(|f| Some((likeness(embedding, &f.vector), f.project.as_deref()?))).collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        let near = near.get(..NEAREST)?;
        let count = |project: &str| near.iter().filter(|(_, p)| *p == project).count();
        // Of equals the last is taken, so the nearest is looked at last.
        near.iter().rev().max_by_key(|(_, project)| count(project)).map(|(_, project)| project.to_string())
    }

    /// The memories that hold these words side by side, or, when none does, any of them; the best first.
    pub fn by_words(&self, words: &str, project: Option<&str>, limit: usize) -> Result<Vec<Hit>, String> {
        let quoted = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let any = words.split_whitespace().map(quoted).collect::<Vec<_>>().join(" OR ");
        let db = &self.db;
        let mut query = db
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM memories_fts f JOIN memories m ON m.n = f.rowid
                 WHERE {SEEN} AND memories_fts MATCH ?2
                 ORDER BY f.rank LIMIT ?3"
            ))
            .map_err(failed)?;
        for sought in [quoted(words), any] {
            let found: Vec<Hit> = query
                .query_map(params![project, sought, limit as i64], |r| Ok(Hit { memory: memory(r)?, score: None }))
                .and_then(Iterator::collect)
                .map_err(failed)?;
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }

    /// The living memories of `project`, or of every project, that are linked to this one.
    pub fn linked_in(&self, project: Option<&str>, id: &str) -> Result<Vec<Memory>, String> {
        let there = |m: &Memory| m.project.is_some() && (project.is_none() || m.project.as_deref() == project);
        Ok(links(&self.db, id)?.into_iter().filter(|m| m.gone_at.is_none() && there(m)).collect())
    }

    /// A memory, those it is linked to, and everything that happened to it, the oldest first.
    pub fn read(&self, id: &str) -> Result<(Memory, Vec<Memory>, Vec<Event>), String> {
        let db = &self.db;
        let found = by_id(db, id)?;
        let links = links(db, id)?;
        let mut query = db
            .prepare_cached(
                "SELECT memory_id, at, event, other_id, reason, old_text FROM history WHERE memory_id = ?1 OR other_id = ?1 ORDER BY at, n",
            )
            .map_err(failed)?;
        let events = query
            .query_map([id], |r| {
                Ok(Event {
                    memory_id: r.get(0)?,
                    at: r.get(1)?,
                    event: r.get(2)?,
                    other_id: r.get(3)?,
                    reason: r.get(4)?,
                    old_text: r.get(5)?,
                })
            })
            .and_then(Iterator::collect)
            .map_err(failed)?;
        Ok((found, links, events))
    }

    /// One page of the memories seen from `project`, the newest first, and how many there are in all.
    pub fn list(
        &self,
        project: Option<&str>,
        global: Option<bool>,
        pinned: Option<bool>,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<Memory>, usize), String> {
        let which = format!("{SEEN} AND (?2 IS NULL OR (m.project IS NULL) = ?2) AND (?3 IS NULL OR m.pinned = ?3)");
        let db = &self.db;
        let total: i64 = db
            .query_row(&format!("SELECT count(*) FROM memories m WHERE {which}"), params![project, global, pinned], |r| r.get(0))
            .map_err(failed)?;
        let mut query = db
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM memories m WHERE {which} ORDER BY m.created_at DESC, m.n DESC LIMIT ?4 OFFSET ?5"
            ))
            .map_err(failed)?;
        let page = query
            .query_map(params![project, global, pinned, limit as i64, offset as i64], memory)
            .and_then(Iterator::collect)
            .map_err(failed)?;
        Ok((page, total as usize))
    }

    /// Stores a memory. It takes over the place, the pin and the links of those it replaces, and these are gone.
    pub fn remember(&mut self, new: &New) -> Result<Memory, String> {
        self.write(|db| {
            let old = new.replaces.iter().map(|id| living(db, id)).collect::<Result<Vec<_>, _>>()?;
            let place = common_place(new.place, old.iter())?
                .or(new.own_project.map(Place::Project))
                .ok_or("no project: give one, or global: true, or name your own in the Project header of the MCP settings")?;
            let pinned = new.pinned.unwrap_or_else(|| old.iter().any(|m| m.pinned));
            let id = uuid::Uuid::now_v7().to_string();
            db.execute(
                "INSERT INTO memories (id, project, text, embedding, pinned, source, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, place.project(), new.text, blob(new.embedding), pinned, new.source, now()],
            )
            .map_err(failed)?;
            take_place(db, &id, &old, new.reason)?;
            by_id(db, &id)
        })
    }

    /// Changes a memory under its id; the old text goes to its history. It takes the place of those it replaces.
    pub fn change(&mut self, id: &str, change: &Change) -> Result<Memory, String> {
        if change.replaces.iter().any(|other| other == id) {
            return Err("a memory does not replace itself: give the new text in text".into());
        }
        self.write(|db| {
            let old = living(db, id)?;
            let replaced = change.replaces.iter().map(|id| living(db, id)).collect::<Result<Vec<_>, _>>()?;
            let place = common_place(change.place, replaced.iter().chain([&old]))?;
            let pinned = change.pinned.or_else(|| replaced.iter().any(|m| m.pinned).then_some(true));
            let mut what = Vec::new();
            if let Some((text, embedding)) = change.text {
                if text == old.text {
                    return Err("the new text is the old one".into());
                }
                db.execute("UPDATE memories SET text = ?2, embedding = ?3 WHERE id = ?1", params![id, text, blob(embedding)])
                    .map_err(failed)?;
            }
            if let Some(place) = place.filter(|p| *p != Place::of(&old)) {
                db.execute("UPDATE memories SET project = ?2 WHERE id = ?1", params![id, place.project()]).map_err(failed)?;
                let name = |p: Place| p.project().map_or("global".to_string(), |name| format!("project {name}"));
                what.push(format!("{} to {}", name(Place::of(&old)), name(place)));
            }
            if let Some(pinned) = pinned.filter(|p| *p != old.pinned) {
                db.execute("UPDATE memories SET pinned = ?2 WHERE id = ?1", params![id, pinned]).map_err(failed)?;
                what.push(if pinned { "pinned" } else { "no longer pinned" }.to_string());
            }
            if let Some(source) = change.source.filter(|s| old.source.as_deref() != Some(s)) {
                db.execute("UPDATE memories SET source = ?2 WHERE id = ?1", params![id, source]).map_err(failed)?;
                what.push(format!("source was {}", old.source.as_deref().unwrap_or("none")));
            }
            let changed = change.text.is_some() || !what.is_empty();
            if !changed && replaced.is_empty() {
                return Err("nothing to change: the memory is like this already".into());
            }
            if changed {
                what.extend(change.reason.map(str::to_string));
                let reason = (!what.is_empty()).then(|| what.join("; "));
                record(db, id, "changed", None, reason.as_deref(), change.text.map(|_| old.text.as_str()))?;
            }
            take_place(db, id, &replaced, change.reason)?;
            by_id(db, id)
        })
    }

    pub fn forget(&mut self, id: &str, reason: &str) -> Result<(), String> {
        self.write(|db| {
            living(db, id)?;
            db.execute("UPDATE memories SET gone_at = ?2 WHERE id = ?1", params![id, now()]).map_err(failed)?;
            record(db, id, "forgotten", None, Some(reason), None)
        })
    }

    /// False: the link was there already.
    pub fn link(&mut self, one: &str, other: &str) -> Result<bool, String> {
        if one == other {
            return Err("a memory is not linked to itself".into());
        }
        self.write(|db| {
            living(db, one)?;
            living(db, other)?;
            db.execute(
                "INSERT OR IGNORE INTO links (a_id, b_id, created_at) VALUES (min(?1, ?2), max(?1, ?2), ?3)",
                params![one, other, now()],
            )
            .map(|n| n == 1)
            .map_err(failed)
        })
    }
}

/// The first line of a text, cut where a list of memories would get too wide.
pub fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(200) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_string(),
    }
}
