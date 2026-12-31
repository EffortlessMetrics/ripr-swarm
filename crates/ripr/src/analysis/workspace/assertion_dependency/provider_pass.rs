//! Completed provider verifications shared by one index build and its cache key.

use super::registry::{
    RegistryIdentity, eligible_bolero_root, eligible_json_root, eligible_proptest_root,
    verified_bolero_identity_result, verified_json_identity, verified_proptest_identity_result,
};
use super::{AnyhowIdentity, MetadataProbeFailure, eligible_manifest, verified_anyhow_identity};
use crate::analysis::facts::skipped_sources::{self, SkippedIdentity};
use crate::config::RustLanguageConfig;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

type Verification<T> = Result<Option<T>, MetadataProbeFailure>;

#[derive(Debug)]
pub(crate) enum ProviderOutcome<T> {
    Ineligible,
    Checked(Verification<T>),
}

impl<T> ProviderOutcome<T> {
    fn capture(eligible: bool, verify: impl FnOnce() -> Verification<T>) -> Self {
        if eligible {
            Self::Checked(verify())
        } else {
            Self::Ineligible
        }
    }

    pub(crate) fn result(&self) -> Result<Option<&T>, MetadataProbeFailure> {
        match self {
            Self::Ineligible => Ok(None),
            Self::Checked(result) => result.as_ref().map(Option::as_ref).map_err(|err| *err),
        }
    }

    pub(crate) fn key_input(
        &self,
        digest: impl FnOnce(&T) -> &str,
    ) -> Option<Verification<String>> {
        match self {
            Self::Ineligible => None,
            Self::Checked(_) => Some(
                self.result()
                    .map(|receipt| receipt.map(|r| digest(r).to_owned())),
            ),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ProviderPass {
    root: PathBuf,
    anyhow: OnceLock<ProviderOutcome<AnyhowIdentity>>,
    json: OnceLock<ProviderOutcome<RegistryIdentity>>,
    proptest: OnceLock<ProviderOutcome<RegistryIdentity>>,
    bolero: OnceLock<ProviderOutcome<RegistryIdentity>>,
    skipped_sources: OnceLock<SkippedIdentity>,
}

impl ProviderPass {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            ..Self::default()
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The cache-key identity of the sources discovery skips (#12256), read
    /// once per pass: every key of one run names the same reading.
    pub(crate) fn skipped_sources(&self, fallback: &RustLanguageConfig) -> &SkippedIdentity {
        self.skipped_sources
            .get_or_init(|| skipped_sources::cache_identity(&self.root, fallback))
    }

    pub(crate) fn anyhow(&self) -> &ProviderOutcome<AnyhowIdentity> {
        self.anyhow.get_or_init(|| {
            ProviderOutcome::capture(eligible_manifest(&self.root), || {
                Ok(verified_anyhow_identity(&self.root))
            })
        })
    }

    pub(crate) fn json(&self) -> &ProviderOutcome<RegistryIdentity> {
        self.json.get_or_init(|| {
            ProviderOutcome::capture(eligible_json_root(&self.root), || {
                Ok(verified_json_identity(&self.root))
            })
        })
    }

    pub(crate) fn proptest(&self) -> &ProviderOutcome<RegistryIdentity> {
        self.proptest.get_or_init(|| {
            ProviderOutcome::capture(eligible_proptest_root(&self.root), || {
                verified_proptest_identity_result(&self.root)
            })
        })
    }

    pub(crate) fn bolero(&self) -> &ProviderOutcome<RegistryIdentity> {
        self.bolero.get_or_init(|| {
            ProviderOutcome::capture(eligible_bolero_root(&self.root), || {
                verified_bolero_identity_result(&self.root)
            })
        })
    }
}
