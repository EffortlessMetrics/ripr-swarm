//! The live transport against a stateful in-process GitHub. The real
//! observer, decision core, driver and byte custody run unchanged; only the
//! HTTP exchange and the admission revalidation are substituted.

use super::*;
use crate::blind_journey::sha256_hex;
use crate::release_github_transaction::custody::tests::{BODY, named_bytes, request};
use crate::release_github_transaction::driver::Outcome;
use crate::release_github_transaction::inventory::AttestationState;
use crate::release_github_transaction::model::ExpectedSubject;
use crate::release_github_transaction::plan::AuthorizedSubject;
use std::cell::Cell;

const TAG_OBJECT: &str = "3333333333333333333333333333333333333333";

struct Asset {
    id: u64,
    name: String,
    bytes: Vec<u8>,
}

struct Release {
    id: u64,
    tag: String,
    draft: bool,
    prerelease: bool,
    title: String,
    body: String,
    assets: Vec<Asset>,
}

/// One repository's tag and releases. Writes change state exactly as GitHub
/// would; a fault can drop the answer after the change or refuse it.
struct FakeGitHub {
    repository: String,
    tag: Option<(String, String)>,
    releases: Vec<Release>,
    next_id: u64,
    writes: Vec<String>,
    /// Apply the write with this index, then answer nothing.
    lose_answer_of: Option<usize>,
    /// Answer the creation as if GitHub had made a release for another tag.
    answer_other_tag: bool,
    /// Give no answer for the release listing after this many writes.
    listing_fails_after: Option<usize>,
}

impl FakeGitHub {
    fn reserved(request: &GitHubReleaseTransactionRequest) -> Self {
        Self {
            repository: request.repository.clone(),
            tag: Some((TAG_OBJECT.to_string(), request.candidate_sha.clone())),
            releases: Vec::new(),
            next_id: 7,
            writes: Vec::new(),
            lose_answer_of: None,
            answer_other_tag: false,
            listing_fails_after: None,
        }
    }

    fn json(status: u16, value: &Value) -> Result<Response, String> {
        Ok(Response {
            status,
            body: value.to_string().into_bytes(),
        })
    }

    fn release_json(release: &Release) -> Value {
        json!({"id": release.id, "tag_name": release.tag, "draft": release.draft,
               "prerelease": release.prerelease, "name": release.title, "body": release.body})
    }

    fn apply(&mut self, method: Method, url: &str, body: &[u8]) -> Result<Response, String> {
        let api = format!("https://api.github.com/repos/{}/releases", self.repository);
        let uploads = format!(
            "https://uploads.github.com/repos/{}/releases/",
            self.repository
        );
        if method == Method::Post && url == api {
            let created: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
            let id = self.next_id;
            self.next_id += 1;
            let release = Release {
                id,
                tag: created["tag_name"].as_str().unwrap_or_default().to_string(),
                draft: created["draft"].as_bool().unwrap_or(false),
                prerelease: created["prerelease"].as_bool().unwrap_or(false),
                title: created["name"].as_str().unwrap_or_default().to_string(),
                body: created["body"].as_str().unwrap_or_default().to_string(),
                assets: Vec::new(),
            };
            let mut answer = Self::release_json(&release);
            if self.answer_other_tag {
                answer["tag_name"] = json!("v9.9.9");
            }
            self.releases.push(release);
            return Self::json(201, &answer);
        }
        if let Some(rest) = url.strip_prefix(&uploads) {
            let (id, name) = rest.split_once("/assets?name=").ok_or("upload URL shape")?;
            let id: u64 = id.parse().map_err(|_e| "upload release id")?;
            let name = name.replace("%2B", "+");
            let release = self
                .releases
                .iter_mut()
                .find(|release| release.id == id && release.draft)
                .ok_or("no draft")?;
            if release
                .assets
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case(&name))
            {
                return Self::json(422, &json!({"message": "already_exists"}));
            }
            let asset_id = id * 10 + release.assets.len() as u64 + 1;
            release.assets.push(Asset {
                id: asset_id,
                name: name.clone(),
                bytes: body.to_vec(),
            });
            return Self::json(
                201,
                &json!({"id": asset_id, "name": name, "size": body.len()}),
            );
        }
        if let Some(id) = url.strip_prefix(&format!("{api}/")) {
            let id: u64 = id.parse().map_err(|_e| "finalize release id")?;
            let patch: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
            let release = self
                .releases
                .iter_mut()
                .find(|release| release.id == id)
                .ok_or("no release")?;
            release.draft = patch["draft"].as_bool().unwrap_or(true);
            return Self::json(200, &Self::release_json(release));
        }
        Err(format!("no route for {url}"))
    }
}

impl GitHubWrite for FakeGitHub {
    fn send(
        &mut self,
        method: Method,
        url: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<Response, String> {
        let index = self.writes.len();
        self.writes.push(format!("{method:?} {url} {content_type}"));
        let answer = self.apply(method, url, body)?;
        if self.lose_answer_of == Some(index) {
            return Err("simulated: connection reset after the write".into());
        }
        Ok(answer)
    }
}

impl GitHubRead for FakeGitHub {
    fn get(&mut self, path: &str, _accept: &str) -> Result<Response, String> {
        let repo = format!("repos/{}", self.repository);
        if path == repo {
            return Self::json(
                200,
                &json!({"full_name": self.repository, "permissions": {"push": true}}),
            );
        }
        let Some(rest) = path.strip_prefix(&format!("{repo}/")) else {
            return Err(format!("no route to {path}"));
        };
        if let Some(name) = rest.strip_prefix("git/ref/tags/") {
            return match &self.tag {
                Some((object, _)) => Self::json(
                    200,
                    &json!({"ref": format!("refs/tags/{name}"),
                            "object": {"type": "tag", "sha": object}}),
                ),
                None => Self::json(404, &json!({"message": "Not Found"})),
            };
        }
        if let Some(object) = rest.strip_prefix("git/tags/") {
            return match &self.tag {
                Some((known, peeled)) if known == object => {
                    Self::json(200, &json!({"object": {"type": "commit", "sha": peeled}}))
                }
                _ => Self::json(404, &json!({"message": "Not Found"})),
            };
        }
        if rest == "releases?per_page=100&page=1" {
            if self
                .listing_fails_after
                .is_some_and(|after| self.writes.len() >= after)
            {
                return Err("simulated: the release listing has no answer".into());
            }
            let listed: Vec<Value> = self.releases.iter().map(Self::release_json).collect();
            return Self::json(200, &Value::Array(listed));
        }
        if let Some(id) = rest.strip_prefix("releases/assets/") {
            let id: u64 = id.parse().map_err(|_e| "asset id")?;
            let asset = self
                .releases
                .iter()
                .flat_map(|release| &release.assets)
                .find(|asset| asset.id == id)
                .ok_or("no asset")?;
            return Ok(Response {
                status: 200,
                body: asset.bytes.clone(),
            });
        }
        if let Some(listing) = rest.strip_prefix("releases/") {
            let (id, page) = listing
                .split_once("/assets?per_page=100&page=")
                .ok_or_else(|| format!("no route to {path}"))?;
            let id: u64 = id.parse().map_err(|_e| "release id")?;
            let release = self
                .releases
                .iter()
                .find(|release| release.id == id)
                .ok_or("no release")?;
            let assets: Vec<Value> = if page == "1" {
                release
                    .assets
                    .iter()
                    .map(|a| json!({"id": a.id, "name": a.name, "size": a.bytes.len(), "state": "uploaded"}))
                    .collect()
            } else {
                Vec::new()
            };
            return Self::json(200, &Value::Array(assets));
        }
        Err(format!("no route to {path}"))
    }
}

/// No signed provenance exists for these fixture bytes.
struct NoAttestation;

impl ProvenanceCheck for NoAttestation {
    fn verify(
        &mut self,
        _request: &GitHubReleaseTransactionRequest,
        _subject: &ExpectedSubject,
        _bytes: &[u8],
    ) -> AttestationState {
        AttestationState::Unavailable
    }
}

fn authorization(
    request: &GitHubReleaseTransactionRequest,
) -> Result<VerifiedAuthorization, String> {
    Ok(VerifiedAuthorization {
        authorization_id: format!("sha256:{}", "f".repeat(64)),
        profile: "public_rc".to_string(),
        transaction_kind: "github".to_string(),
        transaction_request_id: request.request_id()?,
        source_commit: request.candidate_sha.clone(),
        event_ref: format!("refs/tags/{}", request.tag),
        expected_tag_object: TAG_OBJECT.to_string(),
        allowed_operations: ["github_prerelease_create", "github_asset_upload"]
            .iter()
            .map(|name| name.to_string())
            .collect(),
        subjects: request
            .subjects
            .iter()
            .map(|subject| AuthorizedSubject {
                name: subject.name.clone(),
                class: subject.kind.clone(),
                digest: format!("sha256:{}", subject.sha256),
            })
            .collect(),
    })
}

/// Run the live transport once with a counting revalidation that refuses
/// from call `refuse_from` on.
fn run_once(
    remote: &mut FakeGitHub,
    request: &GitHubReleaseTransactionRequest,
    provenance: ProvenancePolicy,
    refuse_from: Option<usize>,
) -> Result<(Receipt, usize), String> {
    let authorization = authorization(request)?;
    let custody = CapturedGithubBytes::capture(request, BODY.to_vec(), named_bytes())?;
    let calls = Cell::new(0_usize);
    let mut revalidate = || {
        let call = calls.get();
        calls.set(call + 1);
        match refuse_from {
            Some(limit) if call >= limit => Err("admission changed".to_string()),
            _ => Ok(()),
        }
    };
    let receipt = drive(
        request,
        &authorization,
        custody,
        provenance,
        (remote, &mut NoAttestation),
        &mut revalidate,
    );
    Ok((receipt, calls.get()))
}

fn public_assets(remote: &FakeGitHub) -> Vec<(String, String)> {
    remote
        .releases
        .iter()
        .filter(|release| !release.draft)
        .flat_map(|release| &release.assets)
        .map(|asset| (asset.name.clone(), sha256_hex(&asset.bytes)))
        .collect()
}

#[test]
fn a_fresh_transaction_publishes_the_exact_custody_bytes_once() -> Result<(), String> {
    let request = request()?;
    let mut remote = FakeGitHub::reserved(&request);
    let (receipt, revalidations) = run_once(
        &mut remote,
        &request,
        ProvenancePolicy::NotClaimedBySelectedPolicy,
        None,
    )?;
    assert_eq!(receipt.outcome, Outcome::Complete, "{}", receipt.detail);
    // Draft, two uploads, finalization: each after its own revalidation.
    assert_eq!(remote.writes.len(), 4, "{:?}", remote.writes);
    assert_eq!(revalidations, 4);
    assert!(remote.writes[0].starts_with("Post https://api.github.com/repos/"));
    assert!(remote.writes[1].contains("uploads.github.com"));
    assert!(remote.writes[1].ends_with("application/octet-stream"));
    assert!(remote.writes[3].starts_with("Patch "));
    let [release] = remote.releases.as_slice() else {
        return Err("exactly one release is expected".into());
    };
    assert_eq!(release.tag, request.tag);
    assert!(release.prerelease);
    assert_eq!(sha256_hex(release.body.as_bytes()), request.body_sha256);
    let mut expected: Vec<(String, String)> = request
        .subjects
        .iter()
        .map(|subject| (subject.name.clone(), subject.sha256.clone()))
        .collect();
    expected.sort();
    let mut published = public_assets(&remote);
    published.sort();
    assert_eq!(published, expected);
    // A second run on the complete release only reads.
    let (again, _) = run_once(
        &mut remote,
        &request,
        ProvenancePolicy::NotClaimedBySelectedPolicy,
        None,
    )?;
    assert_eq!(again.outcome, Outcome::Complete);
    assert!(again.performed.is_empty());
    assert_eq!(remote.writes.len(), 4);
    Ok(())
}

#[test]
fn required_provenance_keeps_an_unattested_release_a_draft() -> Result<(), String> {
    let request = request()?;
    let mut remote = FakeGitHub::reserved(&request);
    let (receipt, _) = run_once(&mut remote, &request, ProvenancePolicy::Required, None)?;
    assert_eq!(receipt.outcome, Outcome::Stopped);
    assert!(receipt.detail.contains("provenance"), "{}", receipt.detail);
    assert!(
        remote
            .writes
            .iter()
            .all(|write| !write.starts_with("Patch"))
    );
    assert!(remote.releases.iter().all(|release| release.draft));
    Ok(())
}

#[test]
fn a_refused_revalidation_stops_before_that_write() -> Result<(), String> {
    for (refuse_from, writes) in [(0, 0), (1, 1), (3, 3)] {
        let request = request()?;
        let mut remote = FakeGitHub::reserved(&request);
        let (receipt, _) = run_once(
            &mut remote,
            &request,
            ProvenancePolicy::NotClaimedBySelectedPolicy,
            Some(refuse_from),
        )?;
        assert_eq!(receipt.outcome, Outcome::RefusedBeforeWrite);
        assert_eq!(
            remote.writes.len(),
            writes,
            "refusing from call {refuse_from}"
        );
        assert!(public_assets(&remote).is_empty());
    }
    Ok(())
}

#[test]
fn a_lost_answer_is_never_retried_and_a_rerun_resumes_from_a_read() -> Result<(), String> {
    for lost in 0..4 {
        let request = request()?;
        let mut remote = FakeGitHub::reserved(&request);
        remote.lose_answer_of = Some(lost);
        let (receipt, _) = run_once(
            &mut remote,
            &request,
            ProvenancePolicy::NotClaimedBySelectedPolicy,
            None,
        )?;
        assert_eq!(receipt.outcome, Outcome::WriteOutcomeUnknown);
        assert_eq!(remote.writes.len(), lost + 1, "lost answer {lost}");
        remote.lose_answer_of = None;
        let (resumed, _) = run_once(
            &mut remote,
            &request,
            ProvenancePolicy::NotClaimedBySelectedPolicy,
            None,
        )?;
        assert_eq!(resumed.outcome, Outcome::Complete, "{}", resumed.detail);
        // The applied write is observed, never repeated: four writes in all.
        assert_eq!(
            remote.writes.len(),
            4,
            "lost answer {lost}: {:?}",
            remote.writes
        );
        assert_eq!(remote.releases.len(), 1);
    }
    Ok(())
}

#[test]
fn an_answer_for_another_release_is_an_unknown_outcome() -> Result<(), String> {
    let request = request()?;
    let mut remote = FakeGitHub::reserved(&request);
    remote.answer_other_tag = true;
    let (receipt, _) = run_once(
        &mut remote,
        &request,
        ProvenancePolicy::NotClaimedBySelectedPolicy,
        None,
    )?;
    assert_eq!(receipt.outcome, Outcome::WriteOutcomeUnknown);
    assert_eq!(remote.writes.len(), 1);
    Ok(())
}

#[test]
fn an_unreserved_tag_or_foreign_asset_is_never_written_over() -> Result<(), String> {
    let request = request()?;
    let mut untagged = FakeGitHub::reserved(&request);
    untagged.tag = None;
    let (receipt, _) = run_once(
        &mut untagged,
        &request,
        ProvenancePolicy::NotClaimedBySelectedPolicy,
        None,
    )?;
    assert_eq!(receipt.outcome, Outcome::Stopped);
    assert!(untagged.writes.is_empty());

    let mut foreign = FakeGitHub::reserved(&request);
    let first = request.subjects.first().ok_or("fixture has no subject")?;
    foreign.releases.push(Release {
        id: 7,
        tag: request.tag.clone(),
        draft: true,
        prerelease: true,
        title: request.title.clone(),
        body: String::from_utf8(BODY.to_vec()).map_err(|e| e.to_string())?,
        assets: vec![Asset {
            id: 71,
            name: first.name.clone(),
            bytes: b"other bytes".to_vec(),
        }],
    });
    foreign.next_id = 8;
    let (receipt, _) = run_once(
        &mut foreign,
        &request,
        ProvenancePolicy::NotClaimedBySelectedPolicy,
        None,
    )?;
    assert_eq!(receipt.outcome, Outcome::Stopped);
    assert!(foreign.writes.is_empty());
    Ok(())
}

#[test]
fn custody_for_another_request_refuses_before_any_write() -> Result<(), String> {
    let request = request()?;
    let mut other = request.clone();
    other.title = "another title".to_string();
    let authorization = authorization(&other)?;
    let custody = CapturedGithubBytes::capture(&request, BODY.to_vec(), named_bytes())?;
    let mut remote = FakeGitHub::reserved(&other);
    let receipt = drive(
        &other,
        &authorization,
        custody,
        ProvenancePolicy::NotClaimedBySelectedPolicy,
        (&mut remote, &mut NoAttestation),
        &mut || Ok(()),
    );
    assert_eq!(receipt.outcome, Outcome::RefusedBeforeWrite);
    assert!(remote.writes.is_empty());
    Ok(())
}

#[test]
fn an_unavailable_listing_is_never_read_as_absent() -> Result<(), String> {
    for after in [0, 1, 3] {
        let request = request()?;
        let mut remote = FakeGitHub::reserved(&request);
        remote.listing_fails_after = Some(after);
        let (receipt, _) = run_once(
            &mut remote,
            &request,
            ProvenancePolicy::NotClaimedBySelectedPolicy,
            None,
        )?;
        assert_eq!(receipt.outcome, Outcome::Stopped, "after {after} writes");
        assert!(
            receipt.detail.contains("could not be read") || receipt.detail.contains("unavailable"),
            "after {after} writes: {}",
            receipt.detail
        );
        // No write follows an unreadable listing; in particular no second draft.
        assert_eq!(remote.writes.len(), after);
        assert!(remote.releases.len() <= 1);
    }
    Ok(())
}
