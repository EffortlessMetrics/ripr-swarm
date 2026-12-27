//! Live transport controls against an in-memory registry and uploader.
//! The real decision core, captured custody, observer parsing and attempt
//! record run unchanged; only HTTP is substituted. Nothing is published.

use super::journal::journal_path;
use super::*;
use crate::blind_journey::sha256_hex;
use crate::publish_rehearsal::roster::test_fixture::Fixture;
use crate::release_crates_io_transaction::observe::Response;
use crate::release_crates_io_transaction::plan::VerifiedAuthorization;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Default)]
struct Registry {
    /// Name to the archive bytes the registry holds.
    published: BTreeMap<String, Vec<u8>>,
    /// Remaining reads in which the index does not show a new upload yet.
    index_lag: BTreeMap<String, u32>,
    index_down: bool,
    puts: Vec<Vec<u8>>,
    /// Name to version of the fixture packages, for index entries.
    versions: BTreeMap<String, String>,
}

#[derive(Clone, Copy, PartialEq)]
enum PutFault {
    None,
    /// Report failure; nothing is published.
    Lost,
    /// Publish, then report failure.
    AppliedThenFailed,
}

struct Reader(Rc<RefCell<Registry>>);
struct Uploader {
    registry: Rc<RefCell<Registry>>,
    fault: PutFault,
    lag: u32,
}

impl RegistryRead for Reader {
    fn get(&mut self, url: &str) -> Result<Response, String> {
        let mut registry = self.0.borrow_mut();
        let reply = |status, body: Vec<u8>| Ok(Response { status, body });
        if let Some(path) = url.strip_prefix("https://crates.io/api/v1/crates/") {
            let (name, version) = path.split_once('/').ok_or("api path")?;
            return match registry.published.get(name) {
                Some(bytes) => reply(
                    200,
                    serde_json::json!({"version": {"crate": name, "num": version,
                        "yanked": false, "checksum": sha256_hex(bytes)}})
                    .to_string()
                    .into_bytes(),
                ),
                None => reply(
                    404,
                    format!(r#"{{"errors":[{{"detail":"crate `{name}` does not exist"}}]}}"#)
                        .into_bytes(),
                ),
            };
        }
        if let Some(path) = url.strip_prefix("https://index.crates.io/") {
            if registry.index_down {
                return reply(500, Vec::new());
            }
            let name = path.rsplit('/').next().unwrap_or_default().to_string();
            if let Some(lag) = registry.index_lag.get_mut(&name)
                && *lag > 0
            {
                *lag -= 1;
                return reply(404, Vec::new());
            }
            return match registry.published.get(&name) {
                Some(bytes) => reply(
                    200,
                    format!(
                        "{}\n",
                        serde_json::json!({"name": name, "vers": registry.versions.get(&name),
                            "cksum": sha256_hex(bytes), "yanked": false})
                    )
                    .into_bytes(),
                ),
                None => reply(404, Vec::new()),
            };
        }
        if let Some(path) = url.strip_prefix("https://static.crates.io/crates/") {
            let name = path.split('/').next().unwrap_or_default();
            return match registry.published.get(name) {
                Some(bytes) => reply(200, bytes.clone()),
                None => reply(404, Vec::new()),
            };
        }
        Err(format!("unexpected GET {url}"))
    }
}

/// The archive inside one framed upload payload.
fn archive_of(payload: &[u8]) -> Result<(String, Vec<u8>), String> {
    let length = |at: usize| -> Result<usize, String> {
        let bytes: [u8; 4] = payload
            .get(at..at + 4)
            .ok_or("short frame")?
            .try_into()
            .map_err(|_error| "frame length")?;
        Ok(u32::from_le_bytes(bytes) as usize)
    };
    let end = 4 + length(0)?;
    let metadata: serde_json::Value =
        serde_json::from_slice(payload.get(4..end).ok_or("short metadata")?)
            .map_err(|error| error.to_string())?;
    let archive = payload.get(end + 4..).ok_or("short archive")?;
    if archive.len() != length(end)? {
        return Err("archive length".into());
    }
    let name = metadata["name"]
        .as_str()
        .ok_or("metadata name")?
        .to_string();
    Ok((name, archive.to_vec()))
}

impl Upload for Uploader {
    fn put(&mut self, payload: &[u8]) -> Result<(), String> {
        let mut registry = self.registry.borrow_mut();
        registry.puts.push(payload.to_vec());
        let (name, archive) = archive_of(payload)?;
        if self.fault != PutFault::Lost {
            if registry.published.insert(name.clone(), archive).is_some() {
                return Err("crates.io answered HTTP 400: already exists".into());
            }
            registry.index_lag.insert(name, self.lag);
        }
        match std::mem::replace(&mut self.fault, PutFault::None) {
            PutFault::None => Ok(()),
            _ => Err("the upload produced no complete HTTP answer".into()),
        }
    }
}

struct Scene {
    _fixture: Fixture,
    request: CratesIoTransactionRequest,
    archives: BTreeMap<String, Vec<u8>>,
    authorization: VerifiedAuthorization,
    dir: PathBuf,
    registry: Rc<RefCell<Registry>>,
}

const FAST: Settle = Settle {
    reads: 3,
    pause: Duration::ZERO,
};

impl Scene {
    fn new() -> Result<Self, String> {
        let fixture = Fixture::new()?;
        let (request, archives) = super::super::prepare::fixture_request(&fixture)?;
        let registry = Rc::new(RefCell::new(Registry {
            versions: request
                .packages
                .iter()
                .map(|node| (node.name.clone(), node.version.clone()))
                .collect(),
            ..Registry::default()
        }));
        let authorization = VerifiedAuthorization {
            authorization_id: "a".repeat(64),
            transaction_request_id: request.request_id()?,
            allowed_operations: BTreeSet::from(["crates_io_publish".to_string()]),
            subjects: request
                .packages
                .iter()
                .map(|node| {
                    (
                        format!("{}-{}.crate", node.name, node.version),
                        node.crate_sha256.clone(),
                    )
                })
                .collect(),
        };
        let dir = fixture.root.join("runner-temp");
        std::fs::create_dir(&dir).map_err(|error| error.to_string())?;
        Ok(Self {
            _fixture: fixture,
            request,
            archives,
            authorization,
            dir,
            registry,
        })
    }

    fn run(
        &self,
        attempt: u64,
        fault: PutFault,
        lag: u32,
    ) -> Result<(Outcome, serde_json::Value), String> {
        let execution =
            StartedCratesIoExecution::for_transport_tests(self.authorization.clone(), attempt);
        execute(
            &execution,
            &self.request,
            &self.archives,
            &self.dir,
            &mut Reader(Rc::clone(&self.registry)),
            &mut Uploader {
                registry: Rc::clone(&self.registry),
                fault,
                lag,
            },
            FAST,
        )
    }

    fn puts(&self) -> usize {
        self.registry.borrow().puts.len()
    }

    fn journal(&self) -> Result<String, String> {
        let path = journal_path(
            &self.dir,
            &self.authorization.authorization_id,
            &self.authorization.transaction_request_id,
        );
        std::fs::read_to_string(path).map_err(|error| error.to_string())
    }
}

#[test]
fn live_transport_uploads_exact_retained_bytes_in_dependency_order() -> Result<(), String> {
    let scene = Scene::new()?;
    let (outcome, receipt) = scene.run(1, PutFault::None, 2)?;
    assert_eq!(outcome, Outcome::Complete, "{receipt}");
    let registry = scene.registry.borrow();
    let uploaded: Vec<(String, Vec<u8>)> = registry
        .puts
        .iter()
        .map(|payload| archive_of(payload))
        .collect::<Result<_, _>>()?;
    // Support before facade, and each archive exactly the retained bytes.
    let order: Vec<&str> = uploaded.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(order, ["protocol-wire", "release-demo"]);
    for (name, bytes) in &uploaded {
        assert_eq!(Some(bytes), scene.archives.get(name));
    }
    assert_eq!(receipt["publication_attempted"], true);
    assert_eq!(receipt["uploads"][1]["failure"], serde_json::Value::Null);
    let journal = scene.journal()?;
    assert_eq!(journal.lines().count(), 5, "{journal}");
    assert!(
        journal
            .lines()
            .nth(1)
            .is_some_and(|line| line.contains("\"intent\""))
    );
    // A completed set is verify-only on rerun: nothing is uploaded again.
    drop(registry);
    let (again, _) = scene.run(2, PutFault::None, 0)?;
    assert_eq!(again, Outcome::Complete);
    assert_eq!(scene.puts(), 2);
    Ok(())
}

#[test]
fn a_lost_upload_is_never_retried_under_the_same_authorization() -> Result<(), String> {
    let scene = Scene::new()?;
    let (outcome, receipt) = scene.run(1, PutFault::Lost, 0)?;
    assert_eq!(outcome, Outcome::WriteOutcomeUnknown, "{receipt}");
    assert_eq!(scene.puts(), 1);
    assert!(scene.journal()?.contains("\"accepted\":false"));
    // A rerun sees the recorded attempt and an absent package: it stops.
    let (rerun, receipt) = scene.run(2, PutFault::None, 0)?;
    assert_eq!(rerun, Outcome::Stopped);
    assert_eq!(
        receipt["transaction"]["last"]["decision"]["stop"]["kind"],
        "attempt_consumed"
    );
    assert_eq!(scene.puts(), 1);
    Ok(())
}

#[test]
fn an_applied_upload_reported_as_failed_resumes_from_the_registry() -> Result<(), String> {
    let scene = Scene::new()?;
    let (outcome, _) = scene.run(1, PutFault::AppliedThenFailed, 0)?;
    assert_eq!(outcome, Outcome::WriteOutcomeUnknown);
    let (rerun, receipt) = scene.run(2, PutFault::None, 0)?;
    assert_eq!(rerun, Outcome::Complete, "{receipt}");
    // The support package was read as exact; only the facade was sent.
    assert_eq!(scene.puts(), 2);
    assert_eq!(receipt["uploads"].as_array().map(Vec::len), Some(1));
    Ok(())
}

/// GitHub-hosted reruns start on a fresh runner, where the attempt record of
/// the first attempt is gone.
#[test]
fn a_rerun_without_its_record_verifies_a_finished_set_and_never_uploads() -> Result<(), String> {
    for (fault, published) in [
        (PutFault::Lost, 0),
        (PutFault::AppliedThenFailed, 1),
        (PutFault::None, 2),
    ] {
        let scene = Scene::new()?;
        scene.run(1, fault, 0)?;
        assert_eq!(scene.registry.borrow().published.len(), published);
        let sent = scene.puts();
        let path = journal_path(
            &scene.dir,
            &scene.authorization.authorization_id,
            &scene.authorization.transaction_request_id,
        );
        std::fs::remove_file(&path).map_err(|error| error.to_string())?;
        let rerun = scene.run(2, PutFault::None, 0);
        if published == 2 {
            let (outcome, receipt) = rerun?;
            assert_eq!(outcome, Outcome::Complete, "{receipt}");
            assert_eq!(receipt["publication_attempted"], false);
            assert_eq!(receipt["attempt_record"]["path"], serde_json::Value::Null);
        } else {
            assert!(
                rerun.is_err_and(|error| error.contains("does not show the complete exact")),
                "{published} packages public"
            );
        }
        assert_eq!(scene.puts(), sent, "a rerun without its record uploaded");
        assert!(!path.exists(), "a rerun invented an attempt record");
    }
    Ok(())
}

#[test]
fn an_unpropagated_upload_stops_and_is_never_uploaded_again() -> Result<(), String> {
    let scene = Scene::new()?;
    let (outcome, receipt) = scene.run(1, PutFault::None, 10)?;
    assert_eq!(outcome, Outcome::Stopped, "{receipt}");
    assert_eq!(
        receipt["transaction"]["last"]["decision"]["stop"]["kind"],
        "registry_unavailable"
    );
    assert_eq!(scene.puts(), 1);
    Ok(())
}

#[test]
fn unreadable_registry_or_attempt_record_uploads_nothing() -> Result<(), String> {
    let scene = Scene::new()?;
    scene.registry.borrow_mut().index_down = true;
    let (outcome, _) = scene.run(1, PutFault::None, 0)?;
    assert_eq!(outcome, Outcome::Stopped);
    assert_eq!(scene.puts(), 0);
    scene.registry.borrow_mut().index_down = false;

    let path = journal_path(
        &scene.dir,
        &scene.authorization.authorization_id,
        &scene.authorization.transaction_request_id,
    );
    let opened = scene.journal()?;
    for (damaged, error) in [
        (format!("{opened}{{\"entry\":\"intent\""), "incomplete line"),
        (format!("{opened}not json\n"), "unreadable line"),
        (
            opened.replace(&"a".repeat(64), &"b".repeat(64)),
            "another authorization",
        ),
        (
            format!(
                "{opened}{}\n",
                r#"{"entry":"reported","package":"protocol-wire","accepted":true}"#
            ),
            "never started",
        ),
    ] {
        std::fs::write(&path, damaged).map_err(|error| error.to_string())?;
        assert!(
            scene
                .run(1, PutFault::None, 0)
                .is_err_and(|e| e.contains(error)),
            "{error}"
        );
    }
    std::fs::remove_file(&path).map_err(|error| error.to_string())?;
    // A rerun that cannot see the record cannot establish earlier uploads.
    assert!(
        scene
            .run(2, PutFault::None, 0)
            .is_err_and(|e| e.contains("a rerun has no attempt record"))
    );
    assert!(!path.exists());
    assert_eq!(scene.puts(), 0);
    Ok(())
}

#[test]
fn other_bytes_or_another_request_never_open_an_attempt_record() -> Result<(), String> {
    let mut scene = Scene::new()?;
    let name = scene.request.packages[0].name.clone();
    if let Some(bytes) = scene.archives.get_mut(&name) {
        bytes.push(0);
    }
    assert!(
        scene
            .run(1, PutFault::None, 0)
            .is_err_and(|e| e.contains("differ from the requested package identity"))
    );
    assert!(scene.journal().is_err(), "no record before custody");
    let mut scene = Scene::new()?;
    scene.authorization.transaction_request_id = "c".repeat(64);
    assert!(
        scene
            .run(1, PutFault::None, 0)
            .is_err_and(|e| e.contains("another transaction request"))
    );
    assert_eq!(scene.puts(), 0);
    Ok(())
}

#[test]
fn a_held_attempt_record_refuses_a_second_writer() -> Result<(), String> {
    let scene = Scene::new()?;
    let held = super::journal::AttemptJournal::open(
        &scene.dir,
        &scene.authorization.authorization_id,
        &scene.authorization.transaction_request_id,
        true,
    )?;
    assert!(held.is_some());
    assert!(
        scene
            .run(1, PutFault::None, 0)
            .is_err_and(|e| e == "another writer holds the attempt record")
    );
    assert_eq!(scene.puts(), 0);
    drop(held);
    let (outcome, _) = scene.run(1, PutFault::None, 0)?;
    assert_eq!(outcome, Outcome::Complete);
    Ok(())
}
