// SPDX-License-Identifier: AGPL-3.0-only
//! The account deletion journal (PRD A60). Each deletion is recorded outside the database before it commits, so
//! restoring an older backup deletes those accounts again instead of bringing them back. The database remembers
//! which journal it belongs to, so starting with a missing, empty or different journal fails rather than skipping
//! deletions. Keep the folder on separate storage from the database and its backups.

use anyhow::{Context, bail};
use sqlx::PgPool;
use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// An opened journal: `<folder>/<journal id>/<user id>` files.
#[derive(Debug, Clone)]
pub struct Journal(PathBuf);

fn sync_dir(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
}

impl Journal {
    /// Opens the folder this database is bound to, or binds a new database to an empty folder, then deletes any
    /// account the journal lists.
    pub async fn open(db: &PgPool, folder: &Path) -> anyhow::Result<(Journal, usize)> {
        fs::create_dir_all(folder).context("could not create the deletion journal folder")?;
        let mut tx = db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('tandem:journal', 0))")
            .execute(&mut *tx)
            .await?;
        let bound: Option<Uuid> = sqlx::query_scalar("SELECT id FROM deletion_journal")
            .fetch_optional(&mut *tx)
            .await?;
        let path = match bound {
            Some(id) => {
                let path = folder.join(id.to_string());
                if !path.is_dir() {
                    bail!(
                        "this database belongs to a different deletion journal; mount its original folder"
                    );
                }
                path
            }
            None => {
                if fs::read_dir(folder)?.next().is_some() {
                    bail!(
                        "the folder holds a deletion journal this database doesn't know, which happens when restoring \
                         a backup older than the journal; deletions can't be replayed safely"
                    );
                }
                let id = Uuid::new_v4();
                let path = folder.join(id.to_string());
                fs::create_dir(&path)?;
                sync_dir(folder)?;
                sqlx::query("INSERT INTO deletion_journal (id) VALUES ($1)")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                path
            }
        };
        tx.commit().await?;
        let journal = Journal(path);
        let mut applied = 0;
        for user in journal.deleted()? {
            let mut tx = db.begin().await?;
            if crate::accounts::erase(&mut tx, user).await? {
                applied += 1;
            }
            tx.commit().await?;
        }
        Ok((journal, applied))
    }

    /// Durable once it returns. Recording the same account twice is fine.
    pub fn record(&self, user: Uuid) -> std::io::Result<()> {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.0.join(user.to_string()))
        {
            Ok(file) => file.sync_all()?,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        sync_dir(&self.0)
    }

    fn deleted(&self) -> anyhow::Result<Vec<Uuid>> {
        fs::read_dir(&self.0)?
            .map(|entry| {
                let name = entry?.file_name();
                name.to_str()
                    .and_then(|n| Uuid::parse_str(n).ok())
                    .with_context(|| format!("unexpected file in the deletion journal: {name:?}"))
            })
            .collect()
    }
}
