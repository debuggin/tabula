//! The ids that a tool gives to what it stores: a short one, which everybody sees and gives, and a long one beside it.
//!
//! Every tool has a letter, and both ids begin with it, so an id says which tool made it, and those of two tools never
//! collide. The rest is drawn at random and says nothing.
//!
//! This file is the same in every tool; the letter comes from outside.

use rusqlite::{Connection, Result};

/// All tools whose ids begin with a letter of their own.
const TOOLS: [(u8, &str, &str); 3] = [
    // The letter, the name, and what it is.
    (b'f', "forma", "the code search"),
    (b'p', "pensum", "the store of tasks"),
    (b't', "tabula", "the store of memories"),
];

/// The signs of a short id: no vowels, so that no words arise, and none that look alike.
const SIGNS: &[u8] = b"23456789bcdfghjkmnpqrstvwxyz";

/// How many of them a short id has after its letter and a hyphen.
const SHORT: usize = 5;

/// How many bytes a long id has, its letter among them. It is written in hex digits.
const LONG: usize = 16;

/// A new short id and a new long one for a row of `table`, which has them as `id` and `long_id`.
///
/// No row of the table ever had either of them, as long as none is ever deleted. The row has to be stored in the same
/// transaction, so that nobody else takes them before.
pub fn new_ids(db: &Connection, letter: u8, table: &str) -> Result<(String, String)> {
    let draw = |count: usize| -> Result<Vec<u8>> {
        let mut bytes = db.prepare_cached("SELECT randomblob(?1)")?;
        bytes.query_row([count as i64], |row| row.get(0))
    };
    let draw_short = || Ok(short_id(letter, &draw(SHORT)?));
    let draw_long = || Ok(long_id(letter, &draw(LONG - 1)?));
    let short = unused(db, table, "id", draw_short)?;
    let long = unused(db, table, "long_id", draw_long)?;
    Ok((short, long))
}

/// Says whose id this is when another tool than the one with this letter made it.
pub fn of_another_tool(id: &str, letter: u8) -> Option<String> {
    let (_, name, what) = TOOLS.iter().find(|(other, ..)| {
        let long = id.len() == 2 * LONG && id.bytes().all(|b| b.is_ascii_hexdigit());
        let begins = |mark: String| id.starts_with(&mark);
        *other != letter && (begins(short_id(*other, &[])) || long && begins(long_id(*other, &[])))
    })?;
    Some(format!("'{id}' is an id of {name}, {what}"))
}

fn short_id(letter: u8, drawn: &[u8]) -> String {
    let signs = drawn.iter().map(|b| SIGNS[*b as usize % SIGNS.len()]);
    let signs: String = signs.map(char::from).collect();
    format!("{}-{signs}", char::from(letter))
}

fn long_id(letter: u8, drawn: &[u8]) -> String {
    let bytes = [letter].into_iter().chain(drawn.iter().copied());
    bytes.map(|b| format!("{b:02x}")).collect()
}

/// Draws until an id comes that no row has in this column.
fn unused<D>(db: &Connection, table: &str, column: &str, mut draw: D) -> Result<String>
where
    D: FnMut() -> Result<String>,
{
    let sql = format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE {column} = ?1)");
    let mut taken = db.prepare_cached(&sql)?;
    loop {
        let id = draw()?;
        if !taken.query_row([&id], |row| row.get(0))? {
            return Ok(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        let things = "CREATE TABLE things (id TEXT UNIQUE, long_id TEXT UNIQUE)";
        db.execute_batch(things).unwrap();
        db
    }

    #[test]
    fn both_ids_begin_with_the_letter() {
        assert_eq!(short_id(b't', &[0, 27, 28, 255, 8]), "t-2z25b");
        assert_eq!(long_id(b't', &[0, 255, 16]), "7400ff10");
        let (short, long) = new_ids(&table(), b'p', "things").unwrap();
        assert!(short.starts_with("p-") && short.len() == 7, "{short}");
        assert!(long.starts_with("70") && long.len() == 32, "{long}");
    }

    #[test]
    fn an_id_that_was_given_is_drawn_again() {
        let db = table();
        let (short, long) = new_ids(&db, b't', "things").unwrap();
        let give = "INSERT INTO things VALUES (?1, ?2)";
        db.execute(give, [&short, &long]).unwrap();
        for (column, given) in [("id", &short), ("long_id", &long)] {
            let mut drawn = [given, given, "another", "one more"].into_iter();
            let draw = || Ok(drawn.next().unwrap().to_string());
            assert_eq!(unused(&db, "things", column, draw).unwrap(), "another");
            assert_eq!(drawn.next(), Some("one more"), "{column}");
        }
    }

    #[test]
    fn an_id_says_which_tool_made_it() {
        let told = |id: &str| of_another_tool(id, b't');
        for id in ["p-2z25b", "p-", &long_id(b'p', &[0; 15])] {
            let whose = format!("'{id}' is an id of pensum, the store of tasks");
            assert_eq!(told(id), Some(whose));
        }
        for id in ["t-2z25b", &long_id(b't', &[0; 15]), "2z25b", "70", "p", ""] {
            assert_eq!(told(id), None, "{id}");
        }
    }
}
