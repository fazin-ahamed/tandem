// SPDX-License-Identifier: AGPL-3.0-only
//! The account deletion journal (PRD A60). Each deletion is recorded outside the database before it commits, so
//! restoring an older backup deletes those accounts again instead of bringing them back. The database remembers
//! which journal it belongs to, so starting with a missing, empty or different journal fails rather than skipping
//! deletions. Keep the journal on separate storage from the database and its backups: a folder on another disk, or a
//! Cloud Storage folder (`gs://BUCKET/FOLDER`, see `gcs`).

use crate::gcs::Bucket;
use anyhow::{Context, bail};
use sqlx::PgPool;
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Written when a journal is started in a bucket. Records are named by user ID, so this name can't clash with them.
const STARTED: &str = "started";

/// An opened journal. Its records sit under `<journal id>/`, one per deleted account.
#[derive(Debug, Clone)]
pub struct Journal {
    id: Uuid,
    store: Store,
}

#[derive(Debug, Clone)]
enum Store {
    /// The folder that holds `<journal id>/<user id>` files.
    Folder(PathBuf),
    /// The Cloud Storage folder that holds `<journal id>/started` and `<journal id>/<user id>` objects.
    Bucket(Bucket),
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Runs a Cloud Storage call from code that isn't async, on its own thread and runtime. It works inside a request
/// handler and inside a single-threaded runtime, so the blocking `record` needs no async caller.
fn block_on<T: Send>(future: impl Future<Output = anyhow::Result<T>> + Send) -> io::Result<T> {
    let outcome = std::thread::scope(|scope| {
        scope
            .spawn(move || -> anyhow::Result<T> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(future)
            })
            .join()
    });
    match outcome {
        Ok(result) => result.map_err(|error| io::Error::other(format!("{error:#}"))),
        Err(_) => Err(io::Error::other("the deletion journal's thread stopped")),
    }
}

impl Store {
    /// Whether the journal `id` was started here.
    async fn has_journal(&self, id: Uuid) -> anyhow::Result<bool> {
        Ok(match self {
            Store::Folder(root) => root.join(id.to_string()).is_dir(),
            Store::Bucket(bucket) => !bucket
                .list(&format!("{id}/{STARTED}"), true)
                .await?
                .is_empty(),
        })
    }

    /// Nothing from any journal is stored here yet.
    async fn is_empty(&self) -> anyhow::Result<bool> {
        Ok(match self {
            Store::Folder(root) => fs::read_dir(root)?.next().is_none(),
            Store::Bucket(bucket) => bucket.list("", true).await?.is_empty(),
        })
    }

    /// Starts journal `id` here. The folder or marker is durable once this returns.
    async fn start(&self, id: Uuid) -> anyhow::Result<()> {
        match self {
            Store::Folder(root) => {
                fs::create_dir(root.join(id.to_string()))?;
                sync_dir(root)?;
            }
            Store::Bucket(bucket) => {
                anyhow::ensure!(
                    bucket.create(&format!("{id}/{STARTED}")).await?,
                    "the deletion journal {id} already exists"
                );
            }
        }
        Ok(())
    }

    /// The accounts recorded under journal `id`.
    async fn deleted(&self, id: Uuid) -> anyhow::Result<Vec<Uuid>> {
        let names: Vec<String> = match self {
            Store::Folder(root) => fs::read_dir(root.join(id.to_string()))?
                .map(|entry| {
                    let name = entry?.file_name();
                    name.into_string().map_err(|name| {
                        anyhow::anyhow!("unexpected file in the deletion journal: {name:?}")
                    })
                })
                .collect::<anyhow::Result<_>>()?,
            Store::Bucket(bucket) => {
                let folder = format!("{id}/");
                bucket
                    .list(&folder, false)
                    .await?
                    .into_iter()
                    .filter_map(|name| name.strip_prefix(&folder).map(str::to_owned))
                    .filter(|name| name != STARTED)
                    .collect()
            }
        };
        names
            .iter()
            .map(|name| {
                Uuid::parse_str(name)
                    .with_context(|| format!("unexpected file in the deletion journal: {name}"))
            })
            .collect()
    }
}

impl Journal {
    /// Opens the folder this database is bound to, or binds a new database to an empty folder, then deletes any
    /// account the journal lists.
    pub async fn open(db: &PgPool, folder: &Path) -> anyhow::Result<(Journal, usize)> {
        open_store(db, Store::Folder(folder.to_owned())).await
    }

    /// Opens the Cloud Storage folder with the given client settings. Tests point it at a stand-in.
    pub async fn open_bucket(db: &PgPool, bucket: Bucket) -> anyhow::Result<(Journal, usize)> {
        open_store(db, Store::Bucket(bucket)).await
    }

    /// Opens the journal at `location`: a folder, or `gs://BUCKET/FOLDER` on Cloud Storage.
    pub async fn open_location(db: &PgPool, location: &str) -> anyhow::Result<(Journal, usize)> {
        if location.starts_with("gs://") {
            Journal::open_bucket(db, Bucket::parse(location)?).await
        } else {
            Journal::open(db, Path::new(location)).await
        }
    }

    /// Durable once it returns Ok: a folder entry is synced to disk, and a Cloud Storage entry is stored. Recording
    /// the same account twice is fine.
    pub fn record(&self, user: Uuid) -> io::Result<()> {
        match &self.store {
            Store::Folder(root) => {
                let dir = root.join(self.id.to_string());
                match OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(dir.join(user.to_string()))
                {
                    Ok(file) => file.sync_all()?,
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                sync_dir(&dir)
            }
            Store::Bucket(bucket) => {
                let name = format!("{}/{user}", self.id);
                block_on(bucket.create(&name)).map(|_| ())
            }
        }
    }
}

async fn open_store(db: &PgPool, store: Store) -> anyhow::Result<(Journal, usize)> {
    if let Store::Folder(root) = &store {
        fs::create_dir_all(root).context("could not create the deletion journal folder")?;
    }
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('tandem:journal', 0))")
        .execute(&mut *tx)
        .await?;
    let bound: Option<Uuid> = sqlx::query_scalar("SELECT id FROM deletion_journal")
        .fetch_optional(&mut *tx)
        .await?;
    let id = match bound {
        Some(id) => {
            if !store.has_journal(id).await? {
                bail!(
                    "this database belongs to a different deletion journal; open its original folder or bucket"
                );
            }
            id
        }
        None => {
            if !store.is_empty().await? {
                bail!(
                    "the journal location holds a deletion journal this database doesn't know, which happens when \
                     restoring a backup older than the journal; deletions can't be replayed safely"
                );
            }
            let id = Uuid::new_v4();
            store.start(id).await?;
            sqlx::query("INSERT INTO deletion_journal (id) VALUES ($1)")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            id
        }
    };
    tx.commit().await?;
    let journal = Journal { id, store };
    let mut applied = 0;
    for user in journal.store.deleted(journal.id).await? {
        let mut tx = db.begin().await?;
        if crate::accounts::erase(&mut tx, user).await? {
            applied += 1;
        }
        tx.commit().await?;
    }
    Ok((journal, applied))
}
