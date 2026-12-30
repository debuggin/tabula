//! The tables themselves: that every question finds what it needs by an index, that wrong data is refused, and that
//! the settings are as they should be.

use std::collections::BTreeSet;
use std::ffi::CStr;

use rusqlite::ffi;

use super::*;

/// Every index of the tables, with a question it is there for. An index that is not here is one too many; one that no
/// question uses is as good as taken away.
const INDEXES: [&str; 8] = [
    "sqlite_autoindex_projects_1", // a project by its name
    "sqlite_autoindex_memories_1", // a memory by its id or a part of it
    "sqlite_autoindex_memories_2", // a memory by its long id
    "memories_living",             // the pages of the list, and how many there are
    "memories_project",            // whether a project has a memory
    "links_back",                  // the links of the second of a pair; those of the first are found by the table's key
    "history_memory",              // what happened to a memory
    "history_other",               // what it took the place of
];

fn store() -> Store {
    Store::prepare(Connection::open_in_memory().unwrap()).unwrap()
}

/// A vector of length 1 along one of its numbers.
fn along(n: usize) -> Vec<f32> {
    (0..768).map(|i| f32::from(i == n)).collect()
}

fn new<'a>(text: &'a str, embedding: &'a [f32], project: Option<&'a str>, replaces: &'a [String]) -> New<'a> {
    let place = Some(project.map_or(Place::Global, Place::Project));
    New { text, embedding, place, own_project: None, source: Some("a test"), replaces, reason: None }
}

/// A store after everything was done and asked that the tools do and ask.
pub(super) fn asked() -> Store {
    let mut store = store();
    let mut save = |text, n, project, replaces: &[String]| store.remember(&new(text, &along(n), project, replaces)).unwrap().id;
    let one = save("a green lamp", 1, Some("alpha"), &[]);
    let two = save("a blue buoy", 2, Some("alpha"), &[]);
    let three = save("a brass bell", 3, None, &[]);
    assert!(store.link(&one, &two).unwrap());
    assert!(!store.link(&two, &one).unwrap());
    let four = store.remember(&new("a red lamp", &along(4), Some("beta"), std::slice::from_ref(&one))).unwrap().id;
    assert_eq!(store.forget(&one, "why").unwrap_err().to_string(), format!("{one} was replaced by {four}"));
    let vector = along(5);
    let passage = store.passage(&four, "red", "white").unwrap();
    let change = Change {
        passage: Some((&passage, &vector)),
        place: Some(Place::Project("gamma")),
        source: Some("another"),
        replaces: std::slice::from_ref(&three),
        reason: Some("why"),
    };
    store.change(&four, &change).unwrap();
    store.forget(&two, "why").unwrap();
    assert_eq!(store.find(&four[2..]).unwrap(), four);
    let (memory, links, events) = store.read(&four).unwrap();
    assert_eq!((links.len(), events.len()), (1, 3));
    for project in [None, Some("alpha")] {
        assert_eq!(store.linked_in(project, &memory).unwrap().len(), 0, "what it was linked to is gone");
    }
    // The only memory of beta has moved to gamma.
    assert_eq!(store.projects().unwrap(), ["alpha", "gamma"]);
    for project in [None, Some("gamma")] {
        assert_eq!(store.list(project, None, 0, 10).unwrap().1, 1);
        assert_eq!(store.by_words("white lamp", project, 10).unwrap().len(), 1);
        let hits = store.by_meaning(&vector, project, 10).unwrap();
        assert_eq!(hits.iter().map(|hit| &hit.memory.id).collect::<Vec<_>>(), [&four]);
    }
    for _ in 0..NEAREST {
        store.remember(&new("filler", &along(9), Some("omega"), &[])).unwrap();
    }
    assert_eq!(store.nearest_project(&along(1), Some("omega")).unwrap().unwrap(), "omega");
    for memory in store.list(None, None, 0, NEAREST).unwrap().0 {
        store.forget(&memory.id, "only to be asked").unwrap();
    }
    store
}

#[test]
fn one_passage_is_changed_alone_and_the_history_keeps_the_old_text() {
    let mut store = store();
    let before = "  “Café”\r\n\tred lamp  \nblue lamp\u{a0}\n";
    let id = store.remember(&new(before, &along(1), None, &[])).unwrap().id;
    for old in ["", "Red", "red lamp\n"] {
        assert!(store.passage(&id, old, "white").unwrap_err().to_string().contains("exactly as it stands"));
    }
    assert!(store.passage(&id, "lamp", "light").unwrap_err().to_string().contains("more than once"));
    assert!(store.passage(&id, before, "").is_err());
    let passage = store.passage(&id, "red lamp  \n", "green lamp\n").unwrap();
    let other = store.passage(&id, "blue ", "").unwrap();
    let vector = along(2);
    let change = Change { passage: Some((&passage, &vector)), place: None, source: None, replaces: &[], reason: None };
    store.change(&id, &change).unwrap();
    // The second edit was prepared before the first was saved.
    let stale = Change { passage: Some((&other, &vector)), ..change };
    assert!(store.change(&id, &stale).is_err());
    let (memory, _, history) = store.read(&id).unwrap();
    assert_eq!(memory.text.as_bytes(), "  “Café”\r\n\tgreen lamp\nblue lamp\u{a0}\n".as_bytes());
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].old_text.as_deref(), Some(before));
}

/// All statements the connection keeps prepared.
#[allow(unsafe_code)]
fn kept(db: &Connection) -> Vec<String> {
    let mut kept = Vec::new();
    // SAFETY: the connection is open and used by this thread only, and a prepared statement has its text for as long as it lives.
    unsafe {
        let mut statement = ffi::sqlite3_next_stmt(db.handle(), std::ptr::null_mut());
        while !statement.is_null() {
            kept.push(CStr::from_ptr(ffi::sqlite3_sql(statement)).to_str().unwrap().to_string());
            statement = ffi::sqlite3_next_stmt(db.handle(), statement);
        }
    }
    kept
}

pub(super) fn texts(db: &Connection, sql: &str) -> Vec<String> {
    rows(db, sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn every_question_finds_its_rows_by_an_index() {
    let store = asked();
    // Those of the word index are its own.
    let mut statements = kept(&store.db);
    statements.retain(|sql| !sql.contains("'main'.") && !sql.contains("\"main\"."));
    assert!((20..STATEMENTS).contains(&statements.len()), "{statements:#?}");
    let (mut used, mut whole) = (BTreeSet::new(), Vec::new());
    for sql in statements {
        let mut plan = store.db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        for step in plan.raw_query().mapped(|row| row.get::<_, String>(3)) {
            let step = step.unwrap();
            if std::env::var_os("SHOW_PLANS").is_some() {
                println!("{step}  <-  {sql}");
            }
            let words: Vec<&str> = step.split(' ').collect();
            if let Some(at) = words.iter().position(|word| *word == "INDEX") {
                used.insert(words[at + 1].to_string());
            }
            // A part of an id is sought in all of them, but only in their index. The projects are few. `p` is the page that was
            // found, `l` the links of one memory, and a constant row is no table.
            let meant = ["p", "l", "CONSTANT"].contains(&words[1])
                || step.contains("VIRTUAL TABLE")
                || step == "SCAN memories USING COVERING INDEX sqlite_autoindex_memories_1";
            if step.contains("AUTOMATIC") || words[0] == "SCAN" && !meant {
                whole.push(format!("{step}: {sql}"));
            }
        }
    }
    assert_eq!(whole, Vec::<String>::new());
    let list = "EXPLAIN QUERY PLAN SELECT count(*) FROM memories WHERE gone_at IS NULL AND (project IS NULL OR project = 1)";
    let list = rows(&store.db, list, [], |r| r.get::<_, String>(3)).unwrap();
    assert_eq!(list, ["SEARCH memories USING COVERING INDEX memories_living (gone_at=?)"]);
    let there = BTreeSet::from_iter(texts(&store.db, "SELECT name FROM sqlite_schema WHERE type = 'index'"));
    let wanted = BTreeSet::from(INDEXES.map(String::from));
    assert_eq!(there, wanted);
    used.retain(|index| there.contains(index));
    assert_eq!(used, wanted);
}

#[test]
fn the_tables_refuse_what_cannot_be() {
    let store = asked();
    let refused = |what: &str, sql: &str| {
        let told = store.db.execute(sql, []).map_err(|e| e.to_string()).expect_err(what);
        assert!(told.contains("constraint failed") || told.contains("cannot store"), "{what}: {told}");
    };
    let time = "'2026-01-01T00:00:00+00:00'";
    let with_long = |id: &str, long_id: &str, project: &str, text: &str, source: &str, at: &str, way: &str| {
        format!(
            "INSERT INTO memories (id, long_id, project, text, source, created_at, way, embedding)
             VALUES ({id}, {long_id}, {project}, {text}, {source}, {at}, {way}, x'00')"
        )
    };
    let memory = |id: &str, project: &str, text: &str, source: &str, at: &str, way: &str| {
        with_long(id, "'74' || lower(hex(randomblob(15)))", project, text, source, at, way)
    };
    store.db.execute(&memory("'t-22222'", "NULL", "'t'", "NULL", time, "0"), []).expect("one whose vector is still to be made");
    refused("a project without a name", "INSERT INTO projects (name) VALUES ('')");
    refused("a project twice", "INSERT INTO projects (name) VALUES ('alpha')");
    refused("an id twice", &memory("'t-22222'", "NULL", "'t'", "NULL", time, "0"));
    refused("an id of another kind", &memory("'p-22222'", "NULL", "'t'", "NULL", time, "0"));
    refused("an id with a sign that is not drawn", &memory("'t-2222l'", "NULL", "'t'", "NULL", time, "0"));
    refused("a long id that is too short", &with_long("'t-22223'", "'74'", "NULL", "'t'", "NULL", time, "0"));
    let task = "'70' || lower(hex(randomblob(15)))";
    refused("a long id of another tool", &with_long("'t-22223'", task, "NULL", "'t'", "NULL", time, "0"));
    let long = "(SELECT long_id FROM memories WHERE n = 1)";
    refused("a long id twice", &with_long("'t-22223'", long, "NULL", "'t'", "NULL", time, "0"));
    refused("an id that is too short", &memory("'t-2222'", "NULL", "'t'", "NULL", time, "0"));
    refused("a project that is not there", &memory("'t-22223'", "99", "'t'", "NULL", time, "0"));
    refused("an empty text", &memory("'t-22223'", "NULL", "''", "NULL", time, "0"));
    refused("an empty source", &memory("'t-22223'", "NULL", "'t'", "''", time, "0"));
    refused("a time of another zone", &memory("'t-22223'", "NULL", "'t'", "NULL", "'2026-01-01T00:00:00+02:00'", "0"));
    refused("a vector that is too short", &memory("'t-22223'", "NULL", "'t'", "NULL", time, "1"));
    refused("gone at no time", "UPDATE memories SET gone_at = 'yesterday'");
    let link = |a: i64, b: i64, at: &str| format!("INSERT INTO links (a, b, created_at) VALUES ({a}, {b}, {at})");
    refused("a link to itself", &link(1, 1, time));
    refused("a link the wrong way round", &link(4, 3, time));
    refused("a link twice", &link(1, 2, time));
    refused("a link to nothing", &link(1, 99, time));
    refused("a link at no time", &link(3, 4, "'now'"));
    let event = |memory: i64, at: &str, event: &str, more: &str| {
        format!("INSERT INTO history (memory, at, event, other, reason, old_text) VALUES ({memory}, {at}, '{event}', {more})")
    };
    refused("what happened to nothing", &event(99, time, "changed", "NULL, NULL, NULL"));
    refused("what happened at no time", &event(1, "''", "changed", "NULL, NULL, NULL"));
    refused("what cannot happen", &event(1, time, "burnt", "NULL, NULL, NULL"));
    refused("replaced by nobody", &event(1, time, "replaced", "NULL, NULL, NULL"));
    refused("replaced by nothing", &event(1, time, "replaced", "99, NULL, NULL"));
    refused("replaced by itself", &event(1, time, "replaced", "1, NULL, NULL"));
    refused("changed by another", &event(1, time, "changed", "2, NULL, NULL"));
    refused("forgotten without a reason", &event(1, time, "forgotten", "NULL, NULL, NULL"));
    refused("an empty reason", &event(1, time, "changed", "NULL, '', NULL"));
    refused("an empty old text", &event(1, time, "changed", "NULL, NULL, ''"));
    refused("an old text of what did not change", &event(1, time, "forgotten", "NULL, 'why', 'old'"));
    refused("the end of a memory", "DELETE FROM memories WHERE n = 1");
    refused("the end of a project", "DELETE FROM projects WHERE n = 1");
}

#[test]
fn a_change_that_fails_leaves_everything_as_it_was() {
    let mut store = asked();
    let found = |store: &Store| store.found.iter().map(|(n, f)| (*n, f.project, f.vector.clone())).collect::<Vec<_>>();
    let before = (found(&store), texts(&store.db, "SELECT id || ifnull(gone_at, '') FROM memories"), store.projects().unwrap());
    let four = store.list(None, None, 0, 1).unwrap().0.remove(0).id;
    // It fails at the vector, after the project was made and with a memory to replace.
    store.remember(&new("a short one", &[1.0], Some("delta"), &[four])).err().expect("too short");
    assert_eq!((found(&store), texts(&store.db, "SELECT id || ifnull(gone_at, '') FROM memories"), store.projects().unwrap()), before);
}

#[test]
fn what_is_found_is_what_the_file_holds() {
    let store = asked();
    let mut question = store.db.prepare("SELECT n, project, embedding FROM memories WHERE gone_at IS NULL").unwrap();
    let read: BTreeMap<i64, Found> = question.query_map([], found).unwrap().map(Result::unwrap).collect();
    let plain = |all: &BTreeMap<i64, Found>| all.iter().map(|(n, f)| (*n, f.project, f.vector.clone())).collect::<Vec<_>>();
    assert_eq!(plain(&store.found), plain(&read));
    assert_eq!(read.len(), 1);
}

#[test]
fn the_connection_is_set_as_it_should_be() {
    let file = std::env::temp_dir().join(format!("tabula-settings-{}.db", uuid::Uuid::now_v7()));
    let store = Store::open(&file).unwrap();
    let setting = |name: &str| texts(&store.db, &format!("SELECT CAST({name} AS TEXT) FROM pragma_{name}")).remove(0);
    assert_eq!(["journal_mode", "synchronous", "foreign_keys", "user_version"].map(setting), ["wal", "2", "1", "3"]);
    drop(store);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn what_the_tables_cannot_do_is_a_fault_and_what_is_asked_wrongly_is_refused() {
    let store = store();
    assert!(matches!(store.find("t-22222"), Err(Wrong::Refused(_))));
    store.db.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE memories;").unwrap();
    assert!(matches!(store.find("t-22222"), Err(Wrong::Broke(_))));
}
