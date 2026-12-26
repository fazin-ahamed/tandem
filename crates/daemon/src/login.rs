// SPDX-License-Identifier: AGPL-3.0-only
//! `tandem login`: pairs this computer through the browser. The browser opens the server's /pair page with a
//! loopback address on this computer, a random state and a PKCE challenge. The page answers with a one-time code
//! that the browser hands back to 127.0.0.1. The verifier never leaves this process, so a phishing link that gets a
//! code can't exchange it for the device key.

use crate::local::same;
use crate::store::Store;
use crate::upload;
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// How long the browser has to answer.
pub const WAIT: Duration = Duration::from_secs(600);
/// A sign-in callback is a short URL, so a longer request head is refused.
const MAX_HEAD: usize = 8 * 1024;

enum Answer {
    Code(String),
    Denied,
}

/// Pairs this computer with `server` through the browser. `show` receives the address to open, and `open_browser`
/// asks for it to be opened too. Returns where the device key was kept.
pub async fn login(
    store: &Mutex<Store>,
    server: &str,
    history: Option<upload::History>,
    wait: Duration,
    open_browser: bool,
    show: impl Fn(&str),
) -> Result<String> {
    let url = upload::origin(server)?;
    upload::preview(&upload::lock(store), &url, history)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .context("could not listen on this computer")?;
    let port = listener.local_addr()?.port();
    let state = random_text();
    let verifier = random_text();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let mut address = url::Url::parse(&format!("{url}/pair"))?;
    address
        .query_pairs_mut()
        .append_pair("port", &port.to_string())
        .append_pair("state", &state)
        .append_pair("challenge", &challenge)
        .append_pair("platform", &platform);
    show(address.as_str());
    if open_browser {
        // Nothing more to do when there's no opener: the address was shown above.
        let _ = open(address.as_str());
    }
    let (answer, mut stream) = match tokio::time::timeout(wait, accept(&listener, port, &state))
        .await
    {
        Ok(found) => found?,
        Err(_) => bail!(
            "Nothing was paired: the browser didn't answer within {} minutes. Run `tandem login` to try again.",
            wait.as_secs() / 60
        ),
    };
    // Only the one callback is answered: the listener closes here, so any later request is refused.
    drop(listener);
    let outcome = match answer {
        Answer::Denied => Err(anyhow!(
            "You chose not to pair this computer in the browser. Nothing was changed."
        )),
        Answer::Code(code) => upload::enroll(store, &url, &code, Some(&verifier), history).await,
    };
    let text = if outcome.is_ok() {
        "Paired. You can close this tab."
    } else {
        "This computer wasn't paired. Go back to the terminal to see why."
    };
    respond(&mut stream, "200 OK", text).await;
    outcome
}

/// Waits for the one callback that carries this sign-in's state. Any other request is answered and ignored, so a
/// stray request can't end the sign-in.
async fn accept(listener: &TcpListener, port: u16, state: &str) -> Result<(Answer, TcpStream)> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let Some(head) = read_head(&mut stream).await else {
            continue;
        };
        match judge(&head, port, state) {
            Some(answer) => return Ok((answer, stream)),
            None => {
                respond(
                    &mut stream,
                    "400 Bad Request",
                    "This isn't the sign-in this computer is waiting for.",
                )
                .await;
            }
        }
    }
}

/// The browser's request, when it's a GET of /callback that names this computer and this sign-in.
fn judge(head: &str, port: u16, state: &str) -> Option<Answer> {
    let mut lines = head.split("\r\n");
    let mut request = lines.next()?.split(' ');
    if request.next()? != "GET" {
        return None;
    }
    let (path, query) = request.next()?.split_once('?')?;
    if path != "/callback" {
        return None;
    }
    let headers: Vec<&str> = lines.take_while(|line| !line.is_empty()).collect();
    let host = headers.iter().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host").then(|| value.trim())
    });
    let names_us =
        host.is_some_and(|h| h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"));
    if !names_us {
        return None;
    }
    let (mut code, mut given, mut denied) = (None, None, false);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "code" => code = Some(value.into_owned()),
            "state" => given = Some(value.into_owned()),
            "error" => denied = true,
            _ => {}
        }
    }
    if !given.is_some_and(|g| same(&g, state)) {
        return None;
    }
    if denied {
        return Some(Answer::Denied);
    }
    code.filter(|c| !c.is_empty() && c.len() <= 512)
        .map(Answer::Code)
}

/// The request head, or nothing if it doesn't arrive in time or is too long.
async fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if head.len() > MAX_HEAD {
            return None;
        }
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .ok()?
            .ok()?;
        if read == 0 {
            return None;
        }
        head.extend_from_slice(&chunk[..read]);
    }
    String::from_utf8(head).ok()
}

/// A plain page with one of our own fixed sentences. Nothing the browser sent is shown.
async fn respond(stream: &mut TcpStream, status: &str, text: &str) {
    let body = format!("<!doctype html><meta charset=\"utf-8\"><title>Tandem</title><p>{text}</p>");
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(format!("{head}{body}").as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Opens the address in the default browser. The address is a single argument, never run through a shell.
fn open(address: &str) -> std::io::Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("rundll32");
        command.args(["url.dll,FileProtocolHandler", address]);
        command
    } else {
        let mut command = std::process::Command::new(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        });
        command.arg(address);
        command
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
}

/// Shows the address to open. Over SSH a browser elsewhere can't reach this computer, so that's said too.
pub fn show(address: &str) {
    if std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_TTY").is_some() {
        println!(
            "This computer is reached over SSH, so a browser elsewhere can't reach it. Use `tandem pair CODE` \
             with a code from Settings instead."
        );
    }
    println!(
        "Open this address in a browser on this computer to pair it. It opens by itself where a browser is found:\n  {address}"
    );
}

/// Whether to open the browser. TANDEM_NO_BROWSER turns that off, for tests and for machines without one.
pub fn browser_wanted() -> bool {
    std::env::var_os("TANDEM_NO_BROWSER").is_none()
}

/// Random text for a state or a verifier: 32 bytes from two version 4 UUIDs, as base64url.
pub fn random_text() -> String {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standin::Standin;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::thread::JoinHandle;

    /// A throwaway journal folder, removed when dropped. Its device key stays in the journal, never the system store.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let root = std::env::temp_dir()
                .join(format!("tandem-{name}-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(root.join("home")).unwrap();
            Folder(root)
        }

        fn store(&self) -> Arc<Mutex<Store>> {
            Arc::new(Mutex::new(
                Store::open(&self.0.join("state"), &self.0.join("home")).unwrap(),
            ))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The address the computer showed, as (port, state, challenge).
    fn parts(address: &str) -> (u16, String, String) {
        let url = url::Url::parse(address).unwrap();
        let get = |name: &str| {
            url.query_pairs()
                .find(|(k, _)| k == name)
                .unwrap()
                .1
                .into_owned()
        };
        (get("port").parse().unwrap(), get("state"), get("challenge"))
    }

    /// Acts as the browser: one request to the computer's loopback address. Returns the status line.
    fn visit(port: u16, host: &str, query: &str) -> String {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(
                format!(
                    "GET /callback?{query} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer.lines().next().unwrap_or_default().to_owned()
    }

    /// Acts as the dashboard's pairing page: asks the server for a code bound to the challenge.
    fn approve(server: &str, challenge: &str) -> String {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let body = serde_json::json!({ "label": "Laptop", "challenge": challenge }).to_string();
        let text = runtime.block_on(async {
            upload::client()
                .unwrap()
                .post(format!("{server}/api/v1/devices/browser-codes"))
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        });
        let reply: serde_json::Value = serde_json::from_str(&text).unwrap();
        reply["code"].as_str().unwrap().to_owned()
    }

    /// Runs `login` on its own thread. The address it shows comes back on the channel.
    fn start(
        store: Arc<Mutex<Store>>,
        server: String,
        wait: Duration,
    ) -> (mpsc::Receiver<String>, JoinHandle<Result<String>>) {
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(login(&store, &server, None, wait, false, move |address| {
                    let _ = tx.send(address.to_owned());
                }))
        });
        (rx, handle)
    }

    /// (server, device) as the journal remembers them.
    fn remembered(store: &Mutex<Store>) -> (Option<String>, Option<String>) {
        let store = store.lock().unwrap();
        (store.meta("server").unwrap(), store.meta("device").unwrap())
    }

    #[test]
    fn the_right_state_pairs_and_the_verifier_matches_the_challenge_shown() {
        let server = Standin::start();
        let folder = Folder::new("login-right");
        let store = folder.store();
        let (rx, handle) = start(store.clone(), server.url.clone(), Duration::from_secs(20));
        let shown = rx.recv().unwrap();
        let (port, state, challenge) = parts(&shown);
        assert!(
            server.book.lock().unwrap().requests.is_empty(),
            "nothing is sent before the browser answers"
        );
        let code = approve(&server.url, &challenge);
        let status = visit(
            port,
            &format!("127.0.0.1:{port}"),
            &format!("code={code}&state={state}"),
        );
        assert_eq!(status, "HTTP/1.1 200 OK");
        let kept = handle.join().unwrap().unwrap();
        assert!(!kept.is_empty());
        let (server_url, device) = remembered(&store);
        assert_eq!(server_url.as_deref(), Some(server.url.as_str()));
        assert!(device.is_some(), "the device is remembered");
        // The stand-in checked the verifier against the challenge shown, and accepted it.
        assert_eq!(server.book.lock().unwrap().redeemed, vec![challenge]);
        assert!(
            std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
            "the listener closes after the answer"
        );
    }

    #[test]
    fn a_wrong_state_a_wrong_host_and_a_missing_state_never_pair() {
        let server = Standin::start();
        let folder = Folder::new("login-wrong");
        let store = folder.store();
        let (rx, handle) = start(store.clone(), server.url.clone(), Duration::from_secs(20));
        let (port, state, challenge) = parts(&rx.recv().unwrap());
        let code = approve(&server.url, &challenge);
        let refused = |host: &str, query: &str| visit(port, host, query);
        assert!(
            refused(
                &format!("127.0.0.1:{port}"),
                &format!("code={code}&state=wrong")
            )
            .contains("400")
        );
        assert!(refused("evil.test", &format!("code={code}&state={state}")).contains("400"));
        assert!(refused(&format!("127.0.0.1:{port}"), &format!("code={code}")).contains("400"));
        assert!(
            server
                .book
                .lock()
                .unwrap()
                .requests
                .iter()
                .all(|r| !r.contains("/register")),
            "no exchange was attempted"
        );
        // The right callback still works after the refusals.
        let status = refused(
            &format!("localhost:{port}"),
            &format!("code={code}&state={state}"),
        );
        assert!(status.contains("200"), "{status}");
        handle.join().unwrap().unwrap();
        assert!(remembered(&store).1.is_some());
    }

    #[test]
    fn a_denial_pairs_nothing() {
        let server = Standin::start();
        let folder = Folder::new("login-deny");
        let store = folder.store();
        let (rx, handle) = start(store.clone(), server.url.clone(), Duration::from_secs(20));
        let (port, state, _) = parts(&rx.recv().unwrap());
        visit(
            port,
            &format!("127.0.0.1:{port}"),
            &format!("error=denied&state={state}"),
        );
        let error = handle.join().unwrap().unwrap_err();
        assert!(error.to_string().contains("Nothing was changed"), "{error}");
        assert_eq!(remembered(&store), (None, None));
    }

    #[test]
    fn no_answer_in_time_fails_safely() {
        let server = Standin::start();
        let folder = Folder::new("login-timeout");
        let store = folder.store();
        let (rx, handle) = start(
            store.clone(),
            server.url.clone(),
            Duration::from_millis(300),
        );
        let _ = rx.recv().unwrap();
        let error = handle.join().unwrap().unwrap_err();
        assert!(error.to_string().contains("Run `tandem login`"), "{error}");
        assert_eq!(remembered(&store), (None, None));
    }

    #[test]
    fn only_a_callback_on_this_computer_for_this_sign_in_counts() {
        let head = "GET /callback?code=c&state=s HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n";
        assert!(judge(head, 9000, "s").is_some());
        assert!(judge(&head.replace("/callback", "/other"), 9000, "s").is_none());
        assert!(judge(&head.replace("GET", "POST"), 9000, "s").is_none());
        assert!(judge(&head.replace("127.0.0.1:9000", "127.0.0.1:9001"), 9000, "s").is_none());
        assert!(judge(&head.replace("code=c&", ""), 9000, "s").is_none());
        assert!(judge(head, 9000, "other").is_none());
    }

    #[test]
    fn the_state_and_verifier_are_fresh_and_full_length() {
        let first = random_text();
        assert_eq!(first.len(), 43);
        assert_ne!(first, random_text());
    }
}
