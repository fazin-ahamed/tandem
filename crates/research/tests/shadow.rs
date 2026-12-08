// SPDX-License-Identifier: AGPL-3.0-only

//! Item 5, the shadow half (I30, M47): shadow measurement lives in a schema of its own with no
//! attribution column, and nothing in the API path can reach it.
//!
//! Two independent halves. The first is a source scan: every route the server publishes is read out of
//! `crates/server/src`, the ones whose response carries a time or a credit are identified, and none of
//! them may name the shadow schema. The second runs against a live database: the shape of the two
//! shadow tables, what a role that can read the public tables is still refused, and what the writer
//! will not accept.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tandem_research::MIGRATOR;
use tandem_research::candidate::Config;
use tandem_research::evaluation::{Outcome, corpus, evaluate_pair};
use tandem_research::registry::{NewCandidate, check_digest, insert_candidate};
use tandem_research::shadow::{
    BANNED_KEYS, MAX_CASE_MS, MAX_ORDINAL, MAX_SUMMARY_BYTES, NewShadowRun, ShadowDiff, cancel_run,
    check_person_free, diff_rows, finish_run, open_run, outcome_tally, read_diffs, read_run,
    record_diffs,
};
use uuid::Uuid;

const SHADOW_SCHEMA: &str = "research_shadow";
const SHADOW_WORDS: &[&str] = &["research_shadow", "shadow_runs", "shadow_case_diffs"];
const WINDOW_END: i64 = 1_795_960_000_000;
const WATERMARK: i64 = 1_795_900_000_000;

fn at(ms: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms).expect("a test timestamp inside the epoch")
}

fn digest(seed: &str) -> String {
    use sha2::{Digest as _, Sha256};
    format!("sha256:{:x}", Sha256::digest(seed))
}

/// A route the server publishes, with the text of the handler that answers it.
struct Route {
    file: String,
    method: String,
    path: String,
    handler: String,
}

const VENDORED: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    ".git",
    ".svelte-kit",
    "gen",
];
const SOURCE_EXT: &[&str] = &["rs", "ts", "tsx", "js", "jsx", "sql", "json"];

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", dir.display()))
    {
        let path = entry.expect("a directory entry").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if VENDORED.contains(&name.as_str()) {
                continue;
            }
            out.extend(walk(&path));
        } else if SOURCE_EXT
            .iter()
            .any(|ext| path.extension().and_then(|e| e.to_str()) == Some(ext))
        {
            out.push(path);
        }
    }
    out
}

/// Read every source file under a repository-relative directory. Nothing is skipped silently: a missing
/// directory is a failure, because a scan that read no files proves nothing.
fn read_sources(rel: &str) -> Vec<(PathBuf, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../{rel}"));
    assert!(dir.is_dir(), "the scan expects {rel} to exist");
    let mut out: Vec<(PathBuf, String)> = walk(&dir)
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
            (path, text)
        })
        .collect();
    out.sort();
    out
}

fn server_sources() -> Vec<(String, String)> {
    let out = read_sources("crates/server/src")
        .into_iter()
        .map(|(path, text)| {
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                text,
            )
        })
        .collect::<Vec<_>>();
    assert!(
        out.len() >= 10,
        "the server crate should have at least ten source files, found {}",
        out.len()
    );
    out
}

/// Every `pub struct Name { ... }` in the server crate, so a route's response type can be followed to
/// the fields it actually puts on the wire.
fn struct_definitions() -> BTreeMap<&'static str, String> {
    let mut out: BTreeMap<&'static str, String> = BTreeMap::new();
    for (_, text) in read_sources("crates/server/src") {
        let mut cursor = 0usize;
        while let Some(at) = text[cursor..].find("pub struct ") {
            let at = cursor + at;
            let Some(open) = text[at..].find('{') else {
                break;
            };
            let name = text[at + "pub struct ".len()..at + open].trim().to_owned();
            // A tuple struct's first brace belongs to a later item, so what falls out is not a name.
            let named =
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let name: &'static str = Box::leak(name.into_boxed_str());
            let mut depth = 0usize;
            let mut end = at + open;
            while end < text.len() {
                match text.as_bytes()[end] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                end += 1;
            }
            if named {
                out.entry(name)
                    .or_insert_with(|| text[at..=end.min(text.len() - 1)].to_owned());
            }
            cursor = at + open + 1;
        }
    }
    out
}

/// Whether `name` stands in `text` as a whole identifier rather than as the start of a longer one. A plain
/// substring match reaches `Revisions` and pulls in a struct named `Revision` that no route returns, which
/// then reads as a figure on a route that carries none.
fn contains_name(text: &str, name: &str) -> bool {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    text.match_indices(name).any(|(at, _)| {
        let before = at == 0 || !word(text.as_bytes()[at - 1]);
        let end = at + name.len();
        let after = end >= text.len() || !word(text.as_bytes()[end]);
        before && after
    })
}

/// The text a route's response is built from: its own handler, then the struct definitions of the types
/// it names, followed through their fields. Generous on purpose, so a route cannot hide a number behind
/// one nested DTO.
fn surface_text(route: &Route, structs: &BTreeMap<&'static str, String>) -> String {
    let mut seen: BTreeSet<&'static str> = BTreeSet::new();
    let mut queue: Vec<&'static str> = Vec::new();
    let mut text = route.handler.clone();
    for name in structs.keys() {
        if contains_name(&route.handler, name) {
            queue.push(name);
        }
    }
    while let Some(name) = queue.pop() {
        // The server state every handler extracts is not part of any response. Following it would reach the
        // in-memory caches it holds and make every route look like it returns time.
        if !seen.insert(name) || name == "AppState" {
            continue;
        }
        let Some(block) = structs.get(name) else {
            continue;
        };
        text.push_str(block);
        for other in structs.keys() {
            if contains_name(block, other) {
                queue.push(other);
            }
        }
    }
    text
}

/// Pull every `#[utoipa::path(...)]` attribute, and the handler text that follows it, out of the server
/// crate. The attribute is balanced, so the parens are counted rather than trusting a newline.
fn routes() -> Vec<Route> {
    let mut out = Vec::new();
    for (file, text) in server_sources() {
        let mut cursor = 0usize;
        let mut starts: Vec<usize> = Vec::new();
        while let Some(at) = text[cursor..].find("#[utoipa::path(") {
            let at = cursor + at;
            starts.push(at);
            cursor = at + 1;
        }
        for (index, start) in starts.iter().enumerate() {
            let open = start + "#[utoipa::path(".len();
            let mut depth = 1usize;
            let mut end = open;
            while end < text.len() && depth > 0 {
                match text.as_bytes()[end] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                end += 1;
            }
            let attribute = &text[open..end - 1];
            let path = attribute
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .split("path = \"")
                .nth(1)
                .and_then(|rest| rest.split('"').next().map(str::to_owned))
                .unwrap_or_else(|| {
                    panic!("{file}: a utoipa path with no path = \"...\" in {attribute}")
                });
            let method = attribute
                .split(',')
                .next()
                .map(|head| head.trim().to_owned())
                .unwrap_or_default();
            let next = starts.get(index + 1).copied().unwrap_or(text.len());
            let handler = text[end..next].to_owned();
            assert!(
                handler.contains("fn "),
                "{file} {path}: no handler function after the attribute"
            );
            out.push(Route {
                file: file.clone(),
                method,
                path,
                handler,
            });
        }
    }
    out
}

/// Whether this route's response carries a time or a credit, in one of the shapes the server returns
/// them in.
fn returns_time(route: &Route, structs: &BTreeMap<&'static str, String>) -> bool {
    const MARKERS: &[&str] = &[
        "credit_ms",
        "credit",
        "duration_ms",
        "wall_ms",
        "agent_ms",
        "totals",
        "timeline",
        "days",
        "hours",
        "total_seconds",
        "_at_ms",
        "_ms",
        "seconds",
        "minutes",
    ];
    let text = surface_text(route, structs);
    MARKERS.iter().any(|marker| text.contains(marker))
}

#[test]
fn every_time_returning_route_is_visible_to_the_scan() {
    // A scan that found nothing would prove nothing, so both the route list and the time-returning
    // subset are pinned to the surfaces the addendum names.
    let all = routes();
    let structs = struct_definitions();
    assert!(
        all.len() >= 50,
        "the server publishes utoipa routes; the scan found {}",
        all.len()
    );
    let paths: BTreeSet<&str> = all.iter().map(|route| route.path.as_str()).collect();
    for surface in [
        "/api/v1/time",
        "/api/v1/days",
        "/api/v1/measurements",
        "/api/v1/leaderboard",
        "/api/v1/me/leaderboard",
        "/api/v1/timeline",
        "/api/v1/breakdown",
        "/api/v1/overview",
        "/api/v1/projects/{id}/time",
        "/api/v1/measurements/{id}",
        "/api/v1/stream",
        "/api/v1/export",
    ] {
        assert!(paths.contains(surface), "the scan lost {surface}");
    }
    let timed: BTreeSet<&str> = all
        .iter()
        .filter(|route| returns_time(route, &structs))
        .map(|route| route.path.as_str())
        .collect();
    // The SDK and program paths an app token reads, the leaderboard, the pinned revision of a
    // measurement, and the stream that pushes the same numbers.
    for surface in [
        "/api/v1/time",
        "/api/v1/days",
        "/api/v1/measurements",
        "/api/v1/leaderboard",
        "/api/v1/projects/{id}/time",
        "/api/v1/measurements/{id}",
        "/api/v1/projects/{id}/days",
        "/api/v1/projects/{id}/days",
        "/api/v1/projects/{id}/evidence",
    ] {
        assert!(
            timed.contains(surface),
            "{surface} must count as time-returning, or the test below is vacuous"
        );
    }
    // The stream pushes an empty invalidation frame, so it is not a number on the wire. Reading the
    // payload rather than the path is what keeps this scan from being a name match; the route is still
    // covered by the blanket check below, which sweeps every published route.
    assert!(
        !returns_time(
            &all.iter().find(|r| r.path == "/api/v1/stream").unwrap(),
            &structs
        ),
        "the stream carries no figure"
    );
    assert!(
        timed.len() >= 8,
        "the scan should find more than a handful of time-returning routes, found {}",
        timed.len()
    );
    let methods: BTreeSet<&str> = all.iter().map(|route| route.method.as_str()).collect();
    assert!(
        methods.contains("get") && methods.contains("post"),
        "the scan reads read and write routes alike, found {methods:?}"
    );
    let verbs = ["get", "post", "put", "patch", "delete"];
    assert!(
        methods.iter().all(|m| verbs.contains(m)),
        "every method parsed out is an HTTP verb, found {methods:?}"
    );
}

#[test]
fn no_route_reads_shadow_data() {
    // I30: the schema is not reachable through any published path. Every route that returns a time is
    // checked, and then every route at all, because a route that reads shadow data today would return
    // a time tomorrow.
    let all = routes();
    let structs = struct_definitions();
    let timed: Vec<&Route> = all
        .iter()
        .filter(|route| returns_time(route, &structs))
        .collect();
    assert!(!timed.is_empty());
    for route in &timed {
        for word in SHADOW_WORDS {
            assert!(
                !route.handler.contains(word),
                "{} {} returns time and names {word}",
                route.method,
                route.path
            );
        }
    }
    for route in &all {
        for word in SHADOW_WORDS {
            assert!(
                !route.handler.contains(word),
                "{} {} in {} names {word}",
                route.method,
                route.path,
                route.file
            );
        }
    }
    // The whole server crate, not only the handler bodies: no import, no string, no SQL literal.
    for (file, text) in server_sources() {
        for word in SHADOW_WORDS {
            assert!(
                !text.contains(word),
                "{file} mentions {word}, so the server has a path into shadow data"
            );
        }
        assert!(
            !text.contains("tandem_research::shadow"),
            "{file} imports the shadow module"
        );
    }
}

#[test]
fn the_client_and_recorder_crates_do_not_read_shadow_data_either() {
    // The SDK and the dashboard are the other ways a number leaves the machine, next to the recorder
    // program and the engine it feeds. None of them may name the schema.
    let mut checked = 0usize;
    for surface in [
        "crates/events/src",
        "crates/engine/src",
        "crates/daemon/src",
        "crates/research-jobs/src",
        "crates/server/src",
        "sdk/typescript",
        "apps/dashboard",
        "apps/adapters",
        "apps/browser-extension",
        "apps/vscode-extension",
    ] {
        let sources = read_sources(surface);
        assert!(
            !sources.is_empty(),
            "{surface} yielded no source files for the scan"
        );
        for (path, text) in sources {
            for word in SHADOW_WORDS {
                assert!(!text.contains(word), "{} mentions {word}", path.display());
            }
            assert!(
                !text.contains("tandem_research::shadow"),
                "{} imports the shadow module",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 60,
        "the scan should read a real number of source files, read {checked}"
    );
}

#[test]
fn paired_rows_are_the_shape_the_shadow_tables_accept() {
    // The writer and the CHECK constraints must agree, or a run would be recorded as something else.
    let mut weaker = Config::baseline();
    weaker.rules[0].minimum = 3;
    let run = evaluate_pair(&weaker, &Config::baseline(), 7, 6).expect("the pair runs");
    let rows = diff_rows(&run).expect("every paired case is a shadow row");
    assert_eq!(rows.len(), run.cases.len());
    assert_eq!(
        rows.len(),
        corpus(7, 6).unwrap().len(),
        "one row per case, edge cases included"
    );
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.ordinal, index as u32, "ordinals follow corpus order");
        assert_eq!(row.delta_ms(), row.candidate_ms - row.baseline_ms);
        assert!(
            (0..=MAX_CASE_MS).contains(&row.baseline_ms)
                && (0..=MAX_CASE_MS).contains(&row.candidate_ms),
            "both sides stay inside the column bound"
        );
        assert!(
            row.ordinal <= MAX_ORDINAL,
            "the ordinal bound is the table's"
        );
        check_digest("trace_digest", &row.trace_digest).expect("a trace digest, never a trace");
        assert!(
            [
                "identical",
                "candidate_stricter",
                "candidate_looser",
                "candidate_abstained",
                "baseline_abstained",
                "both_abstained",
                "error"
            ]
            .contains(&row.outcome.as_str()),
            "{} is outside the closed vocabulary",
            row.outcome.as_str()
        );
        assert_eq!(
            Outcome::from_str(row.outcome.as_str()),
            Some(row.outcome),
            "the vocabulary round-trips"
        );
    }
    assert!(
        rows.iter().any(|row| row.outcome != Outcome::Identical),
        "the rows must carry the difference, not only the ties"
    );

    // A row is a measurement, never a person: the writer refuses what the database would refuse, and
    // names the word it refused on.
    for key in BANNED_KEYS {
        let error = check_person_free("summary", &json!({ *key: "anything" }))
            .expect_err(&format!("a {key} key must be refused"));
        assert!(
            error.to_string().contains(key),
            "the refusal must name the word: {error}"
        );
    }
    check_person_free(
        "summary",
        &json!({ "nested": [{ "outcomes": { "identical": 3 } }] }),
    )
    .expect("closed words and bounded numbers are fine");
    assert!(
        check_person_free("summary", &json!({ "device": { "id": "d" } })).is_ok(),
        "the rule is the vocabulary, not the shape"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_shadow_schema_carries_no_attribution(db: PgPool) {
    // The rule is the shape: there is nowhere to put a person, a project or a device. Checked against
    // the live catalog rather than against this module's own structs.
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT table_name, column_name, data_type FROM information_schema.columns
          WHERE table_schema = $1 ORDER BY table_name, ordinal_position",
    )
    .bind(SHADOW_SCHEMA)
    .fetch_all(&db)
    .await
    .expect("the catalog is readable");
    let tables: BTreeSet<&str> = rows.iter().map(|(table, _, _)| table.as_str()).collect();
    assert_eq!(
        tables,
        BTreeSet::from(["shadow_runs", "shadow_case_diffs"]),
        "the shadow schema holds the two paired tables and nothing else"
    );
    assert!(
        rows.len() >= 12,
        "both tables must be described, found {} columns",
        rows.len()
    );
    for (table, column, data_type) in &rows {
        assert!(
            !BANNED_KEYS.contains(&column.as_str()),
            "{table}.{column} is an attribution column in a shadow table"
        );
        for fragment in [
            "user", "member", "device", "project", "handle", "prompt", "email",
        ] {
            assert!(
                !column.contains(fragment),
                "{table}.{column} looks like a person or a place"
            );
        }
        assert!(
            [
                "uuid",
                "bigint",
                "integer",
                "text",
                "timestamp with time zone",
                "jsonb"
            ]
            .contains(&data_type.as_str()),
            "{table}.{column} is a {data_type}, outside the bounded vocabulary"
        );
    }
    // The paired tables are only in the private schema. `shadow_ledger_releases` and `shadow_ledger_current`
    // are a different object: the owner's own weighted estimate lane, keyed by account and read back only
    // through the member routes that are covered by the scan above, so their name is not this guard.
    let leaked: Vec<(String,)> = sqlx::query_as(
        "SELECT table_name FROM information_schema.tables
          WHERE table_schema = 'public' AND table_name IN ('shadow_runs', 'shadow_case_diffs')",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(
        leaked.is_empty(),
        "a shadow table leaked into the public schema: {leaked:?}"
    );
    let schemas: Vec<(String,)> = sqlx::query_as("SELECT schema_name FROM information_schema.schemata WHERE schema_name IN ('research_shadow', 'validator')")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(schemas.len(), 2, "both private schemas exist");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_role_that_reads_the_api_tables_still_cannot_read_shadow(db: PgPool) {
    // M47: the privileges an API pool can actually get do not reach this schema. The probe role is
    // granted the public registry tables, so a refusal here is about the shadow schema rather than
    // about grants nobody ever hands out.
    sqlx::query(
        "DO $$ BEGIN CREATE ROLE tandem_probe NOLOGIN; EXCEPTION WHEN duplicate_object THEN NULL; END $$",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("GRANT USAGE ON SCHEMA public TO tandem_probe")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "GRANT SELECT ON candidate_versions, evaluation_runs, release_history TO tandem_probe",
    )
    .execute(&db)
    .await
    .unwrap();

    let mut conn = db.acquire().await.unwrap();
    sqlx::query("SET ROLE tandem_probe")
        .execute(&mut *conn)
        .await
        .unwrap();
    for table in ["candidate_versions", "evaluation_runs", "release_history"] {
        let count: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&mut *conn)
                .await
                .unwrap_or_else(|error| {
                    panic!("the probe role should be able to read {table}: {error}")
                });
        assert!(count >= 0);
    }
    for table in ["shadow_runs", "shadow_case_diffs"] {
        let denied = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {SHADOW_SCHEMA}.{table}"
        )))
        .fetch_optional(&mut *conn)
        .await
        .expect_err(&format!(
            "the probe role must not read {SHADOW_SCHEMA}.{table}"
        ));
        assert!(
            denied.to_string().contains("permission"),
            "the refusal should say why: {denied}"
        );
    }
    // Not even visible in the catalog, and no creating either.
    let hidden: Vec<(String,)> = sqlx::query_as(
        "SELECT table_name FROM information_schema.tables WHERE table_schema = 'research_shadow'",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    assert!(
        hidden.is_empty(),
        "the shadow tables should not be listed for the probe role: {hidden:?}"
    );
    let created = sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TABLE {SHADOW_SCHEMA}.probe_attempt (id int)"
    )))
    .execute(&mut *conn)
    .await
    .expect_err("a probe role must not create anything in the shadow schema");
    assert!(!created.to_string().is_empty());
    sqlx::query("RESET ROLE").execute(&mut *conn).await.unwrap();
    // And as its owner the schema is plainly there: the refusals above were about privileges, not about
    // the tables being missing.
    let visible: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM {SHADOW_SCHEMA}.shadow_runs"
    )))
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(visible, 0, "the schema is empty before the writer runs");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_shadow_run_needs_both_thresholds_before_it_is_complete(db: PgPool) {
    // I26: the sample floor and the exposure window are separate, and neither stands in for the other.
    // A long window with few cases is not evidence, and neither are many cases before the window ends.
    let policy = digest("strict");
    let run = NewShadowRun {
        candidate_id: new_candidate(&db, "shadow-thresholds").await,
        evaluation_run_id: None,
        watermark_ms: WATERMARK,
        policy_digest: policy.clone(),
        min_cases: 4,
        window_end_ms: WINDOW_END,
    };
    let (opened, created) = open_run(&db, &run).await.expect("the run opens");
    assert!(created);
    assert_eq!(opened.state, "running");
    assert_eq!(opened.case_count, 0);
    assert_eq!(opened.min_cases, 4);
    assert_eq!(opened.policy_digest, policy);
    assert!(opened.summary.is_none());
    assert!(opened.finished_at.is_none());

    // Reopening the same question returns the same measurement, so a retried worker is not a second one.
    let (again, created) = open_run(&db, &run)
        .await
        .expect("reopening is not an error");
    assert!(!created, "one candidate, watermark and policy is one run");
    assert_eq!(again.id, opened.id);

    let rows = paired_rows(6);
    assert_eq!(
        record_diffs(&db, opened.id, &rows)
            .await
            .expect("the rows are recorded"),
        6
    );
    assert_eq!(
        read_diffs(&db, opened.id)
            .await
            .expect("the rows read back"),
        rows,
        "what was written is what is stored"
    );
    let stored = read_run(&db, opened.id).await.unwrap().unwrap();
    assert_eq!(
        stored.case_count, 6,
        "the count moves with the rows it holds"
    );

    // Enough cases, window still open: refused.
    assert!(
        finish_run(&db, opened.id, at(WINDOW_END - 1), &summary())
            .await
            .is_err(),
        "the window is not closed yet"
    );

    // Window closed, sample too small: also refused, on its own run.
    let thin = NewShadowRun {
        candidate_id: new_candidate(&db, "shadow-thin").await,
        evaluation_run_id: None,
        watermark_ms: WATERMARK,
        policy_digest: policy.clone(),
        min_cases: 100,
        window_end_ms: WINDOW_END,
    };
    let (thin, _) = open_run(&db, &thin).await.unwrap();
    record_diffs(&db, thin.id, &paired_rows(3)).await.unwrap();
    let late = finish_run(&db, thin.id, at(WINDOW_END + 1), &summary()).await;
    assert!(
        late.is_err(),
        "one hundred cases were required and three arrived"
    );
    assert_eq!(
        read_run(&db, thin.id).await.unwrap().unwrap().state,
        "running",
        "a refusal writes nothing"
    );

    // Both thresholds met: complete, once, with the summary it was given.
    let done = finish_run(&db, opened.id, at(WINDOW_END), &outcome_tally(&rows))
        .await
        .expect("the run may close")
        .expect("the row was running");
    assert_eq!(done.state, "complete");
    assert!(done.finished_at.is_some());
    let stored = done
        .summary
        .clone()
        .expect("the summary is stored with the closure");
    assert_eq!(stored["rows"], json!(6));
    assert!(check_person_free("summary", &stored).is_ok());
    assert!(
        finish_run(&db, opened.id, at(WINDOW_END + 10), &summary())
            .await
            .unwrap()
            .is_none(),
        "a completed run cannot be closed twice"
    );

    // A cancelled run closes without a claim, and cancelling it again says nothing.
    let stopped = NewShadowRun {
        candidate_id: new_candidate(&db, "shadow-cancel").await,
        ..run.clone()
    };
    let (stopped, _) = open_run(&db, &stopped).await.unwrap();
    let cancelled = cancel_run(&db, stopped.id, at(WINDOW_END))
        .await
        .unwrap()
        .expect("it was running");
    assert_eq!(cancelled.state, "cancelled");
    assert!(
        cancelled.summary.is_none(),
        "a cancelled run claims nothing"
    );
    assert!(
        cancel_run(&db, stopped.id, at(WINDOW_END))
            .await
            .unwrap()
            .is_none(),
        "cancelling twice is one cancellation"
    );
    assert!(
        finish_run(&db, stopped.id, at(WINDOW_END + 1), &summary())
            .await
            .is_err(),
        "a cancelled run cannot be completed"
    );

    // The policy is part of the identity of a measurement, so a different policy is a different run
    // rather than a mutation of this one.
    let other = NewShadowRun {
        candidate_id: stopped.candidate_id,
        policy_digest: digest("permissive"),
        ..run.clone()
    };
    let (other, created) = open_run(&db, &other).await.unwrap();
    assert!(created);
    assert_ne!(other.id, opened.id);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn shadow_rows_refuse_attribution_and_excess(db: PgPool) {
    let policy = digest("strict");
    let run = NewShadowRun {
        candidate_id: new_candidate(&db, "shadow-refusals").await,
        evaluation_run_id: None,
        watermark_ms: WATERMARK,
        policy_digest: policy.clone(),
        min_cases: 1,
        window_end_ms: WINDOW_END,
    };
    let (run, _) = open_run(&db, &run).await.unwrap();

    for key in BANNED_KEYS {
        let summary = json!({ "rows": 1, *key: "anything" });
        let error = finish_run(&db, run.id, at(WINDOW_END), &summary)
            .await
            .expect_err(&format!("a summary carrying {key} must be refused"));
        assert!(
            error.to_string().contains(key),
            "the refusal must name the word: {error}"
        );
        assert_eq!(
            read_run(&db, run.id).await.unwrap().unwrap().state,
            "running",
            "a refusal is not a partial write"
        );
    }
    let big = format!("sha256:{}", "f".repeat(MAX_SUMMARY_BYTES));
    assert!(
        finish_run(&db, run.id, at(WINDOW_END), &json!({ "summary": big }))
            .await
            .is_err(),
        "a summary larger than the bound is refused"
    );
    assert!(
        finish_run(&db, run.id, at(WINDOW_END), &json!([1, 2, 3]))
            .await
            .is_err(),
        "a summary is an object of bounded numbers"
    );
    assert!(
        finish_run(&db, run.id, at(WINDOW_END), &json!(42))
            .await
            .is_err(),
        "and not a bare number"
    );
    assert!(
        finish_run(
            &db,
            run.id,
            at(WINDOW_END),
            &json!({ "outcomes": { "device_id": "d" } })
        )
        .await
        .is_err(),
        "nesting is no shelter"
    );

    // A row outside the bounds never reaches the database, whatever the column would have said.
    assert!(
        record_diffs(&db, run.id, &[row(0, "a", -1, 0)])
            .await
            .is_err(),
        "a negative time is not a measurement"
    );
    assert!(
        record_diffs(&db, run.id, &[row(0, "b", 0, MAX_CASE_MS + 1)])
            .await
            .is_err(),
        "a day of credit is the ceiling"
    );
    assert!(
        record_diffs(&db, run.id, &[row(MAX_ORDINAL + 1, "c", 0, 1)])
            .await
            .is_err(),
        "the ordinal bound is the table's"
    );
    assert!(
        record_diffs(
            &db,
            run.id,
            &[ShadowDiff {
                trace_digest: "device:abcd".into(),
                ..row(0, "d", 0, 1)
            }]
        )
        .await
        .is_err(),
        "a trace must be a digest"
    );
    assert_eq!(
        read_run(&db, run.id).await.unwrap().unwrap().case_count,
        0,
        "none of that was written"
    );

    // Ordinals belong to one run: the same position twice is a duplicate, not a second case.
    record_diffs(&db, run.id, &[row(0, "e", 0, 1)])
        .await
        .unwrap();
    assert_eq!(
        read_run(&db, run.id).await.unwrap().unwrap().case_count,
        1,
        "the count is the rows stored"
    );
    assert!(
        record_diffs(&db, run.id, &[row(0, "f", 0, 1)])
            .await
            .is_err(),
        "ordinal 0 is taken"
    );
    assert_eq!(
        read_run(&db, run.id).await.unwrap().unwrap().case_count,
        1,
        "and the failed write moved nothing"
    );

    // The tally is closed words and bounded numbers, which is all a shadow summary may hold.
    let tally = outcome_tally(&paired_rows(5));
    assert_eq!(tally["rows"], json!(5));
    check_person_free("summary", &tally).expect("the tally is person-free");
    let outcomes = tally["outcomes"].as_object().expect("a map of counts");
    assert!(
        outcomes
            .values()
            .all(|count| count.as_i64().unwrap_or(-1) >= 0),
        "counts only"
    );
    assert_eq!(
        outcomes
            .values()
            .map(|count| count.as_i64().unwrap())
            .sum::<i64>(),
        5
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_finished_run_is_closed_to_further_measurement(db: PgPool) {
    // Recording is for a running row. After the closure the numbers are history, and a late worker
    // cannot extend a measurement it did not take part in.
    let run = NewShadowRun {
        candidate_id: new_candidate(&db, "shadow-closed").await,
        evaluation_run_id: None,
        watermark_ms: WATERMARK,
        policy_digest: digest("strict"),
        min_cases: 1,
        window_end_ms: WINDOW_END,
    };
    let (run, _) = open_run(&db, &run).await.unwrap();
    let rows = paired_rows(2);
    record_diffs(&db, run.id, &rows).await.unwrap();
    finish_run(&db, run.id, at(WINDOW_END), &outcome_tally(&rows))
        .await
        .unwrap()
        .expect("complete");
    assert!(
        record_diffs(&db, run.id, &[row(9, "late", 0, 1)])
            .await
            .is_err(),
        "a complete run takes no more cases"
    );
    assert_eq!(
        read_diffs(&db, run.id).await.unwrap(),
        rows,
        "and the rows it had are unchanged"
    );
    assert!(
        cancel_run(&db, run.id, at(WINDOW_END))
            .await
            .unwrap()
            .is_none(),
        "a complete run is not cancelled by a late worker"
    );
    assert!(
        read_run(&db, Uuid::new_v4()).await.unwrap().is_none(),
        "an unknown id is nothing, not an error"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_shadow_run_needs_a_real_candidate_and_a_declared_question(db: PgPool) {
    // The request is validated before it is written: a run cannot open against a candidate that does not
    // exist, with a threshold nobody declared, or under a policy that is not a digest.
    let error = open_run(
        &db,
        &NewShadowRun {
            candidate_id: Uuid::new_v4(),
            evaluation_run_id: None,
            watermark_ms: 1,
            policy_digest: digest("strict"),
            min_cases: 1,
            window_end_ms: 10,
        },
    )
    .await
    .expect_err("a shadow row must hang off a registered candidate");
    assert!(
        !error.to_string().is_empty(),
        "the database should say what it refused: {error}"
    );

    let candidate = new_candidate(&db, "shadow-invalid-request").await;
    let bad = [
        NewShadowRun {
            candidate_id: candidate,
            watermark_ms: -1,
            ..request(candidate)
        },
        NewShadowRun {
            min_cases: 0,
            ..request(candidate)
        },
        NewShadowRun {
            policy_digest: "policy-1".into(),
            ..request(candidate)
        },
        NewShadowRun {
            window_end_ms: 0,
            ..request(candidate)
        },
    ];
    for run in bad {
        let error = open_run(&db, &run)
            .await
            .expect_err("an undeclared or impossible question must be refused");
        assert!(!error.to_string().is_empty());
    }
    assert_eq!(
        read_run(&db, Uuid::new_v4()).await.unwrap(),
        None,
        "and nothing was written by any of them"
    );

    // The window is read from the stored row, not from a clock the writer consults: a window that had
    // not closed at the moment of the attempt is refused, and the same attempt after it is accepted.
    let run = NewShadowRun {
        watermark_ms: WATERMARK,
        min_cases: 1,
        window_end_ms: 1,
        ..request(candidate)
    };
    let (run, _) = open_run(&db, &run).await.unwrap();
    record_diffs(&db, run.id, &paired_rows(1)).await.unwrap();
    assert!(
        finish_run(&db, run.id, at(0), &summary()).await.is_err(),
        "the window had not closed at time 0"
    );
    assert!(
        finish_run(&db, run.id, at(1), &summary())
            .await
            .unwrap()
            .is_some(),
        "and it has at time 1"
    );
}

fn request(candidate_id: Uuid) -> NewShadowRun {
    NewShadowRun {
        candidate_id,
        evaluation_run_id: None,
        watermark_ms: WATERMARK,
        policy_digest: digest("strict"),
        min_cases: 1,
        window_end_ms: WINDOW_END,
    }
}

fn summary() -> Value {
    json!({ "rows": 6, "outcomes": { "identical": 4, "candidate_looser": 2 } })
}

fn row(ordinal: u32, seed: &str, baseline_ms: i64, candidate_ms: i64) -> ShadowDiff {
    ShadowDiff {
        ordinal,
        trace_digest: digest(seed),
        baseline_ms,
        candidate_ms,
        outcome: Outcome::Identical,
    }
}

fn paired_rows(count: usize) -> Vec<ShadowDiff> {
    (0..count as u32)
        .map(|ordinal| {
            let baseline_ms = 1_000 + i64::from(ordinal) * 10;
            ShadowDiff {
                ordinal,
                trace_digest: digest(&format!("trace-{ordinal}")),
                candidate_ms: baseline_ms + i64::from(ordinal % 2) * -5,
                baseline_ms,
                outcome: if ordinal % 2 == 0 {
                    Outcome::Identical
                } else {
                    Outcome::CandidateLooser
                },
            }
        })
        .collect()
}

async fn new_candidate(db: &PgPool, seed: &str) -> Uuid {
    let mut config = Config::baseline();
    config.rules[0].minimum = 3;
    // The registry keys candidates by config digest, so a test that wants two candidates needs two
    // configs. The runtime budget is the knob that does not change what the rule matches.
    let spread = u32::from_str_radix(&digest(seed)[7..11], 16).unwrap() % 4_000;
    config.cost.max_runtime_ms = 1_000 + spread;
    let new = NewCandidate::from_rules(&config, &digest(seed), "parameter_sweep", "strict")
        .expect("the candidate is valid");
    insert_candidate(db, &new)
        .await
        .expect("the candidate registers")
        .0
        .id
}
