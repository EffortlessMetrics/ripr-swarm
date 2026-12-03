use super::*;
use crate::release_authority::github_reader::{RepositoryObservation, Unavailable};
use std::cell::{Cell, RefCell};

struct Reader {
    repository: RepositoryObservation,
    comment: RefCell<CommentObservation>,
    reads: Cell<usize>,
}

impl RecordReader for Reader {
    fn source(&self) -> &'static str {
        "bootstrap_fixture_data_only"
    }
    fn repository(&self, _name: &str) -> Result<RepositoryObservation, Unavailable> {
        Ok(self.repository.clone())
    }
    fn comment(&self, _repository: &str, _id: u64) -> Result<CommentObservation, Unavailable> {
        self.reads.set(self.reads.get() + 1);
        Ok(self.comment.borrow().clone())
    }
    fn issue_comments(
        &self,
        _repository: &str,
        _issue: u64,
    ) -> Result<Vec<CommentObservation>, Unavailable> {
        Err(Unavailable::new(
            "unexpected_call",
            "bootstrap does not authorize from an index",
        ))
    }
}

struct Case {
    runner: RunnerFacts,
    reader: Reader,
    locator: BundleLocator,
    members: BTreeMap<String, Vec<u8>>,
}

impl Case {
    fn new() -> Result<Self, String> {
        let locator = BundleLocator {
            schema: SCHEMA.into(),
            repository: "fixture/inputs".into(),
            repository_id: 44,
            run_id: 55,
            head_sha: "a".repeat(40),
            artifact_id: 66,
            archive_sha256: "b".repeat(64),
        };
        let body = format!("Data locator context.\n{}", locator.block()?);
        let comment = CommentObservation {
            id: 22,
            issue: 11,
            author_id: 33,
            author_login: "fixture-author".into(),
            created_at: "2026-11-30T00:00:00Z".into(),
            updated_at: "2026-11-30T00:00:00Z".into(),
            body,
        };
        let runner = RunnerFacts {
            repository: "fixture/source".into(),
            repository_id: 7,
            run_id: 88,
            run_attempt: 1,
            event_name: "workflow_dispatch".into(),
            actor_id: 33,
            workflow_commit: "c".repeat(40),
            workflow_path: ".github/workflows/release-controller.yml".into(),
            head_commit: "c".repeat(40),
            payload: json!({"repository":{"id":7,"full_name":"fixture/source"}}),
            request: None,
        };
        let reader = Reader {
            repository: RepositoryObservation {
                id: 7,
                full_name: "fixture/source".into(),
            },
            comment: RefCell::new(comment),
            reads: Cell::new(0),
        };
        let members = INPUTS
            .into_iter()
            .map(|name| {
                (
                    name.to_string(),
                    format!("{{\"fixture\":\"{name}\",\"value\":1}}\n").into_bytes(),
                )
            })
            .collect();
        Ok(Self {
            runner,
            reader,
            locator,
            members,
        })
    }

    fn envelope(&self) -> Vec<u8> {
        json!({
            "schema": "ripr-release-event/v1",
            "event": {"kind": "exact_channel_continuation"},
            "target": {"commit": self.runner.head_commit},
            "authorization": {
                "repository": {"id": self.runner.repository_id, "name": self.runner.repository},
                "issue": 11,
                "comment_id": 22,
                "body_sha256": sha256_hex(self.reader.comment.borrow().body.as_bytes()),
            },
        })
        .to_string()
        .into_bytes()
    }

    fn capture(&self, source: &RetainedSource) -> Result<BTreeMap<String, Vec<u8>>, String> {
        let RetainedSource::GithubActionsArtifact {
            repository,
            repository_id,
            run_id,
            head_sha,
            artifact_id,
            artifact_sha256,
            ..
        } = source
        else {
            return Err("bootstrap selected another origin kind".into());
        };
        assert_eq!(repository, &self.locator.repository);
        assert_eq!(*repository_id, self.locator.repository_id);
        assert_eq!(*run_id, self.locator.run_id);
        assert_eq!(head_sha, &self.locator.head_sha);
        assert_eq!(*artifact_id, self.locator.artifact_id);
        assert_eq!(artifact_sha256, &self.locator.archive_sha256);
        Ok(self.members.clone())
    }
}

#[test]
fn workflow_bootstrap_captures_exact_data_without_granting_authority() -> Result<(), String> {
    let case = Case::new()?;
    let captured = collect(&case.runner, &case.envelope(), &case.reader, |source| {
        case.capture(source)
    })?;
    assert_eq!(captured.members, case.members);
    assert_eq!(case.reader.reads.get(), 2);
    let receipt = captured.receipt(&case.runner);
    assert_eq!(receipt["outcome"], "data_captured");
    assert_eq!(receipt["authorization"], "not_evaluated");
    assert_eq!(receipt["qualification"], "not_evaluated");
    assert_eq!(receipt["artifact_creation_attempt"], "not_established");
    for key in [
        "live_write_authority",
        "execution_start_written",
        "external_mutation_attempts",
        "publication_credentials_requested",
    ] {
        assert_eq!(receipt[key], false, "{key}");
    }
    assert_eq!(receipt["comment_id"], 22);
    assert_eq!(receipt["bundle"]["artifact_id"], 66);
    assert_eq!(receipt["members"].as_array().map(Vec::len), Some(4));
    Ok(())
}

#[test]
fn workflow_bootstrap_refuses_changed_event_record_or_capture() -> Result<(), String> {
    let case = Case::new()?;
    let envelope = case.envelope();
    collect(&case.runner, &envelope, &case.reader, |source| {
        case.capture(source)
    })?;
    for pointer in [
        "/authorization/repository/id",
        "/authorization/issue",
        "/authorization/comment_id",
        "/authorization/body_sha256",
        "/target/commit",
        "/event/kind",
    ] {
        let mut changed: Value =
            serde_json::from_slice(&envelope).map_err(|error| error.to_string())?;
        let field = changed
            .pointer_mut(pointer)
            .ok_or("fixture mutation field missing")?;
        *field = if field.is_number() {
            json!(999)
        } else {
            json!("changed")
        };
        let called = Cell::new(false);
        let result = collect(
            &case.runner,
            changed.to_string().as_bytes(),
            &case.reader,
            |_| {
                called.set(true);
                Ok(case.members.clone())
            },
        );
        assert!(result.is_err(), "{pointer}");
        assert!(!called.get(), "{pointer}");
    }
    let original = case.reader.comment.borrow().clone();
    case.reader.comment.borrow_mut().updated_at = "2026-11-30T00:00:01Z".into();
    assert!(
        collect(&case.runner, &envelope, &case.reader, |_| Ok(case
            .members
            .clone()))
        .is_err()
    );
    *case.reader.comment.borrow_mut() = original.clone();
    let result = collect(&case.runner, &envelope, &case.reader, |source| {
        let bytes = case.capture(source)?;
        case.reader.comment.borrow_mut().body.push_str("edited");
        Ok(bytes)
    });
    assert!(result.is_err());
    *case.reader.comment.borrow_mut() = original;
    assert!(
        collect(&case.runner, &envelope, &case.reader, |_| Err(
            "origin unavailable".into()
        ))
        .is_err_and(|error| error == "origin unavailable")
    );
    assert_eq!(
        collect(&case.runner, &envelope, &case.reader, |source| case
            .capture(source))?
        .members,
        case.members
    );
    Ok(())
}

#[test]
fn workflow_bootstrap_refuses_incomplete_ambiguous_or_oversized_data() -> Result<(), String> {
    let case = Case::new()?;
    for mutation in [
        "missing",
        "extra",
        "case_alias",
        "duplicate_json",
        "non_object",
        "oversized",
    ] {
        let mut members = case.members.clone();
        match mutation {
            "missing" => {
                members.remove("catalog.json");
            }
            "extra" => {
                members.insert("run.sh".into(), b"{}".to_vec());
            }
            "case_alias" => {
                let bytes = members.remove("ship.json").ok_or("fixture ship missing")?;
                members.insert("Ship.json".into(), bytes);
            }
            "duplicate_json" => {
                members.insert("ship.json".into(), br#"{"key":1,"key":2}"#.to_vec());
            }
            "non_object" => {
                members.insert("ship.json".into(), b"[]".to_vec());
            }
            "oversized" => {
                members.insert(
                    "ship.json".into(),
                    format!("{{\"payload\":\"{}\"}}", "x".repeat(INPUT_BYTES)).into_bytes(),
                );
            }
            _ => return Err("unknown data mutation".into()),
        }
        assert!(
            collect(&case.runner, &case.envelope(), &case.reader, |_| Ok(
                members
            ))
            .is_err(),
            "{mutation}"
        );
    }
    assert_eq!(
        collect(&case.runner, &case.envelope(), &case.reader, |source| case
            .capture(source))?
        .members,
        case.members
    );
    Ok(())
}

#[test]
fn workflow_bootstrap_locator_is_closed_canonical_data_context() -> Result<(), String> {
    let case = Case::new()?;
    let block = case.locator.block()?;
    assert_eq!(
        bundle_locator(&format!("Owner context.\n{block}"))?,
        case.locator
    );
    let line = serde_json::to_string(&case.locator).map_err(|error| error.to_string())?;
    for body in [
        format!("{block}{block}"),
        block.replace("ripr-workflow-inputs:v1", "ripr-workflow-inputs:v2"),
        block.replace(&line, &format!(" {line}")),
        block.replace("\"run_id\":55", "\"run_id\":0"),
        block.replace("\"run_id\":55", "\"run_id\":55,\"run_id\":55"),
        block.replace("\"run_id\":55", "\"run_id\":55,\"extra\":true"),
        block.replace(
            "\"repository\":\"fixture/inputs\"",
            "\"repository\":\"https://elsewhere.invalid/x\"",
        ),
    ] {
        assert_ne!(body, block);
        let Err(_error) = bundle_locator(&body) else {
            return Err(format!("expected noncanonical locator refusal for {body}"));
        };
    }
    assert_eq!(bundle_locator(&block)?, case.locator);
    Ok(())
}

#[test]
fn workflow_bootstrap_rechecks_remote_after_capture() -> Result<(), String> {
    let case = Case::new()?;
    let healthy = RuntimeObservation {
        runner: case.runner.clone(),
        triggering_actor: case.runner.actor_id,
        remote_matches: true,
        checkout_head: Some(case.runner.head_commit.clone()),
        worktree_clean: true,
        envelope: case.envelope(),
    };
    // A remote-only config change preserves HEAD, clean status, runner and
    // event bytes. It must still stop the actual post-capture check.
    for after_remote_matches in [true, false, true] {
        let observations = Cell::new(0);
        let captures = Cell::new(0);
        let result = capture_current(
            || {
                observations.set(observations.get() + 1);
                let mut observed = healthy.clone();
                if observations.get() == 2 {
                    observed.remote_matches = after_remote_matches;
                }
                Ok(observed)
            },
            &case.reader,
            |source| {
                captures.set(captures.get() + 1);
                case.capture(source)
            },
        );
        assert_eq!(observations.get(), 2);
        assert_eq!(captures.get(), 1);
        if after_remote_matches {
            let (runtime, captured) = result?;
            assert_eq!(runtime, healthy);
            assert_eq!(captured.members, case.members);
        } else {
            assert!(result.is_err_and(|reason| {
                reason == "workflow bootstrap checkout or remote differs from its runner"
            }));
        }
    }
    Ok(())
}
