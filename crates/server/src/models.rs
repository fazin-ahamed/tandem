// SPDX-License-Identifier: AGPL-3.0-only
//! The one model release a server holds, shared by every pass.
//!
//! A refresh loads a complete bundle off to the side and swaps it in, so a pass that already holds the old
//! release finishes with it. Anything that fails to verify leaves no model, and every pass then uses the named
//! fallback. A model learned from representative data is additionally refused unless the release registry's
//! signed pointer names it: a signing key alone never puts a model in service.

use anyhow::{Context, Result, ensure};
use chrono::Utc;
use sqlx::PgPool;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tandem_manifest::TrustStore;
use tandem_manifest::sign::TrustedKey;
use tandem_research::bundle::{self, VerifiedBundle};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct Source {
    pub dir: PathBuf,
    /// A JSON array of trusted public keys.
    pub trust: PathBuf,
    /// Without this a model trained on made-up data or one person's labels is refused, so it cannot reach a real
    /// deployment by accident.
    pub allow_synthetic: bool,
    /// The members this model may serve. Empty means everyone, which a model learned from one person never may.
    pub members: Vec<Uuid>,
}

#[derive(Clone, Default)]
pub struct Models {
    current: Arc<RwLock<Option<Arc<VerifiedBundle>>>>,
    source: Option<Arc<Source>>,
}

impl Models {
    pub fn from_source(source: Source) -> Self {
        Models {
            source: Some(Arc::new(source)),
            ..Models::default()
        }
    }

    pub fn configured(&self) -> bool {
        self.source.is_some()
    }

    /// The release that may decide this member's experimental figures.
    pub fn serving(&self, member: Uuid) -> Option<Arc<VerifiedBundle>> {
        let source = self.source.as_ref()?;
        if !source.members.is_empty() && !source.members.contains(&member) {
            return None;
        }
        self.current()
    }

    /// The release to use for one whole pass. An expired one is no release.
    pub fn current(&self) -> Option<Arc<VerifiedBundle>> {
        self.current
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .filter(|bundle| !bundle.expired(Utc::now().timestamp_millis()))
    }

    fn swap(&self, next: Option<Arc<VerifiedBundle>>) {
        *self
            .current
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
    }

    /// Loads the configured bundle again, which is how rotation, revocation and a new release take effect.
    /// Returns the manifest digest now in service.
    pub async fn refresh(&self, db: &PgPool) -> Result<Option<String>> {
        let Some(source) = self.source.clone() else {
            return Ok(None);
        };
        match load(db, source).await {
            Ok(bundle) => {
                let digest = bundle.manifest_digest.clone();
                self.swap(Some(Arc::new(bundle)));
                Ok(Some(digest))
            }
            Err(error) => {
                self.swap(None);
                Err(error)
            }
        }
    }
}

/// The keys listed in a trust file.
pub fn trusted(path: &std::path::Path) -> Result<TrustStore> {
    let listed: Vec<TrustedKey> =
        serde_json::from_slice(&std::fs::read(path).context("cannot read the model trust file")?)
            .context("the model trust file is not a list of keys")?;
    Ok(TrustStore::from_keys(listed)?)
}

async fn load(db: &PgPool, source: Arc<Source>) -> Result<VerifiedBundle> {
    let allow_synthetic = source.allow_synthetic;
    let scoped = !source.members.is_empty();
    let bundle = tokio::task::spawn_blocking(move || -> Result<VerifiedBundle> {
        let store = trusted(&source.trust)?;
        bundle::load(&source.dir, &store, Utc::now().timestamp_millis())
    })
    .await??;
    ensure!(
        scoped || !bundle.personal(),
        "a model learned from one person is served only to the members named for it"
    );
    if !bundle.representative() {
        ensure!(
            allow_synthetic,
            "the model was not trained on representative data and such models are not allowed here"
        );
    } else {
        let approved = tandem_research::registry::current_pointer(db)
            .await?
            .map(|pointer| pointer.artifact_digest);
        ensure!(
            approved.as_deref() == Some(bundle.manifest_digest.as_str()),
            "the release registry does not point at this model"
        );
    }
    Ok(bundle)
}
