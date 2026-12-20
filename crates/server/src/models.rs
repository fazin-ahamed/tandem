// SPDX-License-Identifier: AGPL-3.0-only
//! Verified releases shared by reconciliation passes.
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
use tandem_research::bundle::{self, Mode, VerifiedBundle};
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

#[derive(Clone)]
pub(crate) struct Releases {
    pub primary: Arc<VerifiedBundle>,
    pub agent_only: Option<Arc<VerifiedBundle>>,
}

#[derive(Clone, Default)]
pub struct Models {
    current: Arc<RwLock<Option<Releases>>>,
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
        Some(self.releases(member)?.primary)
    }

    pub(crate) fn releases(&self, member: Uuid) -> Option<Releases> {
        let source = self.source.as_ref()?;
        if !source.members.is_empty() && !source.members.contains(&member) {
            return None;
        }
        self.active()
    }

    /// The release to use for one whole pass. An expired one is no release.
    pub fn current(&self) -> Option<Arc<VerifiedBundle>> {
        Some(self.active()?.primary)
    }

    fn active(&self) -> Option<Releases> {
        let now = Utc::now().timestamp_millis();
        let mut releases = self
            .current
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .filter(|r| !r.primary.expired(now))?;
        releases.agent_only = releases.agent_only.filter(|b| !b.expired(now));
        Some(releases)
    }

    fn swap(&self, next: Option<Releases>) {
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
                let digest = bundle.primary.manifest_digest.clone();
                if let Some(agent) = &bundle.agent_only
                    && self
                        .active()
                        .and_then(|r| r.agent_only)
                        .is_none_or(|old| old.manifest_digest != agent.manifest_digest)
                {
                    tracing::info!(digest = %agent.manifest_digest, "agent-only shadow model loaded");
                }
                self.swap(Some(bundle));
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

async fn load(db: &PgPool, source: Arc<Source>) -> Result<Releases> {
    let allow_synthetic = source.allow_synthetic;
    let scoped = !source.members.is_empty();
    let (bundle, agent_only) = tokio::task::spawn_blocking(move || -> Result<_> {
        let store = trusted(&source.trust)?;
        let now = Utc::now().timestamp_millis();
        let primary = bundle::load(&source.dir, &store, now)?;
        let path = source.dir.with_file_name("agent-only");
        let agent = if allow_synthetic
            && primary.synthetic()
            && primary.allows(Mode::Strict)
            && path.is_dir()
        {
            match bundle::load(&path, &store, now) {
                Ok(b) if b.synthetic() && b.policy.modes == [Mode::Strict] => Some(Arc::new(b)),
                _ => {
                    tracing::warn!("agent-only shadow model failed verification or policy check");
                    None
                }
            }
        } else {
            None
        };
        Ok((primary, agent))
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
    Ok(Releases {
        primary: Arc::new(bundle),
        agent_only,
    })
}
