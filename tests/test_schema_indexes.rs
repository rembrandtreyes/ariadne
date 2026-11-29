//! Every foreign-key column is the leading column of an index.
//!
//! SQLite checks child tables whenever a parent row is deleted. Without an
//! index on the child column that check scans the whole child table, once
//! per deleted row: re-indexing a single file took minutes on a large
//! repository because of it.

use ariadne::db::Database;

#[test]
fn every_foreign_key_column_is_indexed() {
    let db = Database::open_in_memory().expect("in-memory db");
    let conn = db.conn();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();

    let mut unindexed = Vec::new();
    for table in &tables {
        // (referenced table, child column)
        let foreign_keys: Vec<(String, String)> = conn
            .prepare(&format!("PRAGMA foreign_key_list({table})"))
            .unwrap()
            .query_map([], |row| Ok((row.get(2)?, row.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        if foreign_keys.is_empty() {
            continue;
        }
        // Leading column of every index on the table, the primary key's
        // included.
        let mut leading: Vec<String> = Vec::new();
        let indexes: Vec<String> = conn
            .prepare(&format!("PRAGMA index_list({table})"))
            .unwrap()
            .query_map([], |row| row.get(1))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for index in indexes {
            let first: Option<String> = conn
                .query_row(
                    &format!("SELECT name FROM pragma_index_info('{index}') WHERE seqno = 0"),
                    [],
                    |row| row.get(0),
                )
                .ok();
            leading.extend(first);
        }
        let integer_primary_key: Option<String> = conn
            .query_row(
                &format!(
                    "SELECT name FROM pragma_table_info('{table}')
                     WHERE pk = 1 AND upper(type) = 'INTEGER'"
                ),
                [],
                |row| row.get(0),
            )
            .ok();
        leading.extend(integer_primary_key);

        for (parent, column) in foreign_keys {
            if !leading.contains(&column) {
                unindexed.push(format!("{table}.{column} -> {parent}"));
            }
        }
    }
    assert!(
        unindexed.is_empty(),
        "foreign-key columns without an index: {unindexed:#?}"
    );
}
