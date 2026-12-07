// SPDX-License-Identifier: AGPL-3.0-only
//! Which project a browser's activity belongs to. Nothing the browser says about a project is trusted.
//!
//! A localhost preview belongs to the folder of the process listening on its port, and only when every listener
//! on that port is visible and they all lead to one project. A documentation or AI chat tab says nothing about a
//! project, so it is credited only when exactly one project had your own editor or typed prompt activity in the
//! last few minutes. Research is never linked to a task, so it can't qualify delegated work.

use crate::store::{Project, Store};
use rusqlite::params;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Your own editor or prompt activity must be this recent for a research tab to belong to its project.
pub const RESEARCH_WINDOW_MS: i64 = 5 * 60_000;
/// How long a port's answer is kept. Looking the process list up again is cheap, so this stays short.
const CACHE: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum Found {
    Project(Project),
    Nothing,
    /// This computer can't name the process on a port (Windows).
    Unsupported,
}

/// What the processes on a port are running in.
enum Serving {
    Folders(Vec<PathBuf>),
    /// A listener exists that we can't see, or a process can't be read. Nothing can be named.
    Ambiguous,
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Unsupported,
}

/// Answers for the last few ports asked about. A host started per message keeps nothing, so this helps only a
/// connection that stays open.
#[derive(Default)]
pub struct Cache(HashMap<u16, (Instant, Option<Project>)>);

/// The project that the process serving a localhost preview on `port` runs in.
pub fn preview(store: &Store, cache: &mut Cache, port: u16) -> Found {
    // The recorder's own port is never a project.
    if daemon_port(store) == port {
        return Found::Nothing;
    }
    if let Some((at, found)) = cache.0.get(&port) {
        if at.elapsed() < CACHE {
            return found.clone().map_or(Found::Nothing, Found::Project);
        }
    }
    let found = match serving(port) {
        Serving::Unsupported => return Found::Unsupported,
        Serving::Ambiguous => None,
        Serving::Folders(folders) => one_project(store, &folders),
    };
    cache.0.insert(port, (Instant::now(), found.clone()));
    found.map_or(Found::Nothing, Found::Project)
}

fn daemon_port(store: &Store) -> u16 {
    store
        .meta("port")
        .ok()
        .flatten()
        .and_then(|p| p.parse().ok())
        .unwrap_or(crate::local::DEFAULT_PORT)
}

/// The one project all these folders belong to. Any folder outside a project, or two projects, names none.
fn one_project(store: &Store, folders: &[PathBuf]) -> Option<Project> {
    let mut found: Option<Project> = None;
    for folder in folders {
        let (project, _) = store.locate(&folder.to_string_lossy()).ok()??;
        match &found {
            Some(known) if known.id != project.id => return None,
            _ => found = Some(project),
        }
    }
    found
}

/// The project a research tab belongs to: the only one with your own editor or typed-prompt activity in the window.
/// No such activity, or more than one project, names none.
pub fn research(store: &Store, now: i64) -> Found {
    let ids = (|| -> rusqlite::Result<Vec<String>> {
        let mut statement = store.db.prepare(
            "SELECT DISTINCT project FROM events WHERE project IS NOT NULL AND occurred_at_ms BETWEEN ?1 AND ?2
             AND ((event_type = 'human.activity.span' AND source = 'vscode') OR (event_type = 'human.prompt.submit' AND json_extract(body, '$.actor') = 'human'))",
        )?;
        let rows = statement.query_map(params![now - RESEARCH_WINDOW_MS, now], |r| r.get(0))?;
        rows.collect()
    })();
    let Ok(ids) = ids else {
        return Found::Nothing;
    };
    let [id] = ids.as_slice() else {
        return Found::Nothing;
    };
    match store.projects() {
        Ok(projects) => projects
            .into_iter()
            .find(|p| &p.id == id)
            .map_or(Found::Nothing, Found::Project),
        Err(_) => Found::Nothing,
    }
}

/// Socket inodes listening on `port` on loopback or on every address, from one `/proc/net/tcp*` table.
pub fn listening_inodes(table: &str, port: u16) -> Vec<u64> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (local, state, inode) = (fields.get(1)?, fields.get(3)?, fields.get(9)?);
            if *state != "0A" {
                return None;
            }
            let (address, hex_port) = local.rsplit_once(':')?;
            if u16::from_str_radix(hex_port, 16).ok()? != port || !serves_loopback(address) {
                return None;
            }
            inode.parse().ok()
        })
        .collect()
}

/// Whether a listener at this kernel address answers connections to `localhost`. Addresses are printed as the
/// kernel's own 32-bit words, so each is read back in native order before its bytes are taken.
fn serves_loopback(hex: &str) -> bool {
    let words: Option<Vec<[u8; 4]>> = hex
        .as_bytes()
        .chunks(8)
        .map(|c| {
            std::str::from_utf8(c)
                .ok()
                .and_then(|c| u32::from_str_radix(c, 16).ok())
                .map(u32::to_le_bytes)
        })
        .collect();
    let Some(words) = words else {
        return false;
    };
    let bytes: Vec<u8> = words.concat();
    match bytes.len() {
        4 => bytes[0] == 127 || bytes.iter().all(|b| *b == 0),
        16 => {
            let zero = |s: &[u8]| s.iter().all(|b| *b == 0);
            zero(&bytes)
                || (zero(&bytes[..15]) && bytes[15] == 1)
                || (zero(&bytes[..10])
                    && bytes[10..12] == [0xff, 0xff]
                    && (bytes[12] == 127 || zero(&bytes[12..])))
        }
        _ => false,
    }
}

/// The inode in a `socket:[N]` link.
pub fn socket_inode(link: &Path) -> Option<u64> {
    link.to_str()?
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// Process IDs that listen on `port` on loopback or every address, from `lsof -Fpn` output.
#[cfg(any(target_os = "macos", test))]
pub fn lsof_listeners(output: &str, port: u16) -> Vec<u32> {
    let mut pids = Vec::new();
    let mut current = None;
    for line in output.lines() {
        if let Some(pid) = line.strip_prefix('p') {
            current = pid.parse().ok();
        } else if let (Some(name), Some(pid)) = (line.strip_prefix('n'), current) {
            if name_serves_loopback(name, port) && !pids.contains(&pid) {
                pids.push(pid);
            }
        }
    }
    pids
}

#[cfg(any(target_os = "macos", test))]
fn name_serves_loopback(name: &str, port: u16) -> bool {
    let Some((host, text_port)) = name.rsplit_once(':') else {
        return false;
    };
    if text_port.parse::<u16>().ok() != Some(port) {
        return false;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host == "*"
        || host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
}

/// The working folder from `lsof -a -p PID -d cwd -Fn` output.
#[cfg(any(target_os = "macos", test))]
pub fn lsof_cwd(output: &str) -> Option<PathBuf> {
    output
        .lines()
        .find_map(|line| line.strip_prefix('n'))
        .filter(|path| path.starts_with('/'))
        .map(PathBuf::from)
}

#[cfg(target_os = "linux")]
fn serving(port: u16) -> Serving {
    use std::os::unix::fs::MetadataExt;
    let mut listening = BTreeSet::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Ok(text) = std::fs::read_to_string(table) {
            listening.extend(listening_inodes(&text, port));
        }
    }
    if listening.is_empty() {
        return Serving::Folders(Vec::new());
    }
    // Only this user's processes: another user's socket can't be read, so it would leave the listener unnamed.
    let me = match std::fs::metadata("/proc/self") {
        Ok(meta) => meta.uid(),
        Err(_) => return Serving::Ambiguous,
    };
    let mut seen = BTreeSet::new();
    let mut folders = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Serving::Ambiguous;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let is_process = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.parse::<u32>().is_ok());
        if !is_process || std::fs::metadata(&dir).ok().map(|m| m.uid()) != Some(me) {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(dir.join("fd")) else {
            continue;
        };
        let mut holds = false;
        for fd in fds.flatten() {
            let inode = std::fs::read_link(fd.path())
                .ok()
                .and_then(|link| socket_inode(&link));
            if let Some(inode) = inode.filter(|i| listening.contains(i)) {
                seen.insert(inode);
                holds = true;
            }
        }
        if holds {
            match std::fs::read_link(dir.join("cwd")) {
                Ok(cwd) => folders.push(cwd),
                Err(_) => return Serving::Ambiguous,
            }
        }
    }
    if seen != listening {
        return Serving::Ambiguous;
    }
    Serving::Folders(folders)
}

#[cfg(target_os = "macos")]
fn serving(port: u16) -> Serving {
    // Fixed arguments, no shell. Exit status 1 means nothing matched.
    let run = |args: &[&str]| -> Option<String> {
        let done = std::process::Command::new("/usr/sbin/lsof")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        match done.status.code() {
            Some(0) => Some(String::from_utf8_lossy(&done.stdout).into_owned()),
            Some(1) => Some(String::new()),
            _ => None,
        }
    };
    let Some(listing) = run(&["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-Fpn"]) else {
        return Serving::Unsupported;
    };
    let mut folders = Vec::new();
    for pid in lsof_listeners(&listing, port) {
        let Some(cwd) =
            run(&["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"]).and_then(|o| lsof_cwd(&o))
        else {
            return Serving::Ambiguous;
        };
        folders.push(cwd);
    }
    Serving::Folders(folders)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn serving(_port: u16) -> Serving {
    Serving::Unsupported
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::net::TcpStream;
    use uuid::Uuid;

    const TABLE: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000
   1: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12346 1 0000
   2: 0100007F:1F90 0100007F:D000 01 00000000:00000000 00:00000000 00000000  1000        0 12347 1 0000
   3: 0800A8C0:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12348 1 0000
   4: 0100007F:1F91 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12349 1 0000
   5: 00000000000000000000000001000000:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12350 1 0000
   6: 0000000000000000FFFF00000100007F:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12351 1 0000
   7: 0000000000000000FFFF0000C0A8000F:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12352 1 0000";

    #[test]
    fn only_loopback_or_wildcard_listeners_on_the_port_are_found() {
        assert_eq!(listening_inodes(TABLE, 8080), [12345, 12346, 12350, 12351]);
        assert_eq!(listening_inodes(TABLE, 8081), [12349]);
        assert!(listening_inodes(TABLE, 9).is_empty());
    }

    #[test]
    fn socket_links_and_lsof_output_are_read() {
        assert_eq!(socket_inode(Path::new("socket:[4242]")), Some(4242));
        assert_eq!(socket_inode(Path::new("/home/a/file")), None);
        let listing = "p101\nn127.0.0.1:5173\nn[::1]:5173\np202\nn*:5173\np303\nn192.168.1.4:5173\np404\nn127.0.0.1:9999\n";
        assert_eq!(lsof_listeners(listing, 5173), [101, 202]);
        assert_eq!(
            lsof_cwd("p101\nfcwd\nn/home/a/app\n").as_deref(),
            Some(Path::new("/home/a/app"))
        );
        assert_eq!(lsof_cwd("p101\nfcwd\nn\n"), None);
    }

    /// A TCP listener in a child process, so it has a working folder of its own. Run by the tests below.
    #[test]
    #[ignore = "started as a child process by the tests below"]
    fn child_listener() {
        let Ok(bind) = std::env::var("TANDEM_TEST_LISTEN") else {
            return;
        };
        let _listener = std::net::TcpListener::bind(bind).unwrap();
        std::thread::sleep(Duration::from_secs(120));
    }

    struct Child(std::process::Child);

    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Starts a listener in `folder` on `bind` (such as `127.0.0.1:9000`), and waits until it accepts connections.
    fn listen_in(folder: &Path, bind: &str) -> Child {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "attribution::tests::child_listener",
                "--ignored",
                "--test-threads=1",
            ])
            .env("TANDEM_TEST_LISTEN", bind)
            .current_dir(folder)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..400 {
            if TcpStream::connect(bind).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Child(child)
    }

    /// A throwaway home with two git projects and a folder outside any project.
    struct Home {
        folder: PathBuf,
        store: Store,
        app: PathBuf,
        other: PathBuf,
        loose: PathBuf,
    }

    impl Home {
        fn new() -> Self {
            let folder =
                std::env::temp_dir().join(format!("tandem-attr-{}", Uuid::new_v4().simple()));
            let home = folder.join("home");
            let app = home.join("app");
            let other = home.join("other");
            let loose = folder.join("loose");
            for dir in [app.join(".git"), other.join(".git"), loose.clone()] {
                std::fs::create_dir_all(dir).unwrap();
            }
            let store = Store::open(&folder.join("state"), &home).unwrap();
            Home {
                app: app.canonicalize().unwrap(),
                other: other.canonicalize().unwrap(),
                loose: loose.canonicalize().unwrap(),
                folder,
                store,
            }
        }

        fn name(&self, found: Found) -> Option<String> {
            match found {
                Found::Project(project) => Some(project.name),
                _ => None,
            }
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_preview_belongs_to_the_folder_of_the_process_listening_on_its_port() {
        let home = Home::new();
        let port = free_port();
        let _server = listen_in(&home.app, &format!("127.0.0.1:{port}"));
        let mut cache = Cache::default();
        assert_eq!(
            home.name(preview(&home.store, &mut cache, port)).as_deref(),
            Some("app")
        );
        // With no listener the same port names nothing.
        let quiet = free_port();
        assert!(matches!(
            preview(&home.store, &mut cache, quiet),
            Found::Nothing
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_listener_outside_any_project_names_nothing() {
        let home = Home::new();
        let port = free_port();
        let _server = listen_in(&home.loose, &format!("127.0.0.1:{port}"));
        assert!(matches!(
            preview(&home.store, &mut Cache::default(), port),
            Found::Nothing
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn two_listeners_in_two_projects_are_ambiguous_and_name_nothing() {
        if std::net::TcpListener::bind("[::1]:0").is_err() {
            eprintln!("no IPv6 loopback here, so the two-listener case can't be built");
            return;
        }
        let home = Home::new();
        let port = free_port();
        let _first = listen_in(&home.app, &format!("127.0.0.1:{port}"));
        let _second = listen_in(&home.other, &format!("[::1]:{port}"));
        assert!(matches!(
            preview(&home.store, &mut Cache::default(), port),
            Found::Nothing
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn two_sockets_from_one_project_are_one_project() {
        if std::net::TcpListener::bind("[::1]:0").is_err() {
            eprintln!("no IPv6 loopback here, so the two-socket case can't be built");
            return;
        }
        let home = Home::new();
        let port = free_port();
        let _first = listen_in(&home.app, &format!("127.0.0.1:{port}"));
        let _second = listen_in(&home.app, &format!("[::1]:{port}"));
        assert_eq!(
            home.name(preview(&home.store, &mut Cache::default(), port))
                .as_deref(),
            Some("app")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_recorders_own_port_is_never_a_project() {
        let home = Home::new();
        let port = free_port();
        let _server = listen_in(&home.app, &format!("127.0.0.1:{port}"));
        home.store
            .set_meta("port", Some(&port.to_string()))
            .unwrap();
        assert!(matches!(
            preview(&home.store, &mut Cache::default(), port),
            Found::Nothing
        ));
    }

    /// Activity in the last minutes for each project, as the recorder writes it.
    fn typed_in(home: &Home, project: &str, at: i64) {
        let project = home.store.add_project(&PathBuf::from(project)).unwrap();
        let mut draft = crate::store::Draft::new(
            "vscode",
            "human.activity.span",
            tandem_events::Actor::Human,
            at,
        );
        draft.duration = Some(1_000);
        draft.project = Some(&project.id);
        draft.payload = serde_json::json!({ "surface": "editor", "activity": "edit" });
        home.store.append(draft).unwrap();
    }

    #[test]
    fn research_belongs_only_to_the_one_project_typed_in_recently() {
        let home = Home::new();
        let now = 1_795_903_200_000;
        // Nothing typed: nothing to attach a research tab to.
        assert!(matches!(research(&home.store, now), Found::Nothing));
        typed_in(&home, home.app.to_str().unwrap(), now - 60_000);
        assert_eq!(
            home.name(research(&home.store, now)).as_deref(),
            Some("app")
        );
        // Typing in two projects in the window leaves the tab attached to neither.
        typed_in(&home, home.other.to_str().unwrap(), now - 30_000);
        assert!(matches!(research(&home.store, now), Found::Nothing));
        // Older than the window, the earlier typing doesn't count.
        let later = now + RESEARCH_WINDOW_MS + 60_000;
        assert!(matches!(research(&home.store, later), Found::Nothing));
    }
}
