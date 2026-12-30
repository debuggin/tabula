//! The memories, their links and their history, in one SQLite file.
//!
//! One task owns it and does the work it is sent, one piece after the other.
//! A memory that is replaced or forgotten stays in the file and is no longer found; `history` says when and why.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use rusqlite::{Connection, Params, Row, Transaction, params};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::embed::{Embedder, WAY};
use crate::ids;
use crate::wrong::Wrong;

mod find;
mod moves;
#[cfg(test)]
mod tests;

/// More than there are statements, so that each is prepared once and kept.
const STATEMENTS: usize = 64;

/// What the ids of memories begin with.
const LETTER: u8 = b't';

pub struct Memory {
    n: i64,
    /// The short one; the long one is only in the file.
    pub id: String,
    /// None: it is global.
    pub project: Option<String>,
    pub text: String,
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
    pub source: Option<&'a str>,
    pub replaces: &'a [String],
    pub reason: Option<&'a str>,
}

/// The memory before and after replacing one passage. Checking and embedding the result take place outside the write.
#[derive(Debug)]
pub struct Passage {
    before: String,
    pub text: String,
}

pub struct Change<'a> {
    pub passage: Option<(&'a Passage, &'a [f32])>,
    pub place: Option<Place<'a>>,
    pub source: Option<&'a str>,
    pub replaces: &'a [String],
    pub reason: Option<&'a str>,
}

/// What a memory is found by.
struct Found {
    /// The number of its project; none when it is global.
    project: Option<i64>,
    vector: Vec<f32>,
}

pub struct Store {
    db: Connection,
    /// Every memory that can be found, by its number.
    found: BTreeMap<i64, Found>,
}

/// So many memories, those most like a new one, say which project it belongs to: with ten, 98.6 in 100 of 1,110 memories went
/// where they belong.
const NEAREST: usize = 10;

type Work = Box<dyn FnOnce(&mut Store) + Send>;

/// The store as the others see it: they send it work and await the answer.
pub struct Owner(mpsc::UnboundedSender<Work>);

impl Owner {
    /// The task ends when nobody can send it work any more: what was sent is then done and the file closed.
    pub fn new(mut store: Store) -> (Self, JoinHandle<Result<(), String>>) {
        let (queue, mut waiting) = mpsc::unbounded_channel::<Work>();
        let task = tokio::spawn(async move {
            while let Some(work) = waiting.recv().await {
                // SQLite knows only calls that wait for the disk, so they are kept off the threads that serve.
                let done = tokio::task::spawn_blocking(move || {
                    work(&mut store);
                    store
                });
                store = done.await.expect("a panic ends the program");
            }
            // SQLite brings the changes that still stand in the file beside it into the store, and removes that file.
            let closed = tokio::task::spawn_blocking(move || store.db.close().map_err(|(_, e)| format!("close the store: {e}")));
            closed.await.expect("a panic ends the program")
        });
        (Self(queue), task)
    }

    pub async fn with<T: Send + 'static>(&self, work: impl FnOnce(&mut Store) -> T + Send + 'static) -> T {
        let (answer, done) = oneshot::channel();
        // Whoever asked may be gone.
        let work: Work = Box::new(move |store| _ = answer.send(work(store)));
        self.0.send(work).expect("the store's task lives as long as its queue");
        done.await.expect("every piece of work is answered")
    }
}

/// What an agent sees: all when ?1 is true, else the memories of the project with the number ?2 and the global ones.
const SEEN: &str = "m.gone_at IS NULL AND (?1 OR m.project IS NULL OR m.project = ?2)";

/// A row of `memories_shown`.
fn memory(row: &Row) -> rusqlite::Result<Memory> {
    Ok(Memory {
        n: row.get(0)?,
        id: row.get(1)?,
        project: row.get(2)?,
        text: row.get(3)?,
        source: row.get(4)?,
        created_at: row.get(5)?,
        gone_at: row.get(6)?,
    })
}

fn failed(e: rusqlite::Error) -> Wrong {
    Wrong::Broke(format!("the store failed: {e}"))
}

/// Runs a statement that changes something; says how many rows.
fn run(db: &Connection, sql: &str, values: impl Params) -> Result<usize, Wrong> {
    db.prepare_cached(sql).and_then(|mut statement| statement.execute(values)).map_err(failed)
}

/// All rows that a question finds.
fn rows<T>(db: &Connection, sql: &str, values: impl Params, row: impl FnMut(&Row) -> rusqlite::Result<T>) -> Result<Vec<T>, Wrong> {
    db.prepare_cached(sql).and_then(|mut question| question.query_map(values, row)?.collect()).map_err(failed)
}

/// The one row that a question finds.
fn one<T>(db: &Connection, sql: &str, values: impl Params, row: impl FnOnce(&Row) -> rusqlite::Result<T>) -> Result<T, Wrong> {
    db.prepare_cached(sql).and_then(|mut question| question.query_row(values, row)).map_err(failed)
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// The best of these scores, the highest first; of two that are the same the older memory.
fn nearest(mut scores: Vec<(f32, i64)>, limit: usize) -> Vec<(f32, i64)> {
    let better = |a: &(f32, i64), b: &(f32, i64)| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1));
    if limit < scores.len() {
        scores.select_nth_unstable_by(limit, better);
        scores.truncate(limit);
    }
    scores.sort_unstable_by(better);
    scores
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

/// A row of n, project and embedding.
fn found(row: &Row) -> rusqlite::Result<(i64, Found)> {
    let vector = row.get_ref(2)?.as_blob()?.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    Ok((row.get(0)?, Found { project: row.get(1)?, vector }))
}

fn by_id(db: &Connection, id: &str) -> Result<Memory, Wrong> {
    one(db, "SELECT * FROM memories_shown WHERE id = ?1", [id], memory)
}

/// The number of a project; none when there was never a memory in it.
fn project_number(db: &Connection, name: &str) -> Result<Option<i64>, Wrong> {
    Ok(rows(db, "SELECT n FROM projects WHERE name = ?1", [name], |r| r.get(0))?.pop())
}

/// What a memory in this place holds as its project; a project that is new is made.
fn place_number(db: &Connection, place: Place) -> Result<Option<i64>, Wrong> {
    let Some(name) = place.project() else { return Ok(None) };
    run(db, "INSERT INTO projects (name) VALUES (?1) ON CONFLICT DO NOTHING", [name])?;
    project_number(db, name)
}

/// The memories linked to this one, in the order they were linked.
fn links(db: &Connection, n: i64) -> Result<Vec<Memory>, Wrong> {
    let sql = "SELECT m.* FROM linked l JOIN memories_shown m ON m.n = l.other WHERE l.memory = ?1 ORDER BY l.created_at, m.n";
    rows(db, sql, [n], memory)
}

/// The memory, refused when it is gone.
fn living(db: &Connection, id: &str) -> Result<Memory, Wrong> {
    let found = by_id(db, id)?;
    if found.gone_at.is_none() {
        return Ok(found);
    }
    let sql = "SELECT m.id FROM history h JOIN memories m ON m.n = h.other
         WHERE h.memory = ?1 AND h.event = 'replaced' ORDER BY h.n DESC LIMIT 1";
    let newer: Option<String> = rows(db, sql, [found.n], |r| r.get(0))?.pop();
    let why = match newer {
        Some(newer) => format!("{id} was replaced by {newer}"),
        None => format!("{id} was forgotten"),
    };
    Err(why.into())
}

fn record(db: &Connection, n: i64, event: &str, other: Option<i64>, reason: Option<&str>, old_text: Option<&str>) -> Result<(), Wrong> {
    let sql = "INSERT INTO history (memory, at, event, other, reason, old_text) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
    run(db, sql, params![n, now(), event, other, reason, old_text]).map(drop)
}

fn take_out(db: &Connection, n: i64, at: &str) -> Result<(), Wrong> {
    run(db, "UPDATE memories SET gone_at = ?2 WHERE n = ?1", params![n, at]).map(drop)
}

/// The place that was given, or the one that all these memories have.
fn common_place<'a>(given: Option<Place<'a>>, memories: impl Iterator<Item = &'a Memory>) -> Result<Option<Place<'a>>, Wrong> {
    if given.is_some() {
        return Ok(given);
    }
    let theirs: HashSet<Place> = memories.map(Place::of).collect();
    match theirs.len() {
        0 | 1 => Ok(theirs.into_iter().next()),
        _ => Err("these memories are not all in one place: say where the one that stays belongs, with project or with global: true".into()),
    }
}

/// The memory `n` takes the place of `old`: they are gone, and their links to living memories pass to it.
fn take_place(db: &Connection, n: i64, old: &[Memory], reason: Option<&str>) -> Result<(), Wrong> {
    let at = now();
    for memory in old {
        take_out(db, memory.n, &at)?;
        record(db, memory.n, "replaced", Some(n), reason, None)?;
    }
    for memory in old {
        let sql = "INSERT INTO links (a, b, created_at)
             SELECT min(m.n, ?2), max(m.n, ?2), ?3 FROM linked l JOIN memories m ON m.n = l.other
             WHERE l.memory = ?1 AND m.n <> ?2 AND m.gone_at IS NULL
             ON CONFLICT DO NOTHING";
        run(db, sql, params![memory.n, n, at])?;
    }
    Ok(())
}

impl Store {
    pub fn open(file: &Path) -> Result<Self, String> {
        let db = Connection::open(file).map_err(|e| format!("open {}: {e}", file.display()))?;
        Self::prepare(db).map_err(|e| format!("{}: {e}", file.display()))
    }

    fn prepare(db: Connection) -> Result<Self, String> {
        Self::prepare_with(db, &moves::NOW)
    }

    /// Makes the tables if there are none, and brings them up if they are older.
    fn prepare_with(db: Connection, tables: &moves::Tables) -> Result<Self, String> {
        // A change is one write at the end of a file of its own, and is on the disk when it is answered. The tables refuse
        // what points to nothing.
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;").map_err(failed)?;
        db.set_prepared_statement_cache_capacity(STATEMENTS);
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(failed)?;
        let empty: bool = db.query_row("SELECT NOT EXISTS (SELECT 1 FROM sqlite_schema)", [], |r| r.get(0)).map_err(failed)?;
        if empty {
            let make = format!("BEGIN; {} PRAGMA user_version = {}; COMMIT;", tables.schema, tables.version());
            db.execute_batch(&make).map_err(failed)?;
        } else if version != tables.version() {
            moves::bring_up(&db, tables, version)?;
        }
        let found = {
            let mut all = db.prepare("SELECT n, project, embedding FROM memories WHERE gone_at IS NULL").map_err(failed)?;
            all.query_map([], found).and_then(Iterator::collect).map_err(failed)?
        };
        Ok(Self { db, found })
    }

    /// Makes every vector anew that was made in another way than the embedder's; says how many.
    pub async fn renew_vectors(&mut self, embedder: &Embedder) -> Result<usize, String> {
        let texts: Vec<(i64, String)> = {
            let mut old = self.db.prepare("SELECT n, text FROM memories WHERE way <> ?1").map_err(failed)?;
            old.query_map([WAY], |r| Ok((r.get(0)?, r.get(1)?))).and_then(Iterator::collect).map_err(failed)?
        };
        if texts.is_empty() {
            return Ok(0);
        }
        let vectors = embedder.memories(&texts.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>()).await?;
        self.write(|db, changed| {
            for ((n, _), vector) in texts.iter().zip(&vectors) {
                run(db, "UPDATE memories SET way = ?2, embedding = ?3 WHERE n = ?1", params![n, WAY, blob(vector)])?;
                changed.push(*n);
            }
            Ok(())
        })?;
        Ok(vectors.len())
    }

    /// Makes a change, all of it or nothing. The work names the memories that are found in another way after it, or no longer.
    fn write<T>(&mut self, work: impl FnOnce(&Transaction, &mut Vec<i64>) -> Result<T, Wrong>) -> Result<T, Wrong> {
        let change = self.db.transaction().map_err(failed)?;
        let mut changed = Vec::new();
        let done = work(&change, &mut changed)?;
        let mut living = Vec::new();
        for n in &changed {
            living.extend(rows(&change, "SELECT n, project, embedding FROM memories WHERE n = ?1 AND gone_at IS NULL", [n], found)?);
        }
        change.commit().map_err(failed)?;
        for n in changed {
            self.found.remove(&n);
        }
        self.found.extend(living);
        Ok(done)
    }

    /// The id of the memory with this short or long id, or of the only one whose short id has this in it.
    pub fn find(&self, id: &str) -> Result<String, Wrong> {
        find::find(&self.db, id)
    }

    /// The projects that have a memory, also one that is gone.
    pub fn projects(&self) -> Result<Vec<String>, Wrong> {
        let sql = "SELECT name FROM projects p WHERE EXISTS (SELECT 1 FROM memories WHERE project = p.n) ORDER BY name";
        rows(&self.db, sql, [], |r| r.get(0))
    }

    /// The two values of `SEEN` for one who looks from `project`.
    fn seen(&self, project: Option<&str>) -> Result<(bool, Option<i64>), Wrong> {
        Ok(match project {
            None => (true, None),
            Some(name) => (false, project_number(&self.db, name)?),
        })
    }

    /// The memories seen from `project` that are most like the question, the best first.
    pub fn by_meaning(&self, question: &[f32], project: Option<&str>, limit: usize) -> Result<Vec<Hit>, Wrong> {
        let (all, project) = self.seen(project)?;
        let seen = self.found.iter().filter(|(_, f)| all || f.project.is_none() || f.project == project);
        let scores = nearest(seen.map(|(n, f)| (likeness(question, &f.vector), *n)).collect(), limit);
        let sql = "SELECT * FROM memories_shown WHERE n = ?1";
        scores.into_iter().map(|(score, n)| Ok(Hit { memory: one(&self.db, sql, [n], memory)?, score: Some(score) })).collect()
    }

    /// The project that most of the memories nearest to this vector are in; of two with as many, the one with the nearest.
    /// None while there are too few memories to tell by: in all projects, or in the caller's own, which could not be the most.
    pub fn nearest_project(&self, embedding: &[f32], own: Option<&str>) -> Result<Option<String>, Wrong> {
        if let Some(own) = own {
            let own = project_number(&self.db, own)?;
            if own.is_none() || self.found.values().filter(|f| f.project == own).count() < NEAREST {
                return Ok(None);
            }
        }
        let placed = self.found.iter().filter(|(_, f)| f.project.is_some());
        let near = nearest(placed.map(|(n, f)| (likeness(embedding, &f.vector), *n)).collect(), NEAREST);
        if near.len() < NEAREST {
            return Ok(None);
        }
        let near: Vec<Option<i64>> = near.iter().map(|(_, n)| self.found[n].project).collect();
        let count = |project: &Option<i64>| near.iter().filter(|p| *p == project).count();
        // Of equals the last is taken, so the nearest is looked at last.
        let most = near.iter().rev().max_by_key(|project| count(project));
        one(&self.db, "SELECT name FROM projects WHERE n = ?1", [most], |r| r.get(0)).map(Some)
    }

    /// The memories that hold these words side by side, or, when none does, any of them; the best first.
    pub fn by_words(&self, words: &str, project: Option<&str>, limit: usize) -> Result<Vec<Hit>, Wrong> {
        let quoted = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let any = words.split_whitespace().map(quoted).collect::<Vec<_>>().join(" OR ");
        let (all, project) = self.seen(project)?;
        let sql = format!(
            "SELECT s.* FROM memories_fts f JOIN memories m ON m.n = f.rowid JOIN memories_shown s ON s.n = m.n
             WHERE {SEEN} AND memories_fts MATCH ?3 ORDER BY f.rank LIMIT ?4"
        );
        for sought in [quoted(words), any] {
            let found = rows(&self.db, &sql, params![all, project, sought, limit as i64], |r| Ok(Hit { memory: memory(r)?, score: None }))?;
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }

    /// The living memories of `project`, or of every project, that are linked to this one.
    pub fn linked_in(&self, project: Option<&str>, memory: &Memory) -> Result<Vec<Memory>, Wrong> {
        let there = |m: &Memory| m.project.is_some() && (project.is_none() || m.project.as_deref() == project);
        Ok(links(&self.db, memory.n)?.into_iter().filter(|m| m.gone_at.is_none() && there(m)).collect())
    }

    /// A memory, those it is linked to, and everything that happened to it, the oldest first.
    pub fn read(&self, id: &str) -> Result<(Memory, Vec<Memory>, Vec<Event>), Wrong> {
        let db = &self.db;
        let found = by_id(db, id)?;
        let links = links(db, found.n)?;
        let sql = "SELECT m.id, h.at, h.event, o.id, h.reason, h.old_text
             FROM history h JOIN memories m ON m.n = h.memory LEFT JOIN memories o ON o.n = h.other
             WHERE h.memory = ?1 OR h.other = ?1 ORDER BY h.at, h.n";
        let events = rows(db, sql, [found.n], |r| {
            Ok(Event { memory_id: r.get(0)?, at: r.get(1)?, event: r.get(2)?, other_id: r.get(3)?, reason: r.get(4)?, old_text: r.get(5)? })
        })?;
        Ok((found, links, events))
    }

    /// One page of the memories seen from `project`, the newest first, and how many there are in all.
    pub fn list(&self, project: Option<&str>, global: Option<bool>, offset: usize, limit: usize) -> Result<(Vec<Memory>, usize), Wrong> {
        let (all, project) = self.seen(project)?;
        let which = format!("{SEEN} AND (?3 IS NULL OR (m.project IS NULL) = ?3)");
        let count = format!("SELECT count(*) FROM memories m WHERE {which}");
        let total: i64 = one(&self.db, &count, params![all, project, global], |r| r.get(0))?;
        // The page is found in the index alone, and only what stands on it is read.
        let page = format!(
            "SELECT s.* FROM (SELECT m.n, m.created_at FROM memories m WHERE {which} ORDER BY m.created_at DESC, m.n DESC LIMIT ?4 OFFSET ?5) p
             CROSS JOIN memories_shown s ON s.n = p.n ORDER BY p.created_at DESC, p.n DESC"
        );
        let page = rows(&self.db, &page, params![all, project, global, limit as i64, offset as i64], memory)?;
        Ok((page, total as usize))
    }

    /// Stores a memory. It takes over the place and the links of those it replaces, and these are gone.
    pub fn remember(&mut self, new: &New) -> Result<Memory, Wrong> {
        self.write(|db, changed| {
            let old = new.replaces.iter().map(|id| living(db, id)).collect::<Result<Vec<_>, _>>()?;
            let place = common_place(new.place, old.iter())?
                .or(new.own_project.map(Place::Project))
                .ok_or("no project: give one, or global: true, or name your own in the Project header of the MCP settings")?;
            let (id, long_id) = ids::new_ids(db, LETTER, "memories").map_err(failed)?;
            let sql = "INSERT INTO memories (id, long_id, project, text, source, created_at, way, embedding)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";
            let project = place_number(db, place)?;
            run(db, sql, params![id, long_id, project, new.text, new.source, now(), WAY, blob(new.embedding)])?;
            let n = db.last_insert_rowid();
            take_place(db, n, &old, new.reason)?;
            changed.extend(old.iter().map(|m| m.n).chain([n]));
            by_id(db, &id)
        })
    }

    /// Puts one passage in the place of another, which must stand once in the memory.
    pub fn passage(&self, id: &str, old: &str, new: &str) -> Result<Passage, Wrong> {
        let before = living(&self.db, id)?.text;
        let count = if old.is_empty() { 0 } else { before.matches(old).count() };
        match count {
            0 => Err(format!(
                "old: no text of {id} has this passage. It must be given exactly as it stands there; read(ids=[\"{id}\"]) shows it"
            )
            .into()),
            1 => {
                let text = before.replacen(old, new, 1);
                if text.trim().is_empty() {
                    return Err("text is empty".into());
                }
                Ok(Passage { before, text })
            }
            _ => Err(format!("old: the passage stands more than once in {id}. Give more of it, so that it stands there once").into()),
        }
    }

    /// Changes a memory under its id; the old text goes to its history. It takes the place of those it replaces.
    pub fn change(&mut self, id: &str, change: &Change) -> Result<Memory, Wrong> {
        if change.replaces.iter().any(|other| other == id) {
            return Err("a memory does not replace itself: give old and new to change one passage".into());
        }
        self.write(|db, changed| {
            let old = living(db, id)?;
            let replaced = change.replaces.iter().map(|id| living(db, id)).collect::<Result<Vec<_>, _>>()?;
            let place = common_place(change.place, replaced.iter().chain([&old]))?;
            let mut what = Vec::new();
            let passage = change.passage.filter(|(p, _)| p.before != p.text);
            if let Some((passage, embedding)) = passage {
                if passage.before != old.text {
                    return Err(format!("{id} changed in the meantime. read(ids=[\"{id}\"]) shows it").into());
                }
                let sql = "UPDATE memories SET text = ?2, way = ?3, embedding = ?4 WHERE n = ?1";
                run(db, sql, params![old.n, passage.text, WAY, blob(embedding)])?;
            }
            if let Some(place) = place.filter(|p| *p != Place::of(&old)) {
                run(db, "UPDATE memories SET project = ?2 WHERE n = ?1", params![old.n, place_number(db, place)?])?;
                let name = |p: Place| p.project().map_or("global".to_string(), |name| format!("project {name}"));
                what.push(format!("{} to {}", name(Place::of(&old)), name(place)));
            }
            if let Some(source) = change.source.filter(|s| old.source.as_deref() != Some(s)) {
                run(db, "UPDATE memories SET source = ?2 WHERE n = ?1", params![old.n, source])?;
                what.push(format!("source was {}", old.source.as_deref().unwrap_or("none")));
            }
            let itself = passage.is_some() || !what.is_empty();
            if !itself && replaced.is_empty() {
                return Err("nothing to change: the memory is like this already".into());
            }
            if itself {
                what.extend(change.reason.map(str::to_string));
                let reason = (!what.is_empty()).then(|| what.join("; "));
                record(db, old.n, "changed", None, reason.as_deref(), passage.map(|_| old.text.as_str()))?;
            }
            take_place(db, old.n, &replaced, change.reason)?;
            changed.extend(replaced.iter().map(|m| m.n).chain([old.n]));
            by_id(db, id)
        })
    }

    pub fn forget(&mut self, id: &str, reason: &str) -> Result<(), Wrong> {
        self.write(|db, changed| {
            let n = living(db, id)?.n;
            take_out(db, n, &now())?;
            changed.push(n);
            record(db, n, "forgotten", None, Some(reason), None)
        })
    }

    /// False: the link was there already.
    pub fn link(&mut self, one: &str, other: &str) -> Result<bool, Wrong> {
        if one == other {
            return Err("a memory is not linked to itself".into());
        }
        self.write(|db, _| {
            let (one, other) = (living(db, one)?.n, living(db, other)?.n);
            let sql = "INSERT INTO links (a, b, created_at) VALUES (min(?1, ?2), max(?1, ?2), ?3) ON CONFLICT DO NOTHING";
            run(db, sql, params![one, other, now()]).map(|n| n == 1)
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
