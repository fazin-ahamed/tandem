// SPDX-License-Identifier: AGPL-3.0-only
//! Token counts of one agent run, summed from the part of the harness's transcript written during it. Only the two
//! sums are kept: no message, reply or path.

use crate::store::Store;
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// A hook must stay fast, so a run that wrote more than this reports no tokens rather than a partial figure.
const MOST_BYTES: u64 = 16 * 1024 * 1024;

/// Remembers how long the transcript was when the run began. A transcript that isn't there yet starts at zero.
pub fn mark(store: &Store, task: &str, transcript: Option<&str>) -> rusqlite::Result<()> {
    let Some(path) = transcript else {
        return Ok(());
    };
    let from = std::fs::metadata(path).map_or(0, |m| m.len());
    store.db.execute(
        "INSERT OR REPLACE INTO run_usage (task, from_byte, input_tokens, output_tokens) VALUES (?1, ?2, NULL, NULL)",
        params![task, i64::try_from(from).unwrap_or(i64::MAX)],
    )?;
    Ok(())
}

/// Sums the run's tokens as it ends. Anything unreadable leaves them unreported.
pub fn finish(store: &Store, task: &str, transcript: Option<&str>) -> rusqlite::Result<()> {
    let from: Option<i64> = store
        .db
        .query_row(
            "SELECT from_byte FROM run_usage WHERE task = ?1",
            [task],
            |r| r.get(0),
        )
        .optional()?;
    let (Some(from), Some(path)) = (from, transcript) else {
        return Ok(());
    };
    if let Some((input, output)) = sum(Path::new(path), u64::try_from(from).unwrap_or(0)) {
        store.db.execute(
            "UPDATE run_usage SET input_tokens = ?2, output_tokens = ?3 WHERE task = ?1",
            params![task, input, output],
        )?;
    }
    Ok(())
}

/// The run's sums, once. A run that ended without a transcript reading has none.
pub fn take(store: &Store, task: &str) -> rusqlite::Result<Option<(i64, i64)>> {
    let found: Option<(Option<i64>, Option<i64>)> = store
        .db
        .query_row(
            "DELETE FROM run_usage WHERE task = ?1 RETURNING input_tokens, output_tokens",
            [task],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(found.and_then(|(input, output)| input.zip(output)))
}

fn sum(path: &Path, from: u64) -> Option<(i64, i64)> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if length < from || length - from > MOST_BYTES {
        return None;
    }
    file.seek(SeekFrom::Start(from)).ok()?;
    // A message is written once per content block with the same ID, so the last line for each ID is the one to count.
    let mut messages: HashMap<String, (i64, i64)> = HashMap::new();
    for line in BufReader::new(file.take(MOST_BYTES)).lines() {
        let Ok(entry) = serde_json::from_str::<Value>(&line.ok()?) else {
            continue;
        };
        let Some(message) = entry.get("message") else {
            continue;
        };
        let (Some(id), Some(usage)) = (
            message.get("id").and_then(Value::as_str),
            message.get("usage"),
        ) else {
            continue;
        };
        let count = |name| {
            usage
                .get(name)
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .clamp(0, 1_000_000_000)
        };
        let input = count("input_tokens") + count("cache_creation_input_tokens");
        messages.insert(id.to_owned(), (input, count("output_tokens")));
    }
    (!messages.is_empty()).then(|| {
        messages
            .values()
            .fold((0, 0), |(i, o), (a, b)| (i + a, o + b))
    })
}

#[cfg(test)]
mod tests {
    use super::sum;
    use std::io::Write;

    #[test]
    fn counts_each_message_once_and_only_after_the_mark() {
        let path = std::env::temp_dir().join(format!("tandem-usage-{}", uuid::Uuid::new_v4()));
        let line = |id: &str, out: u32| {
            format!(
                "{{\"message\":{{\"id\":\"{id}\",\"usage\":{{\"input_tokens\":2,\"cache_creation_input_tokens\":3,\"cache_read_input_tokens\":900,\"output_tokens\":{out}}}}}}}\n"
            )
        };
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(line("before", 100).as_bytes()).unwrap();
        let mark = file.metadata().unwrap().len();
        for text in [
            line("a", 1),
            line("a", 7),
            "not json\n".into(),
            line("b", 4),
        ] {
            file.write_all(text.as_bytes()).unwrap();
        }
        assert_eq!(sum(&path, mark), Some((10, 11)));
        assert_eq!(sum(&path, file.metadata().unwrap().len()), None);
        std::fs::remove_file(path).unwrap();
    }
}
