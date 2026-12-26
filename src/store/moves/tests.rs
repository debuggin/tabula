//! The way of a store to newer tables, with changes of tables made up for it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::Connection;

use super::super::tests::{asked, texts};
use super::super::{Store, rows};
use super::{NOW, Step, Tables, columns_of, tables_of};

/// Names the store on which a process of its own ends in the middle of the way, and after how many looks it ends.
const CUT_OFF_VAR: &str = "TABULA_TEST_CUT_OFF";

/// How the process ends that is cut off.
const CUT_OFF: i32 = 9;

/// Two versions on: the memories get a size, which is 3 only when the steps come in their order, and their sources another name.
const STEPS: [Step; 2] = [
    Step { sql: "ALTER TABLE moved.memories ADD COLUMN size INTEGER; UPDATE moved.memories SET size = 1;", changes: &[] },
    Step {
        sql: "UPDATE moved.memories SET size = size * 3; UPDATE moved.memories SET source = 'from ' || source;",
        changes: &["memories.source"],
    },
];

fn schema() -> String {
    let old = "way INTEGER NOT NULL,";
    assert!(NOW.schema.contains(old));
    NOW.schema.replace(old, &format!("size INTEGER NOT NULL CHECK (size > 0), {old}"))
}

fn later<'a>(schema: &'a str, steps: &'a [Step]) -> Tables<'a> {
    Tables { schema, first: NOW.version(), steps }
}

fn path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("tabula-{name}-{}.db", uuid::Uuid::now_v7()))
}

/// A store in a file, with something of everything in it.
fn store(name: &str) -> PathBuf {
    let path = path(name);
    asked().db.execute("VACUUM INTO ?1", [path.to_str().unwrap()]).unwrap();
    path
}

fn open(path: &Path, tables: &Tables) -> Result<Store, String> {
    Store::prepare_with(Connection::open(path).unwrap(), tables)
}

/// Every row of every table, with each column by its name; `also` is what to read of the memories in place of two columns.
fn content(db: &Connection, size: &str, source: &str) -> Vec<String> {
    let mut content = Vec::new();
    for table in tables_of(db, "main").unwrap() {
        let mut columns = columns_of(db, "main", &table).unwrap();
        columns.retain(|column| column != "size");
        let mut read: Vec<String> = columns.iter().map(|c| format!("'{c}', {}", if c == "source" { source } else { c })).collect();
        if table == "memories" {
            read.push(format!("'size', {size}"));
        }
        let read = read.join(", ").replace("'embedding', embedding", "'embedding', hex(embedding)");
        content.extend(texts(db, &format!("SELECT '{table} ' || json_object({read}) FROM {table} ORDER BY 1")));
    }
    content
}

fn as_it_was(store: &Store) -> Vec<String> {
    content(&store.db, "NULL", "source")
}

/// What the store holds after the two steps.
fn as_it_becomes(store: &Store) -> Vec<String> {
    content(&store.db, "3", "'from ' || source")
}

fn as_it_became(store: &Store) -> Vec<String> {
    content(&store.db, "size", "source")
}

/// The version and the tables as they were made.
fn made(store: &Store) -> Vec<String> {
    let sql = "SELECT 'version ' || user_version FROM pragma_user_version
        UNION ALL SELECT type || ' ' || name || ' ' || ifnull(sql, '') FROM sqlite_schema ORDER BY 1";
    texts(&store.db, sql)
}

fn check_words(store: &Store) {
    assert_eq!(store.by_words("white lamp", None, 10).unwrap().len(), 1);
    store.db.execute("INSERT INTO memories_fts(memories_fts, rank) VALUES ('integrity-check', 1)", []).unwrap();
}

#[test]
fn a_store_in_use_comes_to_newer_tables_with_all_that_is_in_it() {
    let path = store("moves");
    let old = open(&path, &NOW).unwrap();
    let (before, wanted) = (as_it_was(&old), as_it_becomes(&old));
    for table in ["projects", "memories", "links", "history"] {
        assert!(before.iter().any(|row| row.starts_with(table)), "{table}");
    }
    drop(old);

    let schema = schema();
    let tables = later(&schema, &STEPS);
    let new = open(&path, &tables).unwrap();
    assert_eq!(as_it_became(&new), wanted);
    assert_eq!(made(&new), made(&Store::prepare_with(Connection::open_in_memory().unwrap(), &tables).unwrap()));
    // The words and the vectors are found, and wrong links are refused again.
    check_words(&new);
    assert_eq!(new.found.len(), 1);
    assert!(new.db.execute("DELETE FROM projects", []).is_err());
    drop(new);

    // The next time it is simply opened, and what it was is beside it.
    assert_eq!(as_it_became(&open(&path, &tables).unwrap()), wanted);
    let copy = path.with_extension(format!("tables-{}.db", NOW.version()));
    assert_eq!(as_it_was(&open(&copy, &NOW).unwrap()), before);

    // To the program before it, it is a newer one.
    let told = open(&path, &NOW).err().unwrap();
    assert!(told.contains("made by a newer program"), "{told}");
    assert_eq!(as_it_became(&open(&path, &tables).unwrap()), wanted);
}

#[test]
fn a_store_from_before_the_first_use_is_refused_and_left_as_it_is() {
    let path = store("older");
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", NOW.first - 1).unwrap();
    let state = "SELECT user_version || ' ' || (SELECT count(*) FROM memories) FROM pragma_user_version";
    let before = texts(&db, state);
    drop(db);
    let told = open(&path, &NOW).err().unwrap();
    assert!(told.contains(&format!("tables of version {}", NOW.first - 1)), "{told}");
    let db = Connection::open(&path).unwrap();
    assert_eq!(texts(&db, state), before);
}

#[test]
fn a_step_that_would_lose_something_leaves_the_store_as_it_is() {
    let path = store("loses");
    let old = open(&path, &NOW).unwrap();
    let before = (as_it_was(&old), made(&old));
    drop(old);
    let (same, with_size) = (NOW.schema.to_string(), schema());
    let (pinned, unpinned) = ("pinned INTEGER NOT NULL CHECK (pinned IN (0, 1)),", ", project, pinned)");
    assert!(same.contains(pinned) && same.contains(unpinned) && same.contains("m.pinned, "));
    let without = same.replace(pinned, "").replace(unpinned, ", project)").replace("m.pinned, ", "");
    for (sql, schema, why) in [
        ("DELETE FROM moved.links", &same, "'links' has 0 rows and had"),
        ("UPDATE moved.memories SET text = 'x' WHERE n = 1", &same, "1 rows of 'memories' are not as they were"),
        ("UPDATE moved.memories SET embedding = zeroblob(3072) WHERE n = 1", &same, "1 rows of 'memories' are not as they were"),
        ("ALTER TABLE moved.memories DROP COLUMN pinned", &without, "the column 'pinned' of 'memories' would be lost"),
        ("ALTER TABLE moved.links RENAME TO pairs", &same, "no place for 'pairs'"),
        ("", &without, "no column named pinned"),
        ("", &with_size, "NOT NULL constraint failed: memories.size"),
        ("no SQL", &same, "syntax error"),
    ] {
        let steps = [Step { sql, changes: &[] }];
        let told = open(&path, &later(schema, &steps)).err().unwrap_or_else(|| panic!("{sql} went through"));
        assert!(told.contains(why) && told.contains("the store stays with its tables"), "{sql}: {told}");
        let left = open(&path, &NOW).unwrap();
        assert_eq!((as_it_was(&left), made(&left)), before, "{sql}");
    }
}

/// Opens the store with the later tables and calls `at` with the number of each look SQLite takes on the way.
fn open_and_look(path: &Path, mut at: impl FnMut(usize) + Send + 'static) {
    let mut db = Connection::open(path).unwrap();
    let mut look = 0;
    let looks = move || {
        look += 1;
        at(look);
        false
    };
    db.progress_handler(100, Some(looks)).unwrap();
    Store::prepare_with(db, &later(&schema(), &STEPS)).unwrap();
}

#[test]
fn a_way_that_is_cut_off_leaves_the_old_store_or_the_new_one() {
    if let Ok(what) = std::env::var(CUT_OFF_VAR) {
        let (end, path) = what.split_once(' ').unwrap();
        let end: usize = end.parse().unwrap();
        open_and_look(Path::new(path), move |look| {
            if look == end {
                std::process::exit(CUT_OFF); // nothing is taken back or closed
            }
        });
        return;
    }

    let whole = store("before");
    let old = open(&whole, &NOW).unwrap();
    let (before, wanted) = (as_it_was(&old), as_it_becomes(&old));
    drop(old);
    let looks = Arc::new(AtomicUsize::new(0));
    let seen = looks.clone();
    let looked = path("looks");
    std::fs::copy(&whole, &looked).unwrap();
    open_and_look(&looked, move |look| seen.store(look, Ordering::Relaxed));
    let looks = looks.load(Ordering::Relaxed);
    assert!(looks > 21, "{looks}");

    let schema = schema();
    let this = std::thread::current().name().unwrap().to_string();
    for part in 1..=20 {
        let path = path(&format!("cut-off-{part}"));
        std::fs::copy(&whole, &path).unwrap();
        let ended = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &this])
            .env(CUT_OFF_VAR, format!("{} {}", looks * part / 21, path.display()))
            .output()
            .unwrap();
        assert_eq!(ended.status.code(), Some(CUT_OFF), "{part}: {ended:?}");

        // The version says which of the two it is, and all of that one is there.
        let left = Connection::open(&path).unwrap();
        assert_eq!(texts(&left, "PRAGMA integrity_check"), ["ok"], "{part}");
        let version = rows(&left, "PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap()[0];
        drop(left);
        if version == NOW.version() {
            assert_eq!(as_it_was(&open(&path, &NOW).unwrap()), before, "{part}");
        }
        // The next start ends what was cut off.
        let new = open(&path, &later(&schema, &STEPS)).unwrap();
        assert_eq!(as_it_became(&new), wanted, "{part}");
        check_words(&new);
    }
}
