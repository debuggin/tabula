//! The memories, their links and their history, in one SQLite file.
//!
//! A memory that is replaced or forgotten stays in the file and is no longer found; `history` says when and why.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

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
    from_id TEXT NOT NULL REFERENCES memories(id),
    to_id TEXT NOT NULL REFERENCES memories(id),
    kind TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (from_id, to_id, kind)
) STRICT;
CREATE INDEX IF NOT EXISTS links_to ON links(to_id);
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

pub struct Link {
    /// True: from the memory that was asked for to `other`.
    pub outgoing: bool,
    pub kind: String,
    pub other: Memory,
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
    pub project: Option<&'a str>,
    /// The caller's own project, for a memory that says none and replaces none.
    pub own_project: Option<&'a str>,
    pub pinned: Option<bool>,
    pub source: Option<&'a str>,
    pub replaces: &'a [String],
    pub reason: Option<&'a str>,
}

pub struct Change<'a> {
    /// The new text with its vector.
    pub text: Option<(&'a str, &'a [f32])>,
    pub project: Option<&'a str>,
    pub pinned: Option<bool>,
    pub source: Option<&'a str>,
    pub reason: Option<&'a str>,
}

pub struct Store {
    db: Mutex<Connection>,
}

const COLUMNS: &str = "m.id, m.project, m.text, m.pinned, m.source, m.created_at, m.gone_at";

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
fn likeness(question: &[f32], stored: &[u8]) -> f32 {
    question.iter().zip(stored.as_chunks::<4>().0).map(|(q, s)| q * f32::from_le_bytes(*s)).sum()
}

fn by_id(db: &Connection, id: &str) -> Result<Memory, String> {
    db.query_row(&format!("SELECT {COLUMNS} FROM memories m WHERE m.id = ?1"), [id], memory).map_err(failed)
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
        Ok(Self { db: Mutex::new(db) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().expect("a panic ends the program")
    }

    fn write<T>(&self, work: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        let mut db = self.db();
        let change = db.transaction().map_err(failed)?;
        let done = work(&change)?;
        change.commit().map_err(failed)?;
        Ok(done)
    }

    /// The whole id of the one memory whose id begins with `start`.
    pub fn find(&self, start: &str) -> Result<String, String> {
        let start = start.trim().to_ascii_lowercase();
        if start.is_empty() || !start.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            return Err(format!("'{start}' is not an id"));
        }
        let db = self.db();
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
        let db = self.db();
        let mut query = db.prepare("SELECT DISTINCT project FROM memories WHERE project IS NOT NULL ORDER BY 1").map_err(failed)?;
        query.query_map([], |r| r.get(0)).and_then(Iterator::collect).map_err(failed)
    }

    /// The memories most like the question, the best first.
    pub fn by_meaning(&self, question: &[f32], project: Option<&str>, limit: usize) -> Result<Vec<Hit>, String> {
        let db = self.db();
        let mut query = db
            .prepare_cached("SELECT id, embedding FROM memories WHERE gone_at IS NULL AND (?1 IS NULL OR project = ?1)")
            .map_err(failed)?;
        let mut scores: Vec<(f32, String)> = query
            .query_map([project], |r| Ok((likeness(question, r.get_ref(1)?.as_blob()?), r.get(0)?)))
            .and_then(Iterator::collect)
            .map_err(failed)?;
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        scores.truncate(limit);
        scores.into_iter().map(|(score, id)| Ok(Hit { memory: by_id(&db, &id)?, score: Some(score) })).collect()
    }

    /// The memories that hold these words side by side, or, when none does, any of them; the best first.
    pub fn by_words(&self, words: &str, project: Option<&str>, limit: usize) -> Result<Vec<Hit>, String> {
        let quoted = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let any = words.split_whitespace().map(quoted).collect::<Vec<_>>().join(" OR ");
        let db = self.db();
        let mut query = db
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM memories_fts f JOIN memories m ON m.n = f.rowid
                 WHERE memories_fts MATCH ?1 AND m.gone_at IS NULL AND (?2 IS NULL OR m.project = ?2)
                 ORDER BY f.rank LIMIT ?3"
            ))
            .map_err(failed)?;
        for sought in [quoted(words), any] {
            let found: Vec<Hit> = query
                .query_map(params![sought, project, limit as i64], |r| Ok(Hit { memory: memory(r)?, score: None }))
                .and_then(Iterator::collect)
                .map_err(failed)?;
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }

    /// A memory with its links and everything that happened to it, the oldest first.
    pub fn read(&self, id: &str) -> Result<(Memory, Vec<Link>, Vec<Event>), String> {
        let db = self.db();
        let found = by_id(&db, id)?;
        let mut query = db
            .prepare_cached(&format!(
                "SELECT {COLUMNS}, l.kind, l.from_id = ?1 FROM links l
                 JOIN memories m ON m.id = CASE l.from_id WHEN ?1 THEN l.to_id ELSE l.from_id END
                 WHERE l.from_id = ?1 OR l.to_id = ?1 ORDER BY l.created_at"
            ))
            .map_err(failed)?;
        let links = query
            .query_map([id], |r| Ok(Link { other: memory(r)?, kind: r.get(7)?, outgoing: r.get(8)? }))
            .and_then(Iterator::collect)
            .map_err(failed)?;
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

    /// One page of the living memories, the newest first, and how many there are in all.
    pub fn list(&self, project: Option<&str>, pinned: Option<bool>, offset: usize, limit: usize) -> Result<(Vec<Memory>, usize), String> {
        const WHICH: &str = "m.gone_at IS NULL AND (?1 IS NULL OR m.project = ?1) AND (?2 IS NULL OR m.pinned = ?2)";
        let db = self.db();
        let total: i64 = db
            .query_row(&format!("SELECT count(*) FROM memories m WHERE {WHICH}"), params![project, pinned], |r| r.get(0))
            .map_err(failed)?;
        let mut query = db
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM memories m WHERE {WHICH} ORDER BY m.created_at DESC, m.n DESC LIMIT ?3 OFFSET ?4"
            ))
            .map_err(failed)?;
        let page =
            query.query_map(params![project, pinned, limit as i64, offset as i64], memory).and_then(Iterator::collect).map_err(failed)?;
        Ok((page, total as usize))
    }

    /// Stores a memory. It takes over the project, the pin and the links of those it replaces, and these are gone.
    pub fn remember(&self, new: &New) -> Result<Memory, String> {
        self.write(|db| {
            let old = new.replaces.iter().map(|id| living(db, id)).collect::<Result<Vec<_>, _>>()?;
            let theirs: HashSet<Option<&str>> = old.iter().map(|m| m.project.as_deref()).collect();
            let project = match new.project {
                Some(given) => given,
                None if theirs.len() > 1 => return Err("the memories it replaces are in different projects: give the project".into()),
                None => theirs
                    .into_iter()
                    .next()
                    .flatten()
                    .or(new.own_project)
                    .ok_or("no project: give one, or name your own in the Project header of the MCP settings")?,
            };
            let pinned = new.pinned.unwrap_or_else(|| old.iter().any(|m| m.pinned));
            let id = uuid::Uuid::now_v7().to_string();
            let at = now();
            db.execute(
                "INSERT INTO memories (id, project, text, embedding, pinned, source, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, project, new.text, blob(new.embedding), pinned, new.source, at],
            )
            .map_err(failed)?;
            for memory in &old {
                db.execute("UPDATE memories SET gone_at = ?2 WHERE id = ?1", params![memory.id, at]).map_err(failed)?;
                record(db, &memory.id, "replaced", Some(&id), new.reason, None)?;
                for (ours, other) in [("from_id", "to_id"), ("to_id", "from_id")] {
                    db.execute(
                        &format!(
                            "INSERT OR IGNORE INTO links ({ours}, {other}, kind, created_at)
                             SELECT ?2, l.{other}, l.kind, ?3 FROM links l JOIN memories m ON m.id = l.{other}
                             WHERE l.{ours} = ?1 AND l.{other} <> ?2"
                        ),
                        params![memory.id, id, at],
                    )
                    .map_err(failed)?;
                }
            }
            // A link between two of the replaced ones, or to a memory that is gone, says nothing about the new one.
            db.execute(
                "DELETE FROM links WHERE (from_id = ?1 OR to_id = ?1)
                 AND EXISTS (SELECT 1 FROM memories m WHERE m.id IN (from_id, to_id) AND m.gone_at IS NOT NULL)",
                [&id],
            )
            .map_err(failed)?;
            by_id(db, &id)
        })
    }

    /// Changes a memory under its id; the old text goes to its history.
    pub fn change(&self, id: &str, change: &Change) -> Result<Memory, String> {
        self.write(|db| {
            let old = living(db, id)?;
            let mut what = Vec::new();
            if let Some((text, embedding)) = change.text {
                if text == old.text {
                    return Err("the new text is the old one".into());
                }
                db.execute("UPDATE memories SET text = ?2, embedding = ?3 WHERE id = ?1", params![id, text, blob(embedding)])
                    .map_err(failed)?;
            }
            if let Some(project) = change.project.filter(|p| old.project.as_deref() != Some(p)) {
                db.execute("UPDATE memories SET project = ?2 WHERE id = ?1", params![id, project]).map_err(failed)?;
                what.push(format!("project {} to {project}", old.project.as_deref().unwrap_or("none")));
            }
            if let Some(pinned) = change.pinned.filter(|p| *p != old.pinned) {
                db.execute("UPDATE memories SET pinned = ?2 WHERE id = ?1", params![id, pinned]).map_err(failed)?;
                what.push(if pinned { "pinned" } else { "no longer pinned" }.to_string());
            }
            if let Some(source) = change.source.filter(|s| old.source.as_deref() != Some(s)) {
                db.execute("UPDATE memories SET source = ?2 WHERE id = ?1", params![id, source]).map_err(failed)?;
                what.push(format!("source was {}", old.source.as_deref().unwrap_or("none")));
            }
            if change.text.is_none() && what.is_empty() {
                return Err("nothing to change: the memory is like this already".into());
            }
            what.extend(change.reason.map(str::to_string));
            let reason = (!what.is_empty()).then(|| what.join("; "));
            record(db, id, "changed", None, reason.as_deref(), change.text.map(|_| old.text.as_str()))?;
            by_id(db, id)
        })
    }

    pub fn forget(&self, id: &str, reason: &str) -> Result<(), String> {
        self.write(|db| {
            living(db, id)?;
            db.execute("UPDATE memories SET gone_at = ?2 WHERE id = ?1", params![id, now()]).map_err(failed)?;
            record(db, id, "forgotten", None, Some(reason), None)
        })
    }

    /// False: the link was there already.
    pub fn link(&self, from: &str, to: &str, kind: &str) -> Result<bool, String> {
        if from == to {
            return Err("a memory is not linked to itself".into());
        }
        self.write(|db| {
            living(db, from)?;
            living(db, to)?;
            db.execute(
                "INSERT OR IGNORE INTO links (from_id, to_id, kind, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![from, to, kind, now()],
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
