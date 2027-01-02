// SPDX-License-Identifier: AGPL-3.0-only
//! Recognises test, build and lint commands, and whether their exit status shows that the check passed or failed.
//! A port of the Python recorder's `checks.py`. See `tests/checks-parity.json` for the legacy cases.
//!
//! The command text stays with the caller. What comes out is a tool name from a fixed list, a hash that tells one
//! target from another, and pass, fail or ran.

use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Test,
    Build,
    Lint,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    Ran,
}

#[derive(Debug)]
pub struct Check {
    pub tool: String,
    pub category: Category,
    /// Tells one target from another. Hash it with a device key before it leaves the machine.
    pub id: String,
    /// It ran the whole suite.
    pub broad: bool,
    pub outcome: Outcome,
    /// Where the command line went with `cd` before the check ran, one step at a time.
    pub into: Vec<String>,
}

/// The package this check covers, when that isn't the whole project: the folder it ran in, or the nearest one above
/// with a manifest. One package passing says nothing about another, so each is a target of its own.
pub fn package(check: &Check, folder: &Path, root: &Path) -> Option<String> {
    const MANIFESTS: [&str; 7] = [
        "package.json",
        "Cargo.toml",
        "pyproject.toml",
        "go.mod",
        "deno.json",
        "pom.xml",
        "pubspec.yaml",
    ];
    // These look only below the folder they are started in, whatever package it belongs to.
    let here = ["go ", "pytest", "unittest"]
        .iter()
        .any(|t| check.tool.starts_with(t));
    let at = check
        .into
        .iter()
        .fold(folder.to_owned(), |at, step| at.join(step));
    let at = crate::projects::resolve(at.to_str()?)?;
    let inside = at
        .ancestors()
        .take_while(|f| f.starts_with(root) && *f != root);
    let nearest = |f: &&Path| here || MANIFESTS.iter().any(|m| f.join(m).is_file());
    let found = inside.into_iter().find(nearest)?;
    Some(
        found
            .strip_prefix(root)
            .ok()?
            .to_string_lossy()
            .into_owned(),
    )
}

use Category::{Build, Lint, Test};

/// Programs that are a check on their own.
fn program_check(program: &str) -> Option<Category> {
    Some(match program {
        "pytest" | "jest" | "vitest" | "mocha" | "rspec" | "phpunit" | "ctest" | "tox" | "nox" => {
            Test
        }
        "tsc" => Build,
        "eslint" | "ruff" | "flake8" | "pylint" | "mypy" | "pyright" | "rubocop"
        | "golangci-lint" => Lint,
        _ => return None,
    })
}

/// Programs where the next word decides.
fn subcommands(program: &str) -> Option<&'static [(&'static str, Category)]> {
    Some(match program {
        "go" => &[("test", Test), ("build", Build), ("vet", Lint)],
        "cargo" => &[
            ("test", Test),
            ("nextest", Test),
            ("build", Build),
            ("check", Build),
            ("clippy", Lint),
        ],
        "deno" => &[("test", Test), ("check", Build), ("lint", Lint)],
        "dotnet" | "swift" | "zig" => &[("test", Test), ("build", Build)],
        "mix" => &[("test", Test), ("compile", Build)],
        "mvn" => &[
            ("test", Test),
            ("verify", Test),
            ("compile", Build),
            ("package", Build),
        ],
        "gradle" => &[("test", Test), ("check", Test), ("build", Build)],
        "flutter" => &[("test", Test), ("build", Build), ("analyze", Lint)],
        "make" | "just" => &[
            ("test", Test),
            ("check", Test),
            ("build", Build),
            ("lint", Lint),
        ],
        "rake" | "playwright" => &[("test", Test)],
        "cypress" => &[("run", Test)],
        "next" => &[("build", Build), ("lint", Lint)],
        "vite" => &[("build", Build)],
        _ => return None,
    })
}

const PACKAGE_MANAGERS: [&str; 4] = ["npm", "pnpm", "yarn", "bun"];

fn script(name: &str) -> Option<Category> {
    Some(match name {
        "test" => Test,
        "build" => Build,
        "lint" | "typecheck" | "type-check" => Lint,
        _ => return None,
    })
}

const PYTHON_MODULES: [&str; 6] = ["pytest", "unittest", "mypy", "ruff", "flake8", "pylint"];
/// Words that run another command.
const WRAPPERS: [&[&str]; 13] = [
    &["npx"],
    &["bunx"],
    &["pnpm", "exec"],
    &["npm", "exec"],
    &["yarn", "exec"],
    &["poetry", "run"],
    &["uv", "run"],
    &["pipenv", "run"],
    &["bundle", "exec"],
    &["time"],
    &["nice"],
    &["env"],
    &["sudo"],
];
/// Commands whose failure would not be mistaken for the check failing.
const QUIET: [&str; 8] = ["cd", "export", "set", "echo", "source", ".", "pwd", "true"];
/// A timeout, shell error or signal does not describe a check result.
/// pytest reserves 2–6 for interruption, tool errors, empty runs and warning limits.
fn inconclusive(tool: &str, code: i64) -> bool {
    !(0..124).contains(&code) || (tool == "pytest" && code > 1)
}

struct Found {
    tool: String,
    category: Category,
    targets: Vec<String>,
}

fn found(tool: impl Into<String>, category: Category, targets: &[String]) -> Option<Found> {
    Some(Found {
        tool: tool.into(),
        category,
        targets: targets.to_vec(),
    })
}

fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn assignments(mut words: &[String]) -> &[String] {
    while words.first().is_some_and(|w| is_assignment(w)) {
        words = &words[1..];
    }
    words
}

/// One simple command.
fn recognise(words: &[String]) -> Option<Found> {
    let mut words = assignments(words);
    let mut unwrapped = true;
    while !words.is_empty() && unwrapped {
        unwrapped = false;
        if words[0] == "timeout" && words.len() > 2 {
            words = &words[2..];
            unwrapped = true;
        }
        for wrapper in WRAPPERS {
            if words.len() >= wrapper.len() && wrapper.iter().zip(words).all(|(a, b)| a == b) {
                words = &words[wrapper.len()..];
                unwrapped = true;
            }
        }
        words = assignments(words);
    }
    let first = words.first()?;
    let mut rest = &words[1..];
    let mut program = first.rsplit('/').next().unwrap_or(first);
    program = match program {
        "gradlew" => "gradle",
        "mvnw" => "mvn",
        "py.test" => "pytest",
        other => other,
    };
    let word = |at: usize| rest.get(at).map(String::as_str);
    if program
        .strip_prefix("python")
        .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
    {
        return match (word(0), word(1)) {
            (Some("-m"), Some(module)) if PYTHON_MODULES.contains(&module) => {
                let after = &rest[2..];
                if module == "unittest" {
                    let skip = usize::from(after.first().is_some_and(|w| w == "discover"));
                    found("unittest", Test, &after[skip..])
                } else {
                    let mut command = vec![module.to_owned()];
                    command.extend_from_slice(after);
                    program_command(&command)
                }
            }
            (Some(file), Some("test")) if file.ends_with("manage.py") => {
                found("django test", Test, &rest[2..])
            }
            _ => None,
        };
    }
    if program == "node" {
        if !rest.iter().any(|w| w == "--test") {
            return None;
        }
        let targets: Vec<String> = rest.iter().filter(|w| *w != "--test").cloned().collect();
        return found("node test", Test, &targets);
    }
    if PACKAGE_MANAGERS.contains(&program) {
        if rest.first().is_some_and(|w| w == "run") {
            rest = &rest[1..];
        }
        let name = rest.first()?;
        let (base, variant) = name.split_once(':').unwrap_or((name, ""));
        if let Some(category) = script(base) {
            let mut targets: Vec<String> = Vec::new();
            if !variant.is_empty() {
                targets.push(variant.to_owned());
            }
            targets.extend_from_slice(&rest[1..]);
            return found(format!("{program} {base}"), category, &targets);
        }
        return (program_check(name).is_some() || subcommands(name).is_some())
            .then(|| recognise(rest))
            .flatten();
    }
    let mut command = vec![program.to_owned()];
    command.extend_from_slice(rest);
    program_command(&command)
}

/// A command whose first word is the bare program name.
fn program_command(command: &[String]) -> Option<Found> {
    let program = command.first()?.as_str();
    let rest = &command[1..];
    let first = rest.first().map(String::as_str);
    if program == "ruff" && matches!(first, Some("check" | "format")) {
        return (first == Some("check"))
            .then(|| found("ruff", Lint, &rest[1..]))
            .flatten();
    }
    if let Some(category) = program_check(program) {
        let skip = usize::from(program == "vitest" && first == Some("run"));
        return found(program, category, &rest[skip..]);
    }
    let words = subcommands(program)?;
    for (index, word) in rest.iter().enumerate() {
        if let Some((name, category)) = words.iter().find(|(name, _)| name == word) {
            return found(format!("{program} {name}"), *category, &rest[index + 1..]);
        }
        if !word.starts_with(['-', '+']) {
            return None;
        }
    }
    (program == "make")
        .then(|| found("make", Build, &[]))
        .flatten()
}

const PUNCTUATION: &str = "();<>&|";

/// Splits like Python's `shlex(posix=True, punctuation_chars=True)` with `whitespace_split`.
fn tokens(text: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    let mut word: Option<String> = None;
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' | '\n' => out.extend(word.take()),
            '#' => {
                out.extend(word.take());
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        break;
                    }
                }
            }
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => {
                            let next = chars.next()?;
                            if next != '"' && next != '\\' {
                                word.push('\\');
                            }
                            word.push(next);
                        }
                        c => word.push(c),
                    }
                }
            }
            '\\' => word.get_or_insert_default().push(chars.next()?),
            c if PUNCTUATION.contains(c) => {
                out.extend(word.take());
                let mut run = c.to_string();
                while let Some(next) = chars.next_if(|n| PUNCTUATION.contains(*n)) {
                    run.push(next);
                }
                out.push(run);
            }
            c => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word);
    Some(out)
}

/// `(words, operator after them)` for a command line, or `None` when it is too complex to read.
fn segments(command: &str) -> Option<Vec<(Vec<String>, String)>> {
    if command.chars().count() > 8192
        || command.contains("<<")
        || command.contains('`')
        || command.contains("$(")
    {
        return None;
    }
    let flat = command.replace("\\\n", " ").replace('\n', " ; ");
    let mut segments = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut skip = false;
    for token in tokens(&flat)? {
        let only = |set: &str| token.chars().all(|c| set.contains(c));
        if skip {
            skip = false;
        } else if token.contains(['<', '>']) && only("<>&|") {
            // A redirection: drop it, the file it names and the stream number before it.
            if words
                .last()
                .is_some_and(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit()))
            {
                words.pop();
            }
            skip = true;
        } else if only("();&|") {
            let operator = token.trim_matches(['(', ')']);
            if !operator.is_empty() && !words.is_empty() {
                segments.push((std::mem::take(&mut words), operator.to_owned()));
            }
        } else {
            words.push(token);
        }
    }
    if !words.is_empty() {
        segments.push((words, String::new()));
    }
    Some(segments)
}

/// The only record of a command that Tandem keeps, or `None` when it isn't a check.
pub fn observed(command: &str, exit_code: Option<i64>) -> Option<Check> {
    let segments = segments(command)?;
    let (index, check) = segments
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, (words, _))| recognise(words).map(|check| (index, check)))?;
    let mut targets: Vec<String> = check
        .targets
        .into_iter()
        .filter(|w| {
            !w.starts_with('-')
                && !matches!(w.as_str(), "." | "./..." | "...")
                && !(!w.is_empty() && w.chars().all(|c| c.is_ascii_digit()))
        })
        .collect();
    targets.sort();

    let pipefail = segments.iter().any(|(words, _)| {
        words.first().is_some_and(|w| w == "set") && words.iter().any(|w| w == "pipefail")
    });
    let mut operators: Vec<&str> = segments.iter().map(|(_, o)| o.as_str()).collect();
    // With pipefail, "check | tail" exits with the check's status, so the rest of that pipe changes nothing.
    let mut end = index;
    if pipefail {
        while end < segments.len() - 1 && operators[end] == "|" {
            end += 1;
        }
        operators[index] = operators[end];
    }
    let tail = |position: usize| position > index && position <= end;
    let pass_shows = !operators.iter().any(|o| matches!(*o, "||" | "&" | "|&"))
        && operators
            .iter()
            .enumerate()
            .all(|(position, o)| position < index || tail(position) || matches!(*o, "&&" | ""));
    let fail_shows = pass_shows
        && segments.iter().enumerate().all(|(position, (words, _))| {
            position == index || tail(position) || QUIET.contains(&words[0].as_str())
        });

    let outcome = match exit_code {
        Some(0) if pass_shows => Outcome::Pass,
        Some(code) if code != 0 && fail_shows && !inconclusive(&check.tool, code) => Outcome::Fail,
        _ => Outcome::Ran,
    };
    let broad = targets.is_empty();
    let mut identity = check.tool.clone();
    for target in &targets {
        identity.push('\0');
        identity.push_str(target);
    }
    let id = Sha256::digest(identity.as_bytes())[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Some(Check {
        tool: check.tool,
        category: check.category,
        id,
        broad,
        outcome,
        into: segments[..index]
            .iter()
            .filter(|(words, _)| words.len() == 2 && words[0] == "cd")
            .map(|(words, _)| words[1].clone())
            .collect(),
    })
}

/// A pipeline like "vitest run | tail" reports tail's exit code. Only use
/// a runner's own aggregate when there is one possible producer. Never
/// interpret generic success text, per-test lines or partial Rust passes.
pub fn report(check: &mut Check, command: &str, output: &str, code: Option<i64>) {
    if check.outcome != Outcome::Ran
        || check.category != Test
        || output.len() > 1 << 20
        || code.is_some_and(|n| inconclusive(&check.tool, n))
        || output.contains("output truncated")
        || output.contains("truncated output")
    {
        return;
    }
    let Some(parts) = segments(command) else {
        return;
    };
    let Some(i) = parts
        .iter()
        .position(|(words, _)| recognise(words).is_some())
    else {
        return;
    };
    if !parts[..i].iter().all(|(w, op)| {
        matches!(w[0].as_str(), "cd" | "export" | "set") && matches!(op.as_str(), ";" | "&&")
    }) {
        return;
    }
    match &parts[i..] {
        [(_, op)] if op.is_empty() => {}
        [(_, pipe), (tail, end)]
            if pipe == "|"
                && end.is_empty()
                && tail[0] == "tail"
                && tail[1..].iter().all(|arg| {
                    arg == "-n" || arg.trim_start_matches('-').parse::<u32>().is_ok()
                }) => {}
        _ => return,
    }
    let mut verdict = None;
    let mut ran = false;
    let mut bun_pass = false;
    let mut playwright = Playwright::default();
    for raw in output.lines() {
        // Strip only ANSI colour codes. Ignore other terminal control sequences.
        let line;
        let raw = if raw.contains('\x1b') {
            let mut chars = raw.chars().peekable();
            let mut plain = String::new();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    if chars.next() != Some('[') {
                        return;
                    }
                    while chars.next_if(|c| c.is_ascii_digit() || *c == ';').is_some() {}
                    if chars.next() != Some('m') {
                        return;
                    }
                } else {
                    plain.push(c);
                }
            }
            line = plain;
            &line
        } else {
            raw
        };
        let s = raw.trim();
        let positive = |n: &str| n.parse::<usize>().is_ok_and(|n| n > 0);
        let outcome = match check.tool.as_str() {
            "playwright test" => {
                if playwright.line(s).is_none() {
                    return;
                }
                continue;
            }
            "vitest" => {
                let mut words = s.split_whitespace();
                if words.next() != Some("Test") || words.next() != Some("Files") {
                    continue;
                }
                let Some(count) = words.next().filter(|n| positive(n)) else {
                    continue;
                };
                match words.next() {
                    Some("failed") if s.ends_with(')') => Outcome::Fail,
                    Some("passed")
                        if words.next() == Some(format!("({count})").as_str())
                            && words.next().is_none() =>
                    {
                        Outcome::Pass
                    }
                    _ => return,
                }
            }
            "bun test" => {
                let Some((n, status)) = s.split_once(' ') else {
                    continue;
                };
                match status {
                    "pass" => {
                        bun_pass = positive(n);
                        continue;
                    }
                    "fail" if positive(n) => Outcome::Fail,
                    "fail" if n == "0" && bun_pass => Outcome::Pass,
                    _ => continue,
                }
            }
            "unittest" => {
                if let Some(t) = s.strip_prefix("Ran ") {
                    ran = t.split_once(' ').is_some_and(|(n, rest)| {
                        positive(n)
                            && (rest.starts_with("tests in ") || rest.starts_with("test in "))
                    });
                    continue;
                }
                if !ran {
                    continue;
                }
                if s == "OK" {
                    Outcome::Pass
                } else if s.starts_with("FAILED (") && s.ends_with(')') {
                    Outcome::Fail
                } else {
                    continue;
                }
            }
            "cargo test" if s.starts_with("test result: FAILED.") && s.contains(" failed;") => {
                Outcome::Fail
            }
            _ => continue,
        };
        if verdict.replace(outcome).is_some() {
            return;
        }
    }
    if check.tool == "playwright test" {
        verdict = playwright.outcome();
    }
    if let Some(outcome) = verdict
        && (outcome == Outcome::Fail || code.unwrap_or_default() == 0)
    {
        check.outcome = outcome;
    }
}

/// Playwright prints the passed subset last, even on failure. Require one
/// complete run, accounting for every advertised test. Keep counts only.
#[derive(Default)]
struct Playwright {
    total: Option<u32>,
    failed: u32,
    listed: u32,
    passed: u32,
}

impl Playwright {
    fn line(&mut self, s: &str) -> Option<()> {
        if s.is_empty() {
            return Some(());
        }
        // Reject trailing diagnostics (including global teardown errors),
        // partial results and merged runs rather than guessing which won.
        if self.passed != 0 || s.contains('\r') || s.contains("Timed out waiting") {
            return None;
        }
        let positive = |n: &str| n.parse::<u32>().ok().filter(|&n| n > 0);
        if let Some(header) = s.strip_prefix("Running ") {
            let mut words = header.split_whitespace();
            let total = positive(words.next()?)?;
            if self.total.replace(total).is_some()
                || !matches!(words.next()?, "test" | "tests")
                || words.next()? != "using"
                || positive(words.next()?).is_none()
                || !matches!(words.next()?, "worker" | "workers")
                || words.next().is_some()
            {
                return None;
            }
        } else if let Some(count) = s.strip_suffix(" failed") {
            self.total?;
            if self.failed != 0 {
                return None;
            }
            self.failed = positive(count)?;
        } else if let Some((count, time)) = s.split_once(" passed (") {
            self.total?;
            let time = time.strip_suffix(')')?;
            let number = ["ms", "s", "m", "h"]
                .into_iter()
                .find_map(|unit| time.strip_suffix(unit))?;
            if !number
                .parse::<f64>()
                .is_ok_and(|v| v.is_finite() && v >= 0.0)
            {
                return None;
            }
            self.passed = positive(count)?;
        } else if self.failed != 0 {
            // Each failed test in the summary has a separate location/title.
            if !s.contains(" › ") || self.listed >= self.failed {
                return None;
            }
            self.listed += 1;
        } else if s.split_once(' ').is_some_and(|(n, rest)| {
            positive(n).is_some()
                && matches!(rest, "flaky" | "interrupted" | "skipped" | "did not run")
        }) {
            return None;
        }
        Some(())
    }

    fn outcome(&self) -> Option<Outcome> {
        if self.listed != self.failed || self.failed.checked_add(self.passed)? != self.total? {
            return None;
        }
        Some(if self.failed > 0 {
            Outcome::Fail
        } else {
            Outcome::Pass
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cases answered by the old Python recorder's `checks.py`, so both recorders read a command the same way.
    #[test]
    fn answers_match_the_python_recorder() {
        let cases: Vec<(
            String,
            Option<i64>,
            Option<(String, String, String, bool, String)>,
        )> = serde_json::from_str(include_str!("../tests/checks-parity.json")).unwrap();
        assert!(cases.len() > 1000);
        for (command, code, mut expected) in cases {
            // One legacy fixture classified an interrupted pytest as a failure.
            if command == "timeout 60 pytest . 2>/dev/null" && code == Some(2) {
                expected.as_mut().unwrap().4 = "ran".into();
            }
            let got = observed(&command, code).map(|c| {
                let category = format!("{:?}", c.category).to_lowercase();
                let outcome = format!("{:?}", c.outcome).to_lowercase();
                (c.tool, category, c.id, c.broad, outcome)
            });
            assert_eq!(got, expected, "command {command:?} exit {code:?}");
        }
    }
}
