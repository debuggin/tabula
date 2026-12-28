//! Which memory is meant by an id that somebody gives.

use rusqlite::{Connection, OptionalExtension};

use super::{LETTER, failed, first_line, one, rows};
use crate::ids;
use crate::wrong::Wrong;

/// How many memories are named when a part of an id fits several.
const NAMED: usize = 20;

/// The short id of the memory with this short or long id, or of the only one whose short id has this in it.
pub(super) fn find(db: &Connection, id: &str) -> Result<String, Wrong> {
    let exact = db
        .prepare_cached("SELECT id FROM memories WHERE id = ?1 OR long_id = ?1")
        .and_then(|mut question| question.query_row([id], |r| r.get(0)).optional())
        .map_err(failed)?;
    if let Some(id) = exact {
        return Ok(id);
    }
    let mut fitting: Vec<(i64, String)> = if id.is_empty() {
        Vec::new()
    } else {
        // With the plus the ids are gone through in their index and then sorted, instead of reading every memory.
        rows(db, "SELECT n, id FROM memories WHERE instr(id, ?1) > 0 ORDER BY +n", [id], |r| Ok((r.get(0)?, r.get(1)?)))?
    };
    match fitting.len() {
        0 => Err(ids::of_another_tool(id, LETTER)
            .unwrap_or_else(|| format!("There is no memory '{id}'. recall finds one by its meaning"))
            .into()),
        1 => Ok(fitting.remove(0).1),
        several => {
            let named = fitting.iter().take(NAMED).map(|(n, id)| {
                let text = one(db, "SELECT text FROM memories WHERE n = ?1", [n], |r| r.get::<_, String>(0))?;
                Ok(format!("{id} ({})", first_line(&text)))
            });
            let named = named.collect::<Result<Vec<_>, Wrong>>()?;
            let more = match several - named.len() {
                0 => String::new(),
                more => format!(", and {more} more"),
            };
            Err(format!("'{id}' fits {several} memories: {}{more}", named.join(", ")).into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{New, Place, Store};
    use super::*;

    fn store_with(count: usize) -> (Store, Vec<String>) {
        let mut store = Store::prepare(Connection::open_in_memory().unwrap()).unwrap();
        let ids = (0..count).map(|n| {
            let text = format!("lamp {n}");
            let new = New {
                text: &text,
                embedding: &[0.0; 768],
                place: Some(Place::Global),
                own_project: None,
                source: None,
                replaces: &[],
                reason: None,
            };
            store.remember(&new).unwrap().id
        });
        let ids = ids.collect();
        (store, ids)
    }

    fn long_id(store: &Store, id: &str) -> String {
        one(&store.db, "SELECT long_id FROM memories WHERE id = ?1", [id], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_memory_is_found_by_either_id_and_by_a_part_that_only_it_has() {
        let (store, ids) = store_with(1);
        for given in [&ids[0], &long_id(&store, &ids[0]), &ids[0][2..], &ids[0][3..6], "t-"] {
            assert_eq!(store.find(given).unwrap(), ids[0], "{given}");
        }
        for (given, whose) in [("p-2z25b", "pensum, the store of tasks"), ("f-", "forma, the code search")] {
            assert_eq!(store.find(given).unwrap_err().to_string(), format!("'{given}' is an id of {whose}"));
        }
        for given in ["", "lamp", &long_id(&store, &ids[0])[..20]] {
            assert_eq!(
                store.find(given).unwrap_err().to_string(),
                format!("There is no memory '{given}'. recall finds one by its meaning")
            );
        }
    }

    #[test]
    fn the_id_of_a_memory_that_is_gone_is_not_given_again() {
        let (mut store, ids) = store_with(1);
        store.forget(&ids[0], "why").unwrap();
        // Another memory can't have it, and it still leads to the one that is gone.
        let sql = "INSERT INTO memories (id, long_id, text, created_at, way, embedding)
             SELECT id, '74' || lower(hex(randomblob(15))), 'x', created_at, 0, x'' FROM memories";
        let told = store.db.execute(sql, []).unwrap_err().to_string();
        assert!(told.contains("memories.id"), "{told}");
        assert!(store.read(&ids[0]).unwrap().0.gone_at.is_some());
    }

    #[test]
    fn a_part_that_several_have_names_them() {
        let (store, ids) = store_with(22);
        let named: Vec<String> = ids.iter().take(20).enumerate().map(|(n, id)| format!("{id} (lamp {n})")).collect();
        assert_eq!(store.find("t-").unwrap_err().to_string(), format!("'t-' fits 22 memories: {}, and 2 more", named.join(", ")));
    }
}
