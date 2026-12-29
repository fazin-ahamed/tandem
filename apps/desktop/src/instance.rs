// SPDX-License-Identifier: AGPL-3.0-only
//! One Tandem at a time. Starting it again only asks the one that is running to show itself. Nothing but which of
//! the two switches was given is ever passed on.

use crate::Start;
use futures_channel::mpsc::UnboundedSender;

#[cfg(target_os = "linux")]
mod system {
    use super::*;
    use zbus::{Connection, connection::Builder};

    // The names the first Tandem tray used, so an old and a new one never run side by side.
    const NAME: &str = "surf.fazin.tandem.tray.SingleInstance";
    const PATH: &str = "/surf/fazin/tandem/tray/SingleInstance";
    const INTERFACE: &str = "org.SingleInstance.DBus";

    struct Activation(UnboundedSender<Start>);

    #[zbus::interface(name = "org.SingleInstance.DBus")]
    impl Activation {
        fn execute_callback(&self, args: Vec<String>, _cwd: String) {
            let _ = self.0.unbounded_send(Start::from(args.iter()));
        }
    }

    /// Keeps the name for as long as it lives.
    pub struct Only {
        _held: Option<Connection>,
    }

    pub fn claim(start: Start, asked: UnboundedSender<Start>) -> Option<Only> {
        let claimed = Builder::session()
            .serve_at(PATH, Activation(asked))
            .name(NAME)
            .replace_existing_names(false)
            .allow_name_replacements(false)
            .build();
        match zbus::block_on(claimed) {
            Ok(held) => Some(Only { _held: Some(held) }),
            Err(zbus::Error::NameTaken) => {
                let args: Vec<&str> = start.switch().into_iter().collect();
                let told = zbus::block_on(async {
                    let bus = Connection::session().await?;
                    let body = (args, "");
                    bus.call_method(Some(NAME), PATH, Some(INTERFACE), "ExecuteCallback", &body)
                        .await
                });
                if let Err(error) = told {
                    eprintln!("tandem: Tandem is running but didn't answer: {error}");
                }
                None
            }
            // A desktop without a session bus can still run the app.
            Err(_) => Some(Only { _held: None }),
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::*;
    use std::fs::{File, TryLockError};
    use std::time::Duration;

    /// Holds the lock for as long as it lives. The system lets go of it even after a crash.
    pub struct Only {
        _held: Option<File>,
    }

    pub fn claim(start: Start, asked: UnboundedSender<Start>) -> Option<Only> {
        let free = Some(Only { _held: None });
        let Some(folder) = crate::theme::folder() else {
            return free;
        };
        let _ = std::fs::create_dir_all(&folder);
        let request = folder.join("open-request");
        let Ok(lock) = File::create(folder.join("running")) else {
            return free;
        };
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                let _ = std::fs::write(&request, start.switch().unwrap_or(""));
                return None;
            }
            Err(TryLockError::Error(_)) => return free,
        }
        let _ = std::fs::remove_file(&request);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(400));
                if let Ok(said) = std::fs::read_to_string(&request) {
                    let _ = std::fs::remove_file(&request);
                    if asked.unbounded_send(Start::from([said].iter())).is_err() {
                        return;
                    }
                }
            }
        });
        Some(Only { _held: Some(lock) })
    }
}

pub use system::claim;
