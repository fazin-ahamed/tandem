// SPDX-License-Identifier: AGPL-3.0-only
//! Reads a sent project's public repository and compares it with the time. The dates on commits come from the maker's
//! computer and can be set to anything, so they are held against the times GitHub itself wrote down for each push.
//! Only counts, dates and file digests are kept: never a name, an email address, a message or a line of code.

use super::{Finding, Weight};
use axum::http::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue, LINK, LOCATION};
use axum::http::{HeaderName, StatusCode};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use tandem_engine::DAY_MS;
use utoipa::ToSchema;

const HOUR: i64 = 3_600_000;
/// A full listing of the largest repository GitHub will list is about 7 MB.
const MOST_BYTES: usize = 12 << 20;
const PAGES: usize = 5;

#[derive(Clone)]
pub struct Settings {
    /// No trailing slash, such as https://api.github.com.
    pub api: String,
    /// A token without any permission raises the limit from 60 to 5,000 requests an hour. Never printed or logged.
    pub token: Option<String>,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("api", &self.api)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Why there is no answer.
#[derive(Debug)]
pub enum Miss {
    /// It isn't there, or isn't public.
    Gone,
    /// GitHub wants us to wait until then.
    Wait(DateTime<Utc>),
    Failed(String),
}

type Answer<T> = std::result::Result<T, Miss>;

pub struct GitHub<'a> {
    pub http: &'a reqwest::Client,
    pub settings: &'a Settings,
}

impl GitHub<'_> {
    async fn get<T: DeserializeOwned>(&self, path: &str) -> Answer<(T, HeaderMap)> {
        let api = &self.settings.api;
        let mut url = format!("{api}{path}");
        // A renamed repository answers with its new address, on the same host. Nothing else is followed.
        for _ in 0..3 {
            let mut request = self
                .http
                .get(&url)
                .header(ACCEPT, "application/vnd.github+json")
                .header(
                    HeaderName::from_static("x-github-api-version"),
                    "2022-11-28",
                );
            if let Some(token) = &self.settings.token {
                let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                    .map_err(|_| Miss::Failed("the token can't be sent".into()))?;
                value.set_sensitive(true);
                request = request.header(AUTHORIZATION, value);
            }
            let response = request
                .send()
                .await
                .map_err(|error| Miss::Failed(error.without_url().to_string()))?;
            let status = response.status();
            let headers = response.headers().clone();
            if status.is_redirection() {
                let next = headers.get(LOCATION).and_then(|v| v.to_str().ok());
                match next.filter(|next| next.starts_with(&format!("{api}/"))) {
                    Some(next) => url = next.to_owned(),
                    None => return Err(Miss::Gone),
                }
                continue;
            }
            if matches!(
                status,
                StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
            ) {
                if let Some(until) = wait(&headers) {
                    return Err(Miss::Wait(until));
                }
                return Err(Miss::Gone);
            }
            if matches!(
                status,
                StatusCode::NOT_FOUND
                    | StatusCode::GONE
                    | StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS
            ) {
                return Err(Miss::Gone);
            }
            if !status.is_success() {
                return Err(Miss::Failed(format!("GitHub answered {status}")));
            }
            let body = super::body(response, MOST_BYTES)
                .await
                .map_err(|error| Miss::Failed(error.to_string()))?;
            let value = serde_json::from_slice(&body)
                .map_err(|_| Miss::Failed("GitHub's answer wasn't understood".into()))?;
            return Ok((value, headers));
        }
        Err(Miss::Failed("GitHub kept redirecting".into()))
    }

    /// Empty for a part that doesn't exist, such as the commits of an empty repository.
    async fn list<T: DeserializeOwned + Default>(&self, path: &str) -> Answer<(T, HeaderMap)> {
        match self.get(path).await {
            Err(Miss::Gone) => Ok(Default::default()),
            // An empty repository answers 409 here.
            Err(Miss::Failed(why)) if why.contains("409") => Ok(Default::default()),
            other => other,
        }
    }
}

fn wait(headers: &HeaderMap) -> Option<DateTime<Utc>> {
    let number = |name: &str| -> Option<i64> { headers.get(name)?.to_str().ok()?.parse().ok() };
    if let Some(seconds) = number("retry-after") {
        return Some(Utc::now() + chrono::Duration::seconds(seconds.clamp(1, 7200)));
    }
    (number("x-ratelimit-remaining") == Some(0)).then(|| {
        let reset = number("x-ratelimit-reset").and_then(|at| DateTime::from_timestamp(at + 5, 0));
        reset
            .unwrap_or_else(|| Utc::now() + chrono::Duration::hours(1))
            .clamp(Utc::now(), Utc::now() + chrono::Duration::hours(2))
    })
}

#[derive(Deserialize)]
struct Repository {
    full_name: String,
    created_at: DateTime<Utc>,
    default_branch: String,
    #[serde(default)]
    fork: bool,
    parent: Option<Named>,
    template_repository: Option<Named>,
    owner: Account,
}

#[derive(Deserialize)]
struct Named {
    full_name: String,
}

#[derive(Clone, Deserialize)]
struct Account {
    login: String,
    #[serde(rename = "type", default)]
    kind: String,
}

#[derive(Deserialize)]
struct Push {
    after: String,
    timestamp: DateTime<Utc>,
    activity_type: String,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
    commit: Dates,
    /// The GitHub account, when GitHub can match one.
    author: Option<Account>,
    #[serde(default)]
    parents: Vec<Parent>,
}

#[derive(Deserialize)]
struct Dates {
    author: Dated,
    committer: Dated,
}

#[derive(Deserialize)]
struct Dated {
    date: DateTime<Utc>,
}

#[derive(Deserialize)]
struct Parent {
    sha: String,
}

#[derive(Default, Deserialize)]
struct Tree {
    #[serde(default)]
    tree: Vec<Blob>,
}

#[derive(Deserialize)]
struct Blob {
    path: String,
    sha: String,
    size: Option<i64>,
}

#[derive(Default, Deserialize)]
struct Compared {
    #[serde(default)]
    files: Vec<Changed>,
}

#[derive(Deserialize)]
struct Changed {
    filename: String,
    additions: i64,
}

/// One UTC day of a repository, for the picture beside the counted time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CodeDay {
    pub date: String,
    /// Commits dated this day by the maker's computer.
    pub commits: i64,
    /// Commits that reached GitHub this day, by GitHub's clock.
    pub arrived: i64,
}

/// What a reviewer sees of the repository.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct CodeFacts {
    /// Its address now, which differs from the sent one after a rename.
    pub code: String,
    pub created_on: String,
    /// The repository it was copied from on GitHub, if any.
    pub from: Option<String>,
    /// Commits inside the sent time.
    pub commits: i64,
    /// More commits exist than were read.
    pub more: bool,
    /// Commits from before the sent time.
    pub before: i64,
    /// Of `commits`, by another GitHub account than the owner. Null for an organisation's repository.
    pub by_others: Option<i64>,
    /// Lines added in source files inside the sent time, or about how many there are when all of it is new.
    pub lines: Option<i64>,
    pub days: Vec<CodeDay>,
}

pub struct Asked<'a> {
    /// owner/name, lowercase.
    pub name: &'a str,
    pub from: i64,
    pub to: i64,
    /// Counted milliseconds by UTC day.
    pub counted: &'a [(String, i64)],
    /// Whether the maker already sent it as an update to something approved.
    pub update: bool,
    /// Other approved repositories of this maker: owner/name and who approved it.
    pub earlier: &'a [(String, String)],
    /// The GitHub name on the maker's other approved projects, when there is only one.
    pub known_as: Option<&'a str>,
}

#[derive(Default)]
pub struct Found {
    pub facts: Option<CodeFacts>,
    pub findings: Vec<Finding>,
    pub prints: Vec<i64>,
}

pub fn parts(code_key: &str) -> Option<&str> {
    let name = code_key.strip_prefix("github.com/")?;
    let fine = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    let (owner, repo) = name.split_once('/')?;
    (fine(owner) && fine(repo)).then_some(name)
}

/// Code a person writes. What tools make, copy in or generate is left out.
fn source(path: &str) -> bool {
    const KINDS: [&str; 45] = [
        "c", "h", "cc", "cpp", "hpp", "cs", "css", "scss", "dart", "ex", "exs", "gd", "go", "htm",
        "html", "ino", "java", "js", "jsx", "mjs", "cjs", "kt", "lua", "m", "php", "pl", "py",
        "rb", "rs", "sh", "sql", "svelte", "swift", "ts", "tsx", "vue", "zig", "tscn", "ipynb",
        "scala", "hs", "ml", "asm", "s", "clj",
    ];
    const MADE: [&str; 20] = [
        "node_modules",
        "vendor",
        "dist",
        "build",
        "target",
        ".next",
        "venv",
        ".venv",
        "site-packages",
        "third_party",
        "addons",
        "pods",
        "ios",
        "android",
        "macos",
        "windows",
        "linux",
        "library",
        "generated",
        "__pycache__",
    ];
    let path = path.to_lowercase();
    let (folders, file) = path.rsplit_once('/').unwrap_or(("", &path));
    let kind = file.rsplit_once('.').map_or("", |(_, kind)| kind);
    KINDS.contains(&kind)
        && !file.contains(".min.")
        && !folders.split('/').any(|folder| MADE.contains(&folder))
}

/// Boards and models hold hours that lines can't show.
fn drawn(path: &str) -> bool {
    const KINDS: [&str; 16] = [
        "kicad_pcb",
        "kicad_sch",
        "kicad_pro",
        "step",
        "stp",
        "stl",
        "f3d",
        "f3z",
        "3mf",
        "blend",
        "sch",
        "brd",
        "gbr",
        "scad",
        "psd",
        "fig",
    ];
    let kind = path.rsplit_once('.').map_or("", |(_, kind)| kind);
    KINDS.contains(&kind.to_lowercase().as_str())
}

fn print(sha: &str) -> Option<i64> {
    u64::from_str_radix(sha.get(..16)?, 16)
        .ok()
        .map(|n| n as i64)
}

/// Source files worth comparing: not empty, and longer than a stub.
fn prints(tree: &Tree) -> HashSet<i64> {
    tree.tree
        .iter()
        .filter(|b| b.size.is_some_and(|size| size >= 200) && source(&b.path))
        .take(5000)
        .filter_map(|b| print(&b.sha))
        .collect()
}

/// In 411 approved projects measured on 2026-12-30, no two unrelated ones of 84,255 pairs shared half their files.
pub fn same_files(shared: usize, of: usize) -> bool {
    shared >= 5 && shared * 2 >= of
}

fn day_of(at: DateTime<Utc>) -> i64 {
    at.timestamp_millis().div_euclid(DAY_MS)
}

fn day_of_date(date: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    Some(
        date.and_time(chrono::NaiveTime::MIN)
            .and_utc()
            .timestamp_millis()
            / DAY_MS,
    )
}

/// How many pages of one there are, which GitHub only says in the link to the last one.
fn last_page(headers: &HeaderMap) -> Option<i64> {
    let links = headers.get(LINK)?.to_str().ok()?;
    let last = links.split(',').find(|l| l.contains("rel=\"last\""))?;
    let (_, rest) = last
        .split_once("&page=")
        .or_else(|| last.split_once("?page="))?;
    rest.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// The path of the next page, when GitHub names one on its own host.
fn next(headers: &HeaderMap, api: &str) -> Option<String> {
    let links = headers.get(LINK)?.to_str().ok()?;
    let next = links.split(',').find(|l| l.contains("rel=\"next\""))?;
    let url = next.split_once('<')?.1.split_once('>')?.0;
    url.strip_prefix(api)
        .filter(|path| path.starts_with('/'))
        .map(str::to_owned)
}

fn stamp(ms: i64) -> String {
    super::rfc3339(ms)
}

pub async fn look(hub: &GitHub<'_>, asked: &Asked<'_>) -> Answer<Found> {
    let repo: Repository = match hub.get(&format!("/repos/{}", asked.name)).await {
        Ok((repo, _)) => repo,
        Err(Miss::Gone) => {
            return Ok(Found {
                findings: vec![Finding {
                    id: "code_gone".into(),
                    weight: Weight::Ask,
                    title: "The code doesn't open".into(),
                    seen: "GitHub says there is no public repository at that address.".into(),
                    usual: "It is still private, or it was renamed or deleted.".into(),
                    ask: "Your code link doesn't open for us. Can you make the repository public?"
                        .into(),
                    ..Finding::default()
                }],
                ..Found::default()
            });
        }
        Err(miss) => return Err(miss),
    };
    let name = parts(&format!("github.com/{}", repo.full_name.to_lowercase()))
        .ok_or(Miss::Gone)?
        .to_owned();
    // Branch names can hold anything, so only the ones that fit a path are used and the rest fall back to HEAD.
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    let branch = match repo.default_branch.bytes().all(plain) {
        true => repo.default_branch.as_str(),
        false => "HEAD",
    };
    let mut commits: Vec<Commit> = Vec::new();
    let mut more = false;
    for page in 1..=PAGES {
        let path = format!(
            "/repos/{name}/commits?sha={branch}&since={}&until={}&per_page=100&page={page}",
            stamp(asked.from),
            stamp(asked.to)
        );
        let (part, _): (Vec<Commit>, _) = hub.list(&path).await?;
        let full = part.len() == 100;
        commits.extend(part);
        more = full;
        if !full {
            break;
        }
    }
    let (older, headers): (Vec<Commit>, _) = hub
        .list(&format!(
            "/repos/{name}/commits?sha={branch}&until={}&per_page=1",
            stamp(asked.from)
        ))
        .await?;
    let before = last_page(&headers).unwrap_or(older.len() as i64);
    let mut pushes: Vec<Push> = Vec::new();
    let mut path = Some(format!("/repos/{name}/activity?per_page=100"));
    for _ in 0..PAGES {
        let Some(at) = path.take() else { break };
        let (part, headers): (Vec<Push>, _) = hub.list(&at).await?;
        let reached = part
            .last()
            .is_some_and(|p| p.timestamp.timestamp_millis() < asked.from);
        pushes.extend(part);
        if !reached {
            path = next(&headers, &hub.settings.api);
        }
    }
    let (tree, _): (Tree, _) = hub
        .list(&format!("/repos/{name}/git/trees/{branch}?recursive=1"))
        .await?;
    let lines = match older.first() {
        Some(base) => {
            let (diff, _): (Compared, _) = hub
                .list(&format!("/repos/{name}/compare/{}...{branch}", base.sha))
                .await?;
            // GitHub lists 300 files at most. Past that, the number would be too low.
            (diff.files.len() < 300 && !diff.files.is_empty()).then(|| {
                diff.files
                    .iter()
                    .filter(|f| source(&f.filename))
                    .map(|f| f.additions)
                    .sum()
            })
        }
        None if tree.tree.is_empty() => None,
        // About 35 bytes to a line, as measured on approved projects.
        None => Some(
            tree.tree
                .iter()
                .filter(|b| source(&b.path))
                .filter_map(|b| b.size)
                .map(|size| size.min(150_000) / 35)
                .sum(),
        ),
    };
    let mine = prints(&tree);
    let mut findings = Vec::new();
    // Without a token there are 60 requests an hour for every project together.
    let most = if hub.settings.token.is_some() { 5 } else { 2 };
    let root = commits
        .iter()
        .find(|c| c.parents.is_empty())
        .map(|c| c.sha.clone());
    for (other, program) in asked.earlier.iter().filter(|(o, _)| *o != name).take(most) {
        findings.extend(reused(hub, other, program, &mine, root.as_deref()).await?);
    }
    let read = Read {
        repo: &repo,
        commits: &commits,
        pushes: &pushes,
        before,
        more,
        lines,
        drawn: tree.tree.iter().any(|b| drawn(&b.path)),
    };
    let (facts, more_findings) = judge(&read, asked, &name);
    findings.extend(more_findings);
    let mut prints: Vec<i64> = mine.into_iter().collect();
    prints.sort_unstable();
    prints.truncate(1500);
    Ok(Found {
        facts: Some(facts),
        findings,
        prints,
    })
}

/// Whether the maker's earlier approved project is in this one, under a new name.
async fn reused(
    hub: &GitHub<'_>,
    other: &str,
    program: &str,
    mine: &HashSet<i64>,
    root: Option<&str>,
) -> Answer<Option<Finding>> {
    let (tree, _): (Tree, _) = hub
        .list(&format!("/repos/{other}/git/trees/HEAD?recursive=1"))
        .await?;
    let shared = prints(&tree).intersection(mine).count();
    let mut history = false;
    if let Some(root) = root.filter(|_| !tree.tree.is_empty()) {
        // A copy that kept its history shares its very first commit.
        history = match hub
            .get::<Commit>(&format!("/repos/{other}/commits/{root}"))
            .await
        {
            Ok(_) => true,
            Err(Miss::Wait(until)) => return Err(Miss::Wait(until)),
            Err(_) => false,
        };
    }
    let files = same_files(shared, mine.len());
    if !files && !history {
        return Ok(None);
    }
    let what = match (files, history) {
        (true, true) => format!(
            "{shared} of {} source files are identical, and both start from the same commit.",
            mine.len()
        ),
        (true, false) => format!("{shared} of {} source files are identical.", mine.len()),
        _ => "Both start from the same commit.".into(),
    };
    Ok(Some(Finding {
        id: "reused_code".into(),
        weight: Weight::Conflict,
        title: "It contains an approved project".into(),
        seen: format!("{program} already approved github.com/{other} by this maker. {what}"),
        usual: "They built on their own older project. Then it is an update, and the older part doesn't count again.".into(),
        ask: format!(
            "Much of this code is also in github.com/{other}, which {program} approved. What is new here?"
        ),
        ..Finding::default()
    }))
}

struct Read<'a> {
    repo: &'a Repository,
    commits: &'a [Commit],
    pushes: &'a [Push],
    before: i64,
    more: bool,
    lines: Option<i64>,
    drawn: bool,
}

fn judge(read: &Read<'_>, asked: &Asked<'_>, name: &str) -> (CodeFacts, Vec<Finding>) {
    let Read { repo, commits, .. } = read;
    let mut out = Vec::new();
    let counted: BTreeMap<i64, i64> = asked
        .counted
        .iter()
        .filter_map(|(date, ms)| Some((day_of_date(date)?, *ms)))
        .collect();
    let total: i64 = counted.values().sum();
    let owner = repo.owner.login.to_lowercase();
    let robot = |a: &Account| a.kind == "Bot" || a.login.ends_with("[bot]");
    let known: Vec<&Account> = commits
        .iter()
        .filter_map(|c| c.author.as_ref())
        .filter(|a| !robot(a))
        .collect();
    let by_others = (repo.owner.kind != "Organization").then(|| {
        known
            .iter()
            .filter(|a| a.login.to_lowercase() != owner)
            .count() as i64
    });
    let arrived = arrivals(commits, read.pushes);
    let mut days: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    for commit in commits.iter() {
        days.entry(day_of(commit.commit.committer.date))
            .or_default()
            .0 += 1;
    }
    for at in arrived.values() {
        days.entry(day_of(*at)).or_default().1 += 1;
    }
    let facts = CodeFacts {
        code: format!("github.com/{name}"),
        created_on: super::date(repo.created_at.timestamp_millis()),
        from: repo
            .parent
            .as_ref()
            .or(repo.template_repository.as_ref())
            .map(|p| p.full_name.clone()),
        commits: commits.len() as i64,
        more: read.more,
        before: read.before,
        by_others,
        lines: read.lines,
        days: days
            .iter()
            .map(|(day, (commits, arrived))| CodeDay {
                date: super::date(day * DAY_MS),
                commits: *commits,
                arrived: *arrived,
            })
            .collect(),
    };
    if name != asked.name {
        out.push(Finding::unknown(
            "code_renamed",
            "The repository has a new name",
            format!(
                "github.com/{} is now github.com/{name}. Both names were checked.",
                asked.name
            ),
        ));
    }
    if let Some(known) = asked
        .known_as
        .filter(|k| *k != owner && repo.owner.kind == "User")
    {
        out.push(Finding {
            id: "code_other_owner".into(),
            weight: Weight::Ask,
            title: "It belongs to another GitHub account".into(),
            seen: format!(
                "The maker's approved projects are {known}'s. This repository is {}'s.",
                repo.owner.login
            ),
            usual: "They changed accounts, or a teammate keeps the code.".into(),
            ask: format!(
                "The repository belongs to {}. Is that your account, and which parts are yours?",
                repo.owner.login
            ),
            ..Finding::default()
        });
    }
    if let Some(parent) = repo.parent.as_ref().filter(|_| repo.fork) {
        out.push(Finding {
            id: "code_fork".into(),
            weight: Weight::Ask,
            title: "A copy of someone's repository".into(),
            seen: format!(
                "GitHub says it is a fork of {}. Look only at what this maker changed.",
                parent.full_name
            ),
            usual: "Contributing to or building on open source.".into(),
            ask: format!(
                "Your repository is a fork of {}. Which parts did you make?",
                parent.full_name
            ),
            ..Finding::default()
        });
    }
    // A few early commits are a head start. Half of them or more is another matter.
    if read.before > 0 && read.before >= commits.len() as i64 && !asked.update && !repo.fork {
        out.push(Finding {
            id: "code_older".into(),
            weight: Weight::Ask,
            title: "Much of it is older than this time".into(),
            seen: format!(
                "{} from before {}. That work isn't in the hours, so check that the features are new.",
                super::many(read.before, "commit is", "commits are"),
                super::full_date(asked.from)
            ),
            usual: "They started before the program did.".into(),
            ask: "Part of the code is older than the time you sent. What did you add since?".into(),
            ..Finding::default()
        });
    }
    if commits.is_empty() && total >= HOUR {
        out.push(Finding {
            id: "no_commits".into(),
            weight: Weight::Ask,
            title: "No code from this time".into(),
            seen: format!(
                "{} counted between {} and {}, and no commit on the main branch is from then.",
                super::hours(total),
                super::full_date(asked.from),
                super::full_date(asked.to)
            ),
            usual: "The work isn't pushed yet, or it is on another branch.".into(),
            ask: "We can't find any commits from the time you sent. Is the work pushed to the main branch?".into(),
            ..Finding::default()
        });
        return (facts, out);
    }
    if let Some(others) =
        by_others.filter(|o| known.len() >= 5 && *o * 10 >= known.len() as i64 * 3)
    {
        out.push(Finding {
            id: "code_others".into(),
            weight: Weight::Ask,
            title: "Other people wrote part of it".into(),
            seen: format!(
                "{others} of {} commits in this time are by someone other than {}.",
                known.len(),
                repo.owner.login
            ),
            usual: "A team, or the maker's second GitHub account.".into(),
            ask: "Other accounts made part of these commits. Who are they, and which parts are yours?".into(),
            ..Finding::default()
        });
    }
    out.extend(after_the_last_commit(commits, &counted, read));
    out.extend(dates(commits, &arrived, read.pushes));
    if let Some(lines) = read.lines.filter(|_| !read.drawn && !read.more) {
        let hours = total / HOUR;
        if hours >= 5 && lines < hours * 5 {
            out.push(Finding {
                id: "little_code".into(),
                weight: Weight::Ask,
                title: "Very little code for the time".into(),
                seen: format!(
                    "About {} added over {}. Of approved projects over 5 hours, 1 in 20 has this little.",
                    super::many(lines, "line", "lines"),
                    super::hours(total)
                ),
                usual: "Art, research, hardware, a hard bug, or work that isn't pushed.".into(),
                ask: "There isn't much code for the hours yet. What took most of the time?".into(),
                ..Finding::default()
            });
        }
    }
    // What backs the time up. GitHub's clock isn't the maker's.
    let worked: Vec<i64> = counted
        .iter()
        .filter(|(_, ms)| **ms >= 10 * 60_000)
        .map(|(day, _)| *day)
        .collect();
    let reached: HashSet<i64> = arrived.values().map(|at| day_of(*at)).collect();
    let met = worked
        .iter()
        .filter(|day| reached.contains(day) || reached.contains(&(**day + 1)))
        .count();
    if met >= 3 && met * 2 >= worked.len() {
        out.push(Finding {
            id: "pushed_along".into(),
            weight: Weight::Clear,
            title: "Code arrived as the work happened".into(),
            seen: format!(
                "On {met} of {} worked days, new commits reached GitHub that day or the next, by GitHub's clock.",
                worked.len()
            ),
            ..Finding::default()
        });
    }
    (facts, out)
}

/// When each commit first reached GitHub: the earliest push it was part of.
fn arrivals(commits: &[Commit], pushes: &[Push]) -> HashMap<String, DateTime<Utc>> {
    let parents: HashMap<&str, &[Parent]> = commits
        .iter()
        .map(|c| (c.sha.as_str(), c.parents.as_slice()))
        .collect();
    let mut order: Vec<&Push> = pushes
        .iter()
        .filter(|p| p.activity_type != "branch_deletion")
        .collect();
    order.sort_by_key(|p| p.timestamp);
    let mut out: HashMap<String, DateTime<Utc>> = HashMap::new();
    for push in order {
        let mut open = vec![push.after.as_str()];
        while let Some(sha) = open.pop() {
            let Some(before) = parents.get(sha) else {
                continue;
            };
            if out.contains_key(sha) {
                continue;
            }
            out.insert(sha.to_owned(), push.timestamp);
            open.extend(before.iter().map(|p| p.sha.as_str()));
        }
    }
    out
}

/// Time counted well after the newest commit can't be in what the reviewer is looking at.
fn after_the_last_commit(
    commits: &[Commit],
    counted: &BTreeMap<i64, i64>,
    read: &Read<'_>,
) -> Option<Finding> {
    let last = commits.iter().map(|c| c.commit.committer.date).max()?;
    let late: Vec<(i64, i64)> = counted
        .iter()
        .filter(|(day, _)| **day > day_of(last) + 1)
        .map(|(day, ms)| (*day, *ms))
        .collect();
    let ms: i64 = late.iter().map(|(_, ms)| ms).sum();
    let total: i64 = counted.values().sum();
    (ms >= 2 * HOUR && ms * 5 >= total && !read.more).then(|| Finding {
        id: "after_last_commit".into(),
        weight: Weight::Ask,
        title: "Hours after the last commit".into(),
        seen: format!(
            "{} counted after {}, when the newest commit was made. None of that work is in the code.",
            super::hours(ms),
            super::full_date(last.timestamp_millis())
        ),
        usual: "They haven't pushed yet, or they were testing, drawing or writing.".into(),
        ask: format!(
            "The newest commit is from {}, but {} came after it. What were those hours, and is that work pushed?",
            super::full_date(last.timestamp_millis()),
            super::hours(ms)
        ),
        days: late.iter().map(|(day, _)| super::date(day * DAY_MS)).collect(),
        off: false,
    })
}

/// What a commit says about itself, next to when GitHub first saw it.
fn dates(
    commits: &[Commit],
    arrived: &HashMap<String, DateTime<Utc>>,
    pushes: &[Push],
) -> Vec<Finding> {
    let mut out = Vec::new();
    // Merges made on github.com and squashes carry GitHub's own clock, so they can't be ahead of it.
    let ahead = commits
        .iter()
        .filter(|c| {
            arrived
                .get(&c.sha)
                .is_some_and(|at| c.commit.committer.date > *at + chrono::Duration::minutes(15))
        })
        .count();
    if ahead > 0 {
        out.push(Finding {
            id: "commit_from_the_future".into(),
            weight: Weight::Conflict,
            title: "Commits dated after they arrived".into(),
            seen: format!(
                "{ahead} of {} commits are dated later than the push that brought them to GitHub. That can't be true.",
                commits.len()
            ),
            usual: "The computer's clock or time zone is set wrong. Then every commit is off by the same amount.".into(),
            ask: "Some commits are dated after GitHub received them. Is your computer's clock right, or were dates changed?".into(),
            ..Finding::default()
        });
    }
    let single: Vec<&Commit> = commits.iter().filter(|c| c.parents.len() < 2).collect();
    let zero = |at: DateTime<Utc>| at.timestamp() % 60 == 0;
    let round = single
        .iter()
        .filter(|c| zero(c.commit.author.date) || zero(c.commit.committer.date))
        .count();
    if round >= 5 && unlikely(round, single.len(), 1.0 / 40.0) {
        out.push(Finding {
            id: "commit_round_dates".into(),
            weight: Weight::Conflict,
            title: "Commit dates typed in by hand".into(),
            seen: format!(
                "{round} of {} commits are dated exactly on a minute. About 1 in 60 should be. Of 411 approved projects, 1 looks like this.",
                single.len()
            ),
            usual: "Dates set after the fact, for example when moving a project into Git.".into(),
            ask: "Many commits are dated exactly on the minute. Were their dates set by hand, and why?".into(),
            ..Finding::default()
        });
    }
    let mut times: Vec<i64> = single
        .iter()
        .map(|c| c.commit.committer.date.timestamp())
        .collect();
    times.sort_unstable();
    let gaps: Vec<i64> = times
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|gap| *gap >= 30)
        .collect();
    let (mut run, mut longest) = (1, 1);
    for w in gaps.windows(2) {
        run = if (w[0] - w[1]).abs() <= 2 { run + 1 } else { 1 };
        longest = longest.max(run);
    }
    if longest >= 5 {
        out.push(Finding {
            id: "commit_even_gaps".into(),
            weight: Weight::Conflict,
            title: "Commits on a timer".into(),
            seen: format!(
                "{} commits in a row are the same time apart to within 2 seconds. None of 411 approved projects has this.",
                longest + 1
            ),
            usual: "A tool that saves on a timer.".into(),
            ask: "Several commits are exactly the same time apart. What made them?".into(),
            ..Finding::default()
        });
    }
    let dated: HashSet<i64> = single
        .iter()
        .map(|c| day_of(c.commit.committer.date))
        .collect();
    let (first, last) = (arrived.values().min(), arrived.values().max());
    if let (Some(first), Some(last)) = (first, last)
        && dated.len() >= 4
        && arrived.len() * 10 >= commits.len() * 9
        && *last - *first <= chrono::Duration::hours(1)
        && !pushes.is_empty()
    {
        out.push(Finding::unknown(
            "one_push",
            "All commits arrived together",
            format!(
                "Their dates cover {} days, but GitHub received them all on {}. The dates come from the maker's computer, so they don't confirm the hours.",
                dated.len(),
                super::full_date(first.timestamp_millis())
            ),
        ));
    }
    out
}

/// Whether `hits` of `of` is out of reach for luck that hits `chance` of the time: under one in a million.
fn unlikely(hits: usize, of: usize, chance: f64) -> bool {
    let (n, k) = (of as f64, hits as f64);
    let share = k / n;
    if share <= chance {
        return false;
    }
    // The Chernoff bound, which is never lower than the true odds.
    let bits = if share >= 1.0 {
        -(chance.ln())
    } else {
        share * (share / chance).ln() + (1.0 - share) * ((1.0 - share) / (1.0 - chance)).ln()
    };
    n * bits > 13.8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_repository_names_reach_a_path() {
        assert_eq!(parts("github.com/juno/kelp.radio"), Some("juno/kelp.radio"));
        for bad in [
            "gitlab.com/a/b",
            "github.com/a",
            "github.com/a/b/c",
            "github.com/a/..",
            "github.com/a/b%2f",
            "github.com//b",
        ] {
            assert_eq!(parts(bad), None, "{bad}");
        }
    }

    #[test]
    fn generated_and_copied_files_are_not_the_makers_code() {
        for yes in ["src/main.rs", "Game.CS", "a/b/index.html"] {
            assert!(source(yes), "{yes}");
        }
        for no in [
            "node_modules/x/index.js",
            "web/dist/app.js",
            "lib/jquery.min.js",
            "package-lock.json",
            "README.md",
            "windows/runner/utils.cpp",
        ] {
            assert!(!source(no), "{no}");
        }
    }

    #[test]
    fn luck_does_not_raise_the_flag() {
        // 19 of 113 on the minute is the one approved project that has it; three of thirty happens.
        assert!(unlikely(19, 113, 1.0 / 40.0));
        assert!(!unlikely(3, 30, 1.0 / 40.0));
        assert!(!unlikely(5, 60, 1.0 / 40.0));
        assert!(unlikely(8, 8, 1.0 / 40.0));
    }

    #[test]
    fn the_last_page_is_the_number_of_commits() {
        let mut headers = HeaderMap::new();
        headers.insert(LINK, HeaderValue::from_static(
            "<https://api.github.com/repositories/1/commits?per_page=1&page=2>; rel=\"next\", <https://api.github.com/repositories/1/commits?per_page=1&page=312>; rel=\"last\"",
        ));
        assert_eq!(last_page(&headers), Some(312));
    }
}
