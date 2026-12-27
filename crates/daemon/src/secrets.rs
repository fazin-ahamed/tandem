// SPDX-License-Identifier: AGPL-3.0-only
//! Where the device key lives. The system credential store holds it when this computer has one: Windows Credential
//! Manager, the macOS Keychain, or the Secret Service on Linux. Elsewhere, and for any journal that isn't the
//! default one, it stays in the journal's private table.
//!
//! Tests and manual runs must never reach the real store: `choose` turns it off whenever `TANDEM_HOME` is set, when
//! the journal isn't the default one, or with `TANDEM_KEYRING=off`.

use crate::store::Store;
use anyhow::{Result, anyhow, bail};
use std::path::Path;

/// The name the entries are filed under in the system store.
const SERVICE: &str = "tandem-recorder";

/// A system credential store. Each key is named by its device ID.
pub trait Keep: Send {
    fn name(&self) -> &'static str;
    fn load(&self, device: &str) -> Result<Option<String>, String>;
    fn save(&self, device: &str, key: &str) -> Result<(), String>;
    fn remove(&self, device: &str) -> Result<(), String>;
}

/// Whether this journal may use the system store, and if not, why.
pub enum Keeping {
    Ready(Box<dyn Keep>),
    Off(&'static str),
}

/// The system store applies only to the default journal of a real user.
pub fn choose(state: &Path, home: &Path) -> Keeping {
    let default = crate::data_folder(home).join("state");
    let off = std::env::var_os("TANDEM_KEYRING").is_some_and(|v| v == "off");
    match allowed(
        std::env::var_os("TANDEM_HOME").is_some(),
        off,
        state == default,
    ) {
        Ok(()) => Keeping::Ready(Box::new(System)),
        Err(why) => Keeping::Off(why),
    }
}

/// The rule behind `choose`, without reading the environment.
fn allowed(home_set: bool, switched_off: bool, default_journal: bool) -> Result<(), &'static str> {
    if home_set {
        Err("TANDEM_HOME is set")
    } else if switched_off {
        Err("TANDEM_KEYRING=off")
    } else if !default_journal {
        Err("this journal is not the default one")
    } else {
        Ok(())
    }
}

/// The key for this journal's device. A key found in the journal moves to the system store on the way.
pub fn load(store: &Store) -> Result<Option<String>> {
    let journal = store.meta("token")?;
    let (Keeping::Ready(keep), Some(device)) = (&store.keep, store.meta("device")?) else {
        return Ok(journal);
    };
    // Uploads ask every few seconds. The system store is asked once per run, so a locked one isn't asked repeatedly.
    if journal.is_none() {
        if let Some((owner, key)) = store.key.borrow().as_ref() {
            if *owner == device {
                return Ok(Some(key.clone()));
            }
        }
    }
    match keep.load(&device) {
        Ok(Some(key)) => {
            if journal.is_some() {
                drop_from_journal(store)?;
            }
            store.key.replace(Some((device, key.clone())));
            Ok(Some(key))
        }
        Ok(None) => match journal {
            Some(key) => {
                if keep.save(&device, &key).is_ok() {
                    drop_from_journal(store)?;
                }
                Ok(Some(key))
            }
            None => Ok(None),
        },
        // Keep it where it is until the system store answers again.
        Err(why) => match journal {
            Some(key) => Ok(Some(key)),
            None => bail!("the {} is unavailable ({why})", keep.name()),
        },
    }
}

/// Keeps a new key. Returns where it went, in words for the person.
pub fn save(store: &Store, device: &str, key: &str) -> Result<String> {
    store.key.replace(None);
    match &store.keep {
        Keeping::Ready(keep) => match keep.save(device, key) {
            Ok(()) => {
                drop_from_journal(store)?;
                Ok(keep.name().to_owned())
            }
            Err(why) => {
                store.set_meta("token", Some(key))?;
                Ok(format!(
                    "the journal, because the {} did not answer ({why})",
                    keep.name()
                ))
            }
        },
        Keeping::Off(why) => {
            store.set_meta("token", Some(key))?;
            Ok(format!("the journal ({why})"))
        }
    }
}

/// Removes this device's key from wherever it is. A key that couldn't be removed from the system store is an error.
pub fn erase(store: &Store, device: Option<&str>) -> Result<()> {
    store.key.replace(None);
    drop_from_journal(store)?;
    if let (Keeping::Ready(keep), Some(device)) = (&store.keep, device) {
        keep.remove(device)
            .map_err(|why| anyhow!("could not remove the key from the {}: {why}", keep.name()))?;
    }
    Ok(())
}

/// Removes one device's key from the system store, for a device that was replaced.
pub fn remove_from_system(store: &Store, device: &str) -> Result<()> {
    if let Keeping::Ready(keep) = &store.keep {
        keep.remove(device).map_err(|why| {
            anyhow!(
                "could not remove the old key from the {}: {why}",
                keep.name()
            )
        })?;
    }
    Ok(())
}

/// For `tandem doctor`: where the key is kept.
pub fn describe(store: &Store) -> String {
    let journal = store.meta("token").ok().flatten().is_some();
    let device = store.meta("device").ok().flatten();
    if device.is_none() && !journal {
        return "not stored (this computer isn't paired)".into();
    }
    match &store.keep {
        Keeping::Off(why) => format!("in the journal ({why})"),
        Keeping::Ready(keep) if journal => format!(
            "in the journal: the {} was unavailable when it was saved",
            keep.name()
        ),
        Keeping::Ready(keep) => match device {
            None => "missing: pair this computer again".into(),
            Some(device) => match keep.load(&device) {
                Ok(Some(_)) => format!("in the {}", keep.name()),
                Ok(None) => "missing from the system store: pair this computer again".into(),
                Err(why) => format!("the {} is unavailable: {why}", keep.name()),
            },
        },
    }
}

/// The journal's own copy goes once the key is safe elsewhere, and its freed pages are cleared out of the file.
fn drop_from_journal(store: &Store) -> Result<()> {
    if store.meta("token")?.is_some() {
        store.set_meta("token", None)?;
        // Enrollment compacts after its credential and account transaction commits.
        if store.db.is_autocommit() {
            compact(store)?;
        }
    }
    Ok(())
}
pub fn compact(store: &Store) -> Result<()> {
    store
        .db
        .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
    Ok(())
}

/// The operating system's store.
struct System;

// Keep the service and username identical across upgrades. Opening a journal
// alone must not connect to the desktop credential store.
fn system_entry(device: &str) -> Result<keyring_core::Entry, String> {
    use std::sync::{Arc, LazyLock};
    static STORE: LazyLock<keyring_core::Result<Arc<keyring_core::CredentialStore>>> =
        LazyLock::new(|| {
            #[cfg(target_os = "macos")]
            use apple_native_keyring_store::keychain::Store;
            #[cfg(windows)]
            use windows_native_keyring_store::Store;
            #[cfg(all(
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ))]
            use zbus_secret_service_keyring_store::Store;
            Ok(Store::new()?)
        });
    let store = STORE.as_ref().map_err(|e| e.to_string())?;
    keyring_core::Entry::new_in_store(store, SERVICE, device).map_err(|e| e.to_string())
}

impl Keep for System {
    fn name(&self) -> &'static str {
        if cfg!(windows) {
            "Windows Credential Manager"
        } else if cfg!(target_os = "macos") {
            "macOS Keychain"
        } else {
            "Secret Service keyring"
        }
    }

    fn load(&self, device: &str) -> Result<Option<String>, String> {
        let entry = system_entry(device)?;
        match entry.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(why) => Err(why.to_string()),
        }
    }

    fn save(&self, device: &str, key: &str) -> Result<(), String> {
        let entry = system_entry(device)?;
        entry.set_password(key).map_err(|e| e.to_string())
    }

    fn remove(&self, device: &str) -> Result<(), String> {
        let entry = system_entry(device)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(why) => Err(why.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// An in-memory stand-in for the system store, shared so a test can look inside.
    #[derive(Clone, Default)]
    struct Memory {
        keys: Arc<Mutex<HashMap<String, String>>>,
        down: Arc<Mutex<bool>>,
    }

    impl Keep for Memory {
        fn name(&self) -> &'static str {
            "fake store"
        }
        fn load(&self, device: &str) -> Result<Option<String>, String> {
            if *self.down.lock().unwrap() {
                return Err("locked".into());
            }
            Ok(self.keys.lock().unwrap().get(device).cloned())
        }
        fn save(&self, device: &str, key: &str) -> Result<(), String> {
            if *self.down.lock().unwrap() {
                return Err("locked".into());
            }
            self.keys.lock().unwrap().insert(device.into(), key.into());
            Ok(())
        }
        fn remove(&self, device: &str) -> Result<(), String> {
            if *self.down.lock().unwrap() {
                return Err("locked".into());
            }
            self.keys.lock().unwrap().remove(device);
            Ok(())
        }
    }

    fn store_with(keep: Keeping) -> (Store, std::path::PathBuf) {
        let root =
            std::env::temp_dir().join(format!("tandem-keys-{}", uuid::Uuid::new_v4().simple()));
        let mut store = Store::open(&root.join("state"), &root.join("home")).unwrap();
        store.keep = keep;
        store.set_meta("device", Some("device-1")).unwrap();
        (store, root)
    }

    #[test]
    fn a_throwaway_home_never_reaches_the_system_store() {
        assert_eq!(allowed(true, false, true), Err("TANDEM_HOME is set"));
        assert_eq!(allowed(false, true, true), Err("TANDEM_KEYRING=off"));
        assert!(allowed(false, false, false).is_err());
        assert!(allowed(false, false, true).is_ok());
    }

    #[test]
    fn a_key_goes_to_the_system_store_and_leaves_no_copy_in_the_journal() {
        let fake = Memory::default();
        let (store, root) = store_with(Keeping::Ready(Box::new(fake.clone())));
        assert_eq!(save(&store, "device-1", "KEY").unwrap(), "fake store");
        assert_eq!(store.meta("token").unwrap(), None);
        assert_eq!(load(&store).unwrap().as_deref(), Some("KEY"));
        erase(&store, Some("device-1")).unwrap();
        assert_eq!(load(&store).unwrap(), None);
        assert!(fake.keys.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_journal_copy_moves_across_and_survives_a_locked_store() {
        let fake = Memory::default();
        let (store, root) = store_with(Keeping::Ready(Box::new(fake.clone())));
        // A key saved while no system store answered.
        *fake.down.lock().unwrap() = true;
        assert!(
            save(&store, "device-1", "OLD")
                .unwrap()
                .starts_with("the journal")
        );
        assert_eq!(load(&store).unwrap().as_deref(), Some("OLD"));
        assert!(describe(&store).contains("unavailable when it was saved"));
        // Once the store answers, the copy moves.
        *fake.down.lock().unwrap() = false;
        assert_eq!(load(&store).unwrap().as_deref(), Some("OLD"));
        assert_eq!(store.meta("token").unwrap(), None);
        assert_eq!(
            fake.keys
                .lock()
                .unwrap()
                .get("device-1")
                .map(String::as_str),
            Some("OLD")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_system_store_is_asked_once_and_again_after_the_key_changes() {
        let fake = Memory::default();
        let (store, root) = store_with(Keeping::Ready(Box::new(fake.clone())));
        save(&store, "device-1", "KEY").unwrap();
        assert_eq!(load(&store).unwrap().as_deref(), Some("KEY"));
        // Locked now: an upload still has the key without asking again.
        *fake.down.lock().unwrap() = true;
        assert_eq!(load(&store).unwrap().as_deref(), Some("KEY"));
        *fake.down.lock().unwrap() = false;
        save(&store, "device-1", "NEW").unwrap();
        assert_eq!(load(&store).unwrap().as_deref(), Some("NEW"));
        erase(&store, Some("device-1")).unwrap();
        assert_eq!(load(&store).unwrap(), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn with_no_system_store_the_key_stays_in_the_journal() {
        let (store, root) = store_with(Keeping::Off("TANDEM_HOME is set"));
        save(&store, "device-1", "KEY").unwrap();
        assert_eq!(store.meta("token").unwrap().as_deref(), Some("KEY"));
        assert_eq!(load(&store).unwrap().as_deref(), Some("KEY"));
        assert_eq!(describe(&store), "in the journal (TANDEM_HOME is set)");
        erase(&store, Some("device-1")).unwrap();
        assert_eq!(store.meta("token").unwrap(), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_removal_is_reported_not_hidden() {
        let fake = Memory::default();
        let (store, root) = store_with(Keeping::Ready(Box::new(fake.clone())));
        save(&store, "device-1", "KEY").unwrap();
        *fake.down.lock().unwrap() = true;
        // Journal copy cleared; the system store error is returned.
        assert!(erase(&store, Some("device-1")).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_journal_without_a_key_has_none() {
        let (store, root) = store_with(Keeping::Off("x"));
        assert_eq!(load(&store).unwrap(), None);
        let _ = std::fs::remove_dir_all(root);
    }
}
