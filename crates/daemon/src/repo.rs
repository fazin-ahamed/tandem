// SPDX-License-Identifier: AGPL-3.0-only
//! The git remote of a project folder, read from git's config files (no `git` program runs), and turned into a
//! plain `https://host/owner/repo` link for the four hosts Tandem knows. A remote that isn't one of those is never
//! sent. Credentials in a remote are dropped here and never leave this module.

use std::path::{Path, PathBuf};

/// The only hosts whose repository links are sent. Self-hosted and unknown hosts are never sent.
const HOSTS: [&str; 4] = ["github.com", "gitlab.com", "codeberg.org", "bitbucket.org"];
/// The server's limit for a repository link.
const MAX_LINK: usize = 200;
/// Git config files are small; anything bigger isn't read.
const MAX_FILE: u64 = 1024 * 1024;

/// The project's normalized repository link, if it has one Tandem may send.
pub fn link(root: &Path) -> Option<String> {
    origin(root).and_then(|raw| normalize(&raw))
}

/// The raw URL of `origin`, or else the only remote. It can carry a password, so callers must not keep it.
fn origin(root: &Path) -> Option<String> {
    let text = read(&config_path(root)?)?;
    let remotes = remotes(&text);
    remotes
        .iter()
        .find(|(name, _)| name == "origin")
        .or_else(|| (remotes.len() == 1).then(|| &remotes[0]))
        .map(|(_, url)| url.clone())
}

fn read(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// The config file that holds the remotes. A linked worktree shares its main checkout's (`commondir`), and a
/// submodule's `.git` file points at its own folder.
fn config_path(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    let git_dir = if dot.is_dir() {
        dot
    } else {
        let text = read(&dot)?;
        let target = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
        let target = PathBuf::from(target);
        let dir = if target.is_absolute() {
            target
        } else {
            root.join(target)
        };
        dir.is_dir().then_some(dir)?
    };
    let common = match read(&git_dir.join("commondir")) {
        Some(text) => {
            let shared = PathBuf::from(text.trim());
            if shared.is_absolute() {
                shared
            } else {
                git_dir.join(shared)
            }
        }
        None => git_dir,
    };
    Some(common.join("config"))
}

/// `(name, url)` for each `[remote "name"]` section that has a `url`, in file order.
fn remotes(config: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut current: Option<String> = None;
    for line in config.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            let inside = header.split(']').next().unwrap_or_default();
            current = inside
                .split_once(char::is_whitespace)
                .filter(|(section, _)| section.eq_ignore_ascii_case("remote"))
                .and_then(|(_, name)| name.trim().strip_prefix('"')?.strip_suffix('"'))
                .map(str::to_owned);
            continue;
        }
        let Some(name) = &current else { continue };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("url")
            && !found.iter().any(|(existing, _)| existing == name)
        {
            found.push((name.clone(), unquote(value)));
        }
    }
    found
}

/// A config value: quoted, or cut at a comment.
fn unquote(value: &str) -> String {
    let value = value.trim();
    if let Some(quoted) = value.strip_prefix('"') {
        return quoted.split('"').next().unwrap_or_default().to_owned();
    }
    value
        .split(['#', ';'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// Turns a remote into `https://host/owner/repo`, or `None` when it isn't a repository on a known host.
/// Accepts https, ssh, git and the `user@host:owner/repo` form. Credentials, ports, queries and fragments are
/// dropped, and so are a trailing slash and `.git`. GitLab groups may nest; the others take exactly two parts.
pub fn normalize(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.len() > 1024
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let (host, path) = if raw.contains("://") {
        let url = url::Url::parse(raw).ok()?;
        if !matches!(url.scheme(), "https" | "ssh" | "git") {
            return None;
        }
        (url.host_str()?.to_ascii_lowercase(), url.path().to_owned())
    } else {
        // The scp-like form. A Windows drive or a local path never names a known host.
        let (left, path) = raw.split_once(':')?;
        if left.contains('/') {
            return None;
        }
        (
            left.rsplit('@').next()?.to_ascii_lowercase(),
            path.to_owned(),
        )
    };
    if !HOSTS.contains(&host.as_str()) {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    let parts: Vec<&str> = path.split('/').collect();
    let plain = |part: &&str| {
        !part.is_empty()
            && *part != "."
            && *part != ".."
            && *part != "-"
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !parts.iter().all(plain) || parts.len() < 2 || (host != "gitlab.com" && parts.len() != 2) {
        return None;
    }
    let link = format!("https://{host}/{}", parts.join("/"));
    (link.len() <= MAX_LINK).then_some(link)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_are_normalized_and_credentials_never_survive() {
        let cases = [
            (
                "https://github.com/owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "https://github.com/owner/repo/",
                "https://github.com/owner/repo",
            ),
            (
                "https://github.com:443/owner/repo?x=1#frag",
                "https://github.com/owner/repo",
            ),
            (
                "https://x-access-token:ghp_SECRET@github.com/owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "https://user@GitHub.com/Owner/Repo",
                "https://github.com/Owner/Repo",
            ),
            (
                "git@github.com:owner/repo.git",
                "https://github.com/owner/repo",
            ),
            ("github.com:owner/repo", "https://github.com/owner/repo"),
            (
                "ssh://git@github.com:22/owner/repo.git",
                "https://github.com/owner/repo",
            ),
            (
                "ssh://git@codeberg.org/owner/repo",
                "https://codeberg.org/owner/repo",
            ),
            (
                "git://bitbucket.org/owner/repo.git",
                "https://bitbucket.org/owner/repo",
            ),
            (
                "git@gitlab.com:group/sub/team/repo.git",
                "https://gitlab.com/group/sub/team/repo",
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(normalize(raw).as_deref(), Some(expected), "{raw}");
        }
    }

    #[test]
    fn only_known_hosts_and_repository_shapes_are_sent() {
        let refused = [
            "https://git.example.org/owner/repo.git",
            "ssh://git@192.168.1.10/owner/repo.git",
            "/home/me/src/repo",
            "../repo",
            "C:\\src\\repo",
            "file:///home/me/repo",
            "http://github.com/owner/repo",
            "https://github.com/owner",
            "https://github.com/owner/repo/tree/main",
            "https://github.com/owner/../repo",
            "https://github.com/owner/re%20po",
            "https://github.com/owner/repo name",
            "https://github.evil.com/owner/repo",
            "",
        ];
        for raw in refused {
            assert_eq!(normalize(raw), None, "{raw}");
        }
    }

    #[test]
    fn links_are_kept_under_the_server_limit() {
        let long = format!("https://gitlab.com/{}/repo", "a/".repeat(100));
        assert_eq!(normalize(&long), None);
    }

    #[test]
    fn origin_then_the_only_remote_then_nothing() {
        let config = "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://github.com/a/one\n\
            [remote \"origin\"]\n\turl = \"git@github.com:b/two.git\" # mine\n";
        let found = remotes(config);
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].1, "git@github.com:b/two.git");
        assert_eq!(
            remotes("[remote \"only\"]\n url = https://codeberg.org/c/three\n")[0].0,
            "only"
        );
        assert!(remotes("[core]\nurl = https://github.com/x/y\n").is_empty());
    }

    #[test]
    fn worktrees_and_submodules_find_their_config() {
        let root =
            std::env::temp_dir().join(format!("tandem-repo-{}", uuid::Uuid::new_v4().simple()));
        let main = root.join("main/.git");
        let worktree = main.join("worktrees/feature");
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::write(
            main.join("config"),
            "[remote \"origin\"]\nurl = https://github.com/o/r\n",
        )
        .unwrap();
        std::fs::write(worktree.join("commondir"), "../..\n").unwrap();
        let checkout = root.join("feature");
        std::fs::create_dir_all(&checkout).unwrap();
        std::fs::write(
            checkout.join(".git"),
            format!("gitdir: {}\n", worktree.display()),
        )
        .unwrap();
        assert_eq!(link(&checkout).as_deref(), Some("https://github.com/o/r"));

        let module = root.join("super/.git/modules/lib");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(
            module.join("config"),
            "[remote \"origin\"]\nurl = git@gitlab.com:g/lib.git\n",
        )
        .unwrap();
        let sub = root.join("super/lib");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join(".git"), "gitdir: ../.git/modules/lib\n").unwrap();
        assert_eq!(link(&sub).as_deref(), Some("https://gitlab.com/g/lib"));
        assert_eq!(link(&root.join("nothing")), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
