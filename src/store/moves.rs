//! The way of a store from older tables to those of now.
//!
//! It is gone when a store of an older version is opened. First the store is copied into a file beside it, which stays.
//! Then, in one transaction, the rows are taken out, brought to the new form one version after the other, and put into new
//! tables made by `schema.sql`; everything that no step says it changes is compared with the copy. So the store is the old one
//! until the transaction is on the disk, and from then on the new one. The word index is not taken along: the new tables make
//! it as the texts come in.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::{failed, one, rows, run};

#[cfg(test)]
mod tests;

/// The tables a program works with, and the way to them.
pub(super) struct Tables<'a> {
    pub schema: &'a str,
    /// The first version that was in use. There is no way from an older one.
    pub first: i64,
    /// One for each version after the first.
    pub steps: &'a [Step],
}

/// How the rows of one version become those of the next.
pub(super) struct Step {
    /// Works on `moved`, where each table has its columns and rows and nothing else: no key, no index, no condition.
    pub sql: &'static str,
    /// What is not the same afterwards, or gone: "table.column", or "table" for all of it. What is not named here is compared,
    /// and the way ends when it differs.
    pub changes: &'static [&'static str],
}

/// A change of `schema.sql` is a new step here; the version follows from it.
pub(super) const NOW: Tables = Tables { schema: include_str!("schema.sql"), first: 3, steps: &[] };

impl Tables<'_> {
    pub const fn version(&self) -> i64 {
        self.first + self.steps.len() as i64
    }
}

/// Brings a store of another version to the tables of now, or says why that cannot be; it is then as it was.
pub(super) fn bring_up(db: &Connection, tables: &Tables, from: i64) -> Result<(), String> {
    let (first, to) = (tables.first, tables.version());
    if from > to {
        return Err(format!("this store has tables of version {from}, made by a newer program; this one works with version {to}"));
    }
    if from < first {
        return Err(format!(
            "this store has tables of version {from}; this program works with version {to} and knows the way from version {first} on"
        ));
    }
    let steps = &tables.steps[(from - first) as usize..];
    let store = PathBuf::from(db.path().ok_or("the store is not a file")?);
    let copy = copy(db, &store, from).map_err(|e| format!("the copy of the store before its move: {e}"))?;
    db.execute("ATTACH ?1 AS copy", [text(&copy)?]).map_err(failed)?;
    // The rows come in table by table; all links are checked at the end.
    db.execute_batch("ATTACH '' AS moved; PRAGMA foreign_keys = OFF;").map_err(failed)?;
    // Dropped without a commit it takes back what was done.
    let change = db.unchecked_transaction().map_err(failed)?;
    go(&change, tables, steps)
        .and_then(|()| Ok(change.commit().map_err(failed)?))
        .map_err(|e| format!("the store stays with its tables of version {from}, because the move to version {to} failed: {e}"))?;
    db.execute_batch("DETACH moved; DETACH copy; PRAGMA foreign_keys = ON;").map_err(failed)?;
    eprintln!("the store went from tables of version {from} to version {to}; as it was before, it is in {}", copy.display());
    Ok(())
}

/// Copies the store into a file beside it that stands alone, and checks the copy.
fn copy(db: &Connection, store: &Path, version: i64) -> Result<PathBuf, String> {
    let copy = store.with_extension(format!("tables-{version}.db"));
    let part = store.with_extension(format!("tables-{version}.part"));
    let on_disk = |e: std::io::Error| format!("{}: {e}", part.display());
    // Of a move that was cut off.
    if part.exists() {
        std::fs::remove_file(&part).map_err(on_disk)?;
    }
    db.execute("VACUUM INTO ?1", [text(&part)?]).map_err(failed)?;
    std::fs::File::options().write(true).open(&part).and_then(|file| file.sync_all()).map_err(on_disk)?;
    let written = Connection::open(&part).map_err(failed)?;
    let damage: String = one(&written, "PRAGMA integrity_check", [], |r| r.get(0))?;
    if damage != "ok" {
        return Err(format!("it is damaged: {damage}"));
    }
    check_links(&written)?;
    written.close().map_err(|(_, e)| failed(e))?;
    std::fs::rename(&part, &copy).map_err(on_disk)?;
    Ok(copy)
}

fn text(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| format!("{} is not Unicode", path.display()))
}

fn go(db: &Connection, tables: &Tables, steps: &[Step]) -> Result<(), String> {
    let old = tables_of(db, "main")?;
    for table in &old {
        same(db, table, &columns_of(db, "copy", table)?)?;
        run(db, &format!("CREATE TABLE moved.{table} AS SELECT * FROM main.{table}"), [])?;
    }
    for step in steps {
        db.execute_batch(step.sql).map_err(failed)?;
    }

    // The word index goes before the table it reads.
    let sql = "SELECT iif(type = 'view', 'VIEW', 'TABLE'), name FROM pragma_table_list
         WHERE schema = 'main' AND type <> 'shadow' AND name NOT LIKE 'sqlite_%'
         ORDER BY type = 'view' DESC, type = 'virtual' DESC";
    for (what, name) in rows(db, sql, [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        db.execute_batch(&format!("DROP {what} main.{name}")).map_err(failed)?;
    }
    db.execute_batch(tables.schema).map_err(failed)?;
    db.pragma_update(Some("main"), "user_version", tables.version()).map_err(failed)?;

    let new = tables_of(db, "main")?;
    for table in tables_of(db, "moved")? {
        if !new.contains(&table) {
            return Err(format!("the new tables have no place for '{table}'"));
        }
        let columns = columns_of(db, "moved", &table)?.join(", ");
        let sql = format!("INSERT INTO main.{table} ({columns}) SELECT {columns} FROM moved.{table}");
        run(db, &sql, []).map_err(|e| format!("table '{table}': {e}"))?;
    }

    let changed = |what: &str| steps.iter().any(|step| step.changes.contains(&what));
    for table in old.iter().filter(|table| !changed(table)) {
        if !new.contains(table) {
            return Err(format!("the table '{table}' would be lost"));
        }
        let mut columns = columns_of(db, "copy", table)?;
        columns.retain(|column| !changed(&format!("{table}.{column}")));
        let there = columns_of(db, "main", table)?;
        if let Some(lost) = columns.iter().find(|column| !there.contains(column)) {
            return Err(format!("the column '{lost}' of '{table}' would be lost"));
        }
        same(db, table, &columns)?;
    }
    check_links(db)
}

/// The tables with rows of their own, without the word index and what belongs to it.
fn tables_of(db: &Connection, schema: &str) -> Result<Vec<String>, String> {
    let sql = "SELECT name FROM pragma_table_list
        WHERE schema = ?1 AND type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name";
    Ok(rows(db, sql, [schema], |r| r.get(0))?)
}

fn columns_of(db: &Connection, schema: &str, table: &str) -> Result<Vec<String>, String> {
    Ok(rows(db, "SELECT name FROM pragma_table_info(?1, ?2) ORDER BY cid", [table, schema], |r| r.get(0))?)
}

/// Checks that a table has as many rows as in the copy, and the same in these columns.
fn same(db: &Connection, table: &str, columns: &[String]) -> Result<(), String> {
    let columns = columns.join(", ");
    let count = |sql: String| one(db, &sql, [], |r| r.get::<_, i64>(0));
    let there = count(format!("SELECT count(*) FROM main.{table}"))?;
    let before = count(format!("SELECT count(*) FROM copy.{table}"))?;
    if there != before {
        return Err(format!("'{table}' has {there} rows and had {before}"));
    }
    if columns.is_empty() {
        return Ok(());
    }
    for (this, other) in [("copy", "main"), ("main", "copy")] {
        let differ =
            count(format!("SELECT count(*) FROM (SELECT {columns} FROM {this}.{table} EXCEPT SELECT {columns} FROM {other}.{table})"))?;
        if differ > 0 {
            return Err(format!("{differ} rows of '{table}' are not as they were"));
        }
    }
    Ok(())
}

/// Checks that every link leads to a row.
fn check_links(db: &Connection) -> Result<(), String> {
    let broken: Vec<String> = rows(db, "SELECT DISTINCT \"table\" FROM pragma_foreign_key_check", [], |r| r.get(0))?;
    if broken.is_empty() { Ok(()) } else { Err(format!("there are links to nowhere in: {}", broken.join(", "))) }
}
