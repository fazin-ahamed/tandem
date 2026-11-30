// SPDX-License-Identifier: AGPL-3.0-only
//! Which folder a file belongs to. Paths are read here and stay on this computer.

use std::path::{Component, Path, PathBuf};

const EXCLUDED: [&str; 6] = [".git", ".hg", ".venv", "node_modules", "dist", "build"];
const VENDORED: [&str; 3] = ["node_modules", "vendor", "site-packages"];

/// An absolute path with links resolved. A file that doesn't exist yet keeps its name under a resolved folder.
pub fn resolve(raw: &str) -> Option<PathBuf> {
    let path = Path::new(raw);
    if raw.len() > 4096 || raw.contains('\0') || !path.is_absolute() {
        return None;
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return path.canonicalize().ok();
    }
    for ancestor in path.ancestors() {
        if let Ok(found) = ancestor.canonicalize() {
            let rest = path.strip_prefix(ancestor).ok()?;
            return Some(if rest.as_os_str().is_empty() {
                found
            } else {
                found.join(rest)
            });
        }
    }
    None
}

/// The nearest folder holding `.git`, below the home folder and the filesystem root.
pub fn git_root(path: &Path, home: &Path) -> Option<PathBuf> {
    path.ancestors()
        .take_while(|folder| *folder != home && folder.parent().is_some())
        .find(|folder| folder.join(".git").exists())
        .map(Path::to_owned)
}

/// A linked worktree (git worktree, T3 Code, Claude Code `--worktree`) belongs to its main checkout.
pub fn worktree_main(root: &Path) -> Option<PathBuf> {
    let marker = root.join(".git");
    if !marker.is_file() || marker.metadata().ok()?.len() > 4096 {
        return None;
    }
    let text = std::fs::read_to_string(marker).ok()?;
    let gitdir = root
        .join(text.strip_prefix("gitdir:")?.trim())
        .canonicalize()
        .ok()?;
    let parts: Vec<_> = gitdir.components().collect();
    let at = (1..parts.len().saturating_sub(1))
        .rev()
        .find(|&i| parts[i].as_os_str() == ".git" && parts[i + 1].as_os_str() == "worktrees")?;
    let main: PathBuf = parts[..at].iter().collect();
    (main.is_dir() && main != root).then_some(main)
}

/// Whether a git folder may be added as a project without asking.
pub fn discoverable(root: &Path, home: &Path) -> bool {
    if root.parent().is_none() || home.starts_with(root) || !root.is_dir() {
        return false;
    }
    let parts = match root.strip_prefix(home) {
        Ok(inside) => {
            // Plugin managers and tool caches keep git clones in hidden folders.
            if inside
                .components()
                .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
            {
                return false;
            }
            inside
        }
        Err(_) => {
            let temporary = std::env::temp_dir();
            if root.starts_with(temporary.canonicalize().unwrap_or(temporary)) {
                return false;
            }
            root
        }
    };
    !parts
        .components()
        .any(|c| VENDORED.contains(&c.as_os_str().to_string_lossy().to_lowercase().as_str()))
}

/// Whether a path inside a project is one Tandem never reads activity from.
pub fn excluded(relative: &Path) -> bool {
    relative.components().any(|c| {
        let part = c.as_os_str().to_string_lossy().to_lowercase();
        EXCLUDED.contains(&part.as_str()) || part == ".env" || part.starts_with(".env.")
    })
}
