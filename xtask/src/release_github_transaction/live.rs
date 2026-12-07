//! The live GitHub transport (ripr#1644).
//!
//! It is constructed only by [`publish_admitted`], whose caller holds the
//! admitted workflow event with this run's durable execution start
//! (ripr#1646). Every write is preceded by fresh revalidation of that
//! admission and by a fresh read that the decision core turns into exactly
//! this step; the bytes written are the captured, digest-checked custody
//! bytes, never a path, directory or rebuild.

use super::custody::{CapturedGithubBytes, from_retained};
use super::driver::{Receipt, Transport, run_under};
use super::http::{Method, send};
use super::inventory::{ReleaseState, RemoteInventory, classify};
use super::model::{GitHubReleaseTransactionRequest, Mode};
use super::observe::{GitHubRead, ProvenanceCheck, Response};
use super::origin::CapturedRetained;
use super::plan::{ProvenancePolicy, Step, VerifiedAuthorization};
use serde_json::{Value, json};

const UPLOAD_TYPE: &str = "application/octet-stream";
const JSON_TYPE: &str = "application/json";

/// The repository API the live transport reads and writes through one
/// credential. `send` is one write; `Err` means no complete HTTP answer.
pub(super) trait GitHubWrite: GitHubRead {
    fn send(
        &mut self,
        method: Method,
        url: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<Response, String>;
}

/// `gh` under the publication credential only. The control credential that
/// revalidates admission and records consumption is never used to publish.
pub(super) struct GhAs<'a> {
    token: &'a str,
}

impl GitHubWrite for GhAs<'_> {
    fn send(
        &mut self,
        method: Method,
        url: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<Response, String> {
        send(method, url, (content_type, body), self.token)
    }
}

impl GitHubRead for GhAs<'_> {
    /// Draft visibility is the publication token's: a 404 is absent only when
    /// this same token shows push permission (see `observe`).
    fn get(&mut self, path: &str, accept: &str) -> Result<Response, String> {
        super::http::get_as(path, accept, Some(self.token))
    }
}

pub(super) struct LiveTransport<'a> {
    custody: CapturedGithubBytes,
    expected_tag_object: String,
    api: &'a mut dyn GitHubWrite,
    provenance: &'a mut dyn ProvenanceCheck,
    revalidate: &'a mut dyn FnMut() -> Result<(), String>,
    /// The inventory the driver decided the pending step from.
    last: Option<RemoteInventory>,
}

impl<'a> LiveTransport<'a> {
    pub(super) fn new(
        custody: CapturedGithubBytes,
        authorization: &VerifiedAuthorization,
        api: &'a mut dyn GitHubWrite,
        provenance: &'a mut dyn ProvenanceCheck,
        revalidate: &'a mut dyn FnMut() -> Result<(), String>,
    ) -> Self {
        Self {
            custody,
            expected_tag_object: authorization.expected_tag_object.clone(),
            api,
            provenance,
            revalidate,
            last: None,
        }
    }

    /// The exact draft the last read showed. An upload never names a release
    /// on its own; it goes only to the one draft the decision core accepted.
    fn draft_id(&self, request: &GitHubReleaseTransactionRequest) -> Result<u64, String> {
        let last = self.last.as_ref().ok_or("no read precedes this upload")?;
        let classified = classify(request, &self.expected_tag_object, last);
        match (classified.release, classified.release_id) {
            (ReleaseState::ExactDraft, Some(id)) => Ok(id),
            _ => Err("the last read shows no exact draft release to upload to".into()),
        }
    }
}

fn object(response: &Response, expected: u16, what: &str) -> Result<Value, String> {
    if response.status != expected {
        return Err(format!("{what} answered HTTP {}", response.status));
    }
    serde_json::from_slice(&response.body)
        .map_err(|_error| format!("{what} answered unparseable JSON"))
}

impl Transport for LiveTransport<'_> {
    fn observe(&mut self, request: &GitHubReleaseTransactionRequest) -> RemoteInventory {
        let inventory = super::observe::observe(&mut *self.api, self.provenance, request);
        self.last = Some(inventory.clone());
        inventory
    }

    fn prepare(
        &mut self,
        request: &GitHubReleaseTransactionRequest,
        _authorization: &VerifiedAuthorization,
        step: &Step,
    ) -> Result<(), String> {
        (self.revalidate)()?;
        self.custody.require_request(request)?;
        match step {
            Step::CreateDraftRelease | Step::FinalizeRelease { .. } => Ok(()),
            Step::UploadSubject { name } => {
                self.custody.subject(name)?;
                self.draft_id(request).map(|_id| ())
            }
            Step::Complete => Err("completion is not a write".into()),
        }
    }

    fn perform(
        &mut self,
        request: &GitHubReleaseTransactionRequest,
        _authorization: &VerifiedAuthorization,
        step: &Step,
    ) -> Result<(), String> {
        let repository = &request.repository;
        match step {
            Step::Complete => Err("completion is not a write".into()),
            Step::CreateDraftRelease => {
                // A draft does not create its tag; the tag is the reserved
                // ripr#1652 object the decision core has just read.
                let body = json!({
                    "tag_name": request.tag,
                    "name": request.title,
                    "body": self.custody.body(),
                    "draft": true,
                    "prerelease": request.prerelease,
                    "generate_release_notes": false,
                    "make_latest": "false",
                });
                let url = format!("https://api.github.com/repos/{repository}/releases");
                let response =
                    self.api
                        .send(Method::Post, &url, JSON_TYPE, body.to_string().as_bytes())?;
                let created = object(&response, 201, "draft release creation")?;
                if created["draft"].as_bool() != Some(true)
                    || created["tag_name"].as_str() != Some(request.tag.as_str())
                {
                    return Err("draft release creation answered another release".into());
                }
                Ok(())
            }
            Step::UploadSubject { name } => {
                let release_id = self.draft_id(request)?;
                let bytes = self.custody.subject(name)?;
                // Subject names are validated to [A-Za-z0-9._+-]; `+` is the
                // only one a query string would read differently.
                let query_name = name.replace('+', "%2B");
                let url = format!(
                    "https://uploads.github.com/repos/{repository}/releases/{release_id}/assets?name={query_name}"
                );
                let response = self.api.send(Method::Post, &url, UPLOAD_TYPE, bytes)?;
                let uploaded = object(&response, 201, "asset upload")?;
                if uploaded["name"].as_str() != Some(name.as_str())
                    || uploaded["size"].as_u64() != Some(bytes.len() as u64)
                {
                    return Err("asset upload answered another name or size".into());
                }
                Ok(())
            }
            Step::FinalizeRelease { release_id } => {
                let body = json!({
                    "draft": false,
                    "prerelease": request.prerelease,
                    "make_latest": if request.mode == Mode::Stable { "true" } else { "false" },
                });
                let url =
                    format!("https://api.github.com/repos/{repository}/releases/{release_id}");
                let response =
                    self.api
                        .send(Method::Patch, &url, JSON_TYPE, body.to_string().as_bytes())?;
                let finalized = object(&response, 200, "release finalization")?;
                if finalized["draft"].as_bool() != Some(false)
                    || finalized["id"].as_u64() != Some(*release_id)
                {
                    return Err("release finalization answered another state".into());
                }
                Ok(())
            }
        }
    }
}

/// Drive the transaction with live GitHub I/O. The caller supplies the
/// authorization derived from its admitted packet, the captured retained
/// bytes and a revalidation that re-reads the whole admission; this function
/// re-derives the GitHub byte custody itself.
pub(crate) fn publish_admitted(
    request: &GitHubReleaseTransactionRequest,
    authorization: &VerifiedAuthorization,
    retained: &CapturedRetained<'_>,
    provenance: ProvenancePolicy,
    publication_token: &str,
    revalidate: &mut dyn FnMut() -> Result<(), String>,
) -> Result<Receipt, String> {
    if publication_token.is_empty() {
        return Err("the publication credential is empty".into());
    }
    let custody = from_retained(request, retained)?;
    let mut api = GhAs {
        token: publication_token,
    };
    let mut attestation = super::observe::GhAttestation;
    Ok(drive(
        request,
        authorization,
        custody,
        provenance,
        (&mut api, &mut attestation),
        revalidate,
    ))
}

pub(super) fn drive(
    request: &GitHubReleaseTransactionRequest,
    authorization: &VerifiedAuthorization,
    custody: CapturedGithubBytes,
    provenance: ProvenancePolicy,
    io: (&mut dyn GitHubWrite, &mut dyn ProvenanceCheck),
    revalidate: &mut dyn FnMut() -> Result<(), String>,
) -> Receipt {
    let (api, attestation) = io;
    let mut transport = LiveTransport::new(custody, authorization, api, attestation, revalidate);
    run_under(request, authorization, provenance, &mut transport)
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
