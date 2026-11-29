//! An in-memory remote for rehearsing the transaction without GitHub (ripr#1644).
//!
//! It models the objects the transaction writes and refuses, as GitHub would
//! not, any write that would replace or duplicate one. A fault makes one
//! class of write or read misbehave so the driver's stop can be rehearsed.

use super::driver::Transport;
use super::inventory::{
    AttestationObservation, AttestationState, BytesObservation, ReleasesObservation, RemoteAsset,
    RemoteInventory, RemoteRelease, TagObservation,
};
use super::model::GitHubReleaseTransactionRequest;
use super::plan::{Step, VerifiedAuthorization};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fault {
    None,
    /// An upload stores bytes other than the subject's.
    UploadCorrupts,
    /// Creating the draft succeeds remotely but reports failure.
    WriteErrorAfterApply,
    /// Creating the tag reports success but nothing is written.
    WriteLost,
    /// No subject has verifiable provenance.
    NoProvenance,
    /// Every read after the first write fails.
    ReadsFailAfterWrite,
}

impl Fault {
    pub(crate) fn parse(name: &str) -> Result<Self, String> {
        serde_json::from_value(serde_json::Value::String(name.to_string()))
            .map_err(|_error| format!("unknown fault `{name}`"))
    }
}

struct SimulatedAsset {
    id: u64,
    name: String,
    size: u64,
    sha256: String,
}

struct SimulatedRelease {
    id: u64,
    draft: bool,
    assets: Vec<SimulatedAsset>,
}

pub(crate) struct SimulatedRemote {
    fault: Fault,
    /// Id of the tag object, once the tag exists.
    tag_object: Option<String>,
    release: Option<SimulatedRelease>,
    writes: usize,
}

impl SimulatedRemote {
    pub(crate) fn new(fault: Fault) -> Self {
        Self {
            fault,
            tag_object: None,
            release: None,
            writes: 0,
        }
    }

    /// Start from a transaction interrupted after the tag, the draft and the
    /// first `uploaded` subjects.
    pub(crate) fn interrupted(
        request: &GitHubReleaseTransactionRequest,
        authorization: &VerifiedAuthorization,
        uploaded: usize,
    ) -> Result<Self, String> {
        if uploaded > request.subjects.len() {
            return Err(format!(
                "cannot resume after {uploaded} uploads: the request has {}",
                request.subjects.len()
            ));
        }
        let mut remote = Self::new(Fault::None);
        remote.tag_object = Some(authorization.expected_tag_object.clone());
        remote.release = Some(SimulatedRelease {
            id: 1,
            draft: true,
            assets: Vec::new(),
        });
        for subject in request.subjects.iter().take(uploaded) {
            remote.store(&subject.name, subject.size, &subject.sha256);
        }
        Ok(remote)
    }

    pub(crate) fn is_public(&self) -> bool {
        self.release.as_ref().is_some_and(|release| !release.draft)
    }

    fn store(&mut self, name: &str, size: u64, sha256: &str) {
        if let Some(release) = &mut self.release {
            let id = 100 + release.assets.len() as u64;
            release.assets.push(SimulatedAsset {
                id,
                name: name.to_string(),
                size,
                sha256: sha256.to_string(),
            });
        }
    }
}

impl Transport for SimulatedRemote {
    fn observe(&mut self, request: &GitHubReleaseTransactionRequest) -> RemoteInventory {
        if self.fault == Fault::ReadsFailAfterWrite && self.writes > 0 {
            let reason = "simulated read failure".to_string();
            return RemoteInventory {
                repository: request.repository.clone(),
                tag_name: request.tag.clone(),
                provenance: request.provenance.clone(),
                tag: TagObservation::Unavailable {
                    reason: reason.clone(),
                },
                releases: ReleasesObservation::Unavailable { reason },
                attestations: Vec::new(),
            };
        }
        let tag = match &self.tag_object {
            Some(object_sha) => TagObservation::Present {
                object_sha: object_sha.clone(),
                peeled_sha: request.candidate_sha.clone(),
                annotated: true,
            },
            None => TagObservation::Absent,
        };
        let releases = self.release.iter().map(|release| RemoteRelease {
            id: release.id,
            tag: request.tag.clone(),
            draft: release.draft,
            prerelease: request.prerelease,
            title: request.title.clone(),
            body_sha256: request.body_sha256.clone(),
            assets: release
                .assets
                .iter()
                .map(|asset| RemoteAsset {
                    id: asset.id,
                    name: asset.name.clone(),
                    size: asset.size,
                    bytes: BytesObservation::Downloaded {
                        sha256: asset.sha256.clone(),
                    },
                })
                .collect(),
        });
        let provenance = match self.fault {
            Fault::NoProvenance => AttestationState::Missing,
            _ => AttestationState::Verified,
        };
        RemoteInventory {
            repository: request.repository.clone(),
            tag_name: request.tag.clone(),
            provenance: request.provenance.clone(),
            tag,
            releases: ReleasesObservation::Listed {
                releases: releases.collect(),
            },
            attestations: request
                .subjects
                .iter()
                .map(|subject| AttestationObservation {
                    subject: subject.name.clone(),
                    state: provenance,
                })
                .collect(),
        }
    }

    fn perform(
        &mut self,
        request: &GitHubReleaseTransactionRequest,
        authorization: &VerifiedAuthorization,
        step: &Step,
    ) -> Result<(), String> {
        self.writes += 1;
        match step {
            Step::Complete => Err("completion is not a write".to_string()),
            Step::CreateTag => {
                if self.tag_object.is_some() {
                    return Err("refused: the tag already exists".to_string());
                }
                if self.fault != Fault::WriteLost {
                    self.tag_object = Some(authorization.expected_tag_object.clone());
                }
                Ok(())
            }
            Step::CreateDraftRelease => {
                if self.release.is_some() {
                    return Err("refused: a release already exists for the tag".to_string());
                }
                self.release = Some(SimulatedRelease {
                    id: 1,
                    draft: true,
                    assets: Vec::new(),
                });
                match self.fault {
                    Fault::WriteErrorAfterApply => Err("simulated: connection reset".to_string()),
                    _ => Ok(()),
                }
            }
            Step::UploadSubject { name } => {
                let Some(subject) = request.subjects.iter().find(|s| s.name == *name) else {
                    return Err(format!("refused: `{name}` is not an expected subject"));
                };
                let Some(release) = &self.release else {
                    return Err("refused: there is no release to upload to".to_string());
                };
                if !release.draft {
                    return Err("refused: the release is already public".to_string());
                }
                if release
                    .assets
                    .iter()
                    .any(|asset| asset.name.eq_ignore_ascii_case(name))
                {
                    return Err(format!(
                        "refused: `{name}` already exists and is never replaced"
                    ));
                }
                let sha256 = match self.fault {
                    Fault::UploadCorrupts => "0".repeat(64),
                    _ => subject.sha256.clone(),
                };
                self.store(name, subject.size, &sha256);
                Ok(())
            }
            Step::FinalizeRelease { release_id } => match &mut self.release {
                Some(release) if release.id == *release_id && release.draft => {
                    release.draft = false;
                    Ok(())
                }
                _ => Err("refused: no draft release with that id".to_string()),
            },
        }
    }
}
