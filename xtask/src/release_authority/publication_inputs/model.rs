//! One wire owner for the authenticated publication-input projection.
//!
//! These are input data, not live authorization. Only the enclosing verified
//! value can expose them as members of an authorizer-approved ship packet.

use serde::{Deserialize, Serialize};

use crate::release_crates_io_transaction::PackageNode;
use crate::release_github_transaction::model::ExpectedSubject;

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Projection {
    pub(super) schema: String,
    pub(super) repository: RepositoryIdentity,
    pub(super) product_version: String,
    pub(super) source: SourceIdentity,
    pub(super) decision: String,
    pub(super) retained_catalog_sha256: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub(super) github: Option<GithubSelection>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub(super) crates_io: Option<CratesSelection>,
    pub(super) signed_provenance: SelectedPolicy,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct RepositoryIdentity {
    pub(super) id: u64,
    pub(super) name: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceIdentity {
    pub(super) commit: String,
    pub(super) tree: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct GithubSelection {
    pub(super) body_sha256: String,
    pub(super) subject_inventory_sha256: String,
    pub(super) subjects: Vec<ExpectedSubject>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct CratesSelection {
    pub(super) package_set_sha256: String,
    pub(super) packages: Vec<PackageNode>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "disposition", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum SelectedPolicy {
    Required {},
    NotApplicableWithReason {
        reason: String,
        nonclaim: String,
        accepted_scope: AcceptedScope,
    },
}

/// A borrowed result of the live ship-input join, never a waiver flag.
#[derive(Serialize)]
#[serde(tag = "disposition", rename_all = "snake_case")]
pub(crate) enum ProvenanceDisposition<'a> {
    Required,
    NotClaimedBySelectedPolicy {
        reason: &'a str,
        nonclaim: &'a str,
        accepted_scope: &'a AcceptedScope,
    },
}

/// The exact content-bound selection reference. Its prose is not parsed to
/// infer a permission; the live authorization approves the explicit policy.
#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct AcceptedScope {
    kind: String,
    repository: String,
    commit: String,
    path: String,
    sha256: String,
    section: String,
}

impl AcceptedScope {
    pub(crate) fn kind(&self) -> &str {
        &self.kind
    }

    pub(crate) fn repository(&self) -> &str {
        &self.repository
    }

    pub(crate) fn commit(&self) -> &str {
        &self.commit
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }

    pub(crate) fn section(&self) -> &str {
        &self.section
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    pub(super) schema: String,
    pub(super) members: Vec<RetainedMember>,
}

/// Catalog roles do not grant a publication operation. In particular retained
/// controls participate in complete byte custody and are never upload inputs.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RetainedRole {
    ReleaseBody,
    PublicSubject,
    PackageArchive,
    RetainedControl,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatalogChannel {
    Github,
    CratesIo,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetainedMember {
    name: String,
    role: RetainedRole,
    channel: CatalogChannel,
    size: u64,
    sha256: String,
    source: RetainedSource,
}

impl RetainedMember {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn role(&self) -> RetainedRole {
        self.role
    }

    pub(crate) fn channel(&self) -> CatalogChannel {
        self.channel
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }

    pub(crate) fn source(&self) -> &RetainedSource {
        &self.source
    }
}

/// Authenticated locators, awaiting the transport owner's independent byte
/// capture. Artifact creation attempt is deliberately not a field: the API
/// does not supply that binding, and a separate attempt GET cannot prove it.
#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum RetainedSource {
    GitBlob {
        repository: String,
        repository_id: u64,
        commit: String,
        path: String,
        blob: String,
    },
    GithubActionsArtifact {
        repository: String,
        repository_id: u64,
        run_id: u64,
        artifact_id: u64,
        head_sha: String,
        artifact_sha256: String,
        member: String,
    },
}
