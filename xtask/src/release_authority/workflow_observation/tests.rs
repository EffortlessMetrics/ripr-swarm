use std::collections::BTreeMap;

use serde_json::json;

use super::*;

fn environment() -> BTreeMap<String, String> {
    [
        ("GITHUB_ACTIONS", "true"),
        ("GITHUB_SERVER_URL", "https://github.com"),
        ("GITHUB_API_URL", "https://api.github.com"),
        ("GITHUB_REPOSITORY", "owner/source"),
        ("GITHUB_REPOSITORY_ID", "101"),
        ("GITHUB_RUN_ID", "202"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_ACTOR_ID", "303"),
        ("GITHUB_EVENT_NAME", "push"),
        ("GITHUB_EVENT_PATH", "runner-event.json"),
        ("GITHUB_SHA", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        (
            "GITHUB_WORKFLOW_SHA",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ),
        (
            "GITHUB_WORKFLOW_REF",
            "owner/source/.github/workflows/release.yml@refs/tags/v0.11.0",
        ),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .collect()
}

fn observe(env: &BTreeMap<String, String>, payload: &Json) -> Result<RunnerFacts, String> {
    RunnerFacts::from_sources(
        |name| {
            env.get(name)
                .cloned()
                .ok_or_else(|| format!("missing {name}"))
        },
        |path| {
            if path != "runner-event.json" {
                return Err("wrong runner payload path".to_string());
            }
            serde_json::to_vec(payload).map_err(|error| error.to_string())
        },
    )
}

fn attempt() -> Json {
    json!({
        "id": 202,
        "run_attempt": 1,
        "repository": {"id": 101, "full_name": "owner/source"},
        "head_repository": {"id": 101, "full_name": "owner/source"},
        "event": "push",
        "actor": {"id": 303},
        "triggering_actor": {"id": 303},
        "head_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "path": ".github/workflows/release.yml",
        "status": "in_progress",
        "conclusion": null,
    })
}

#[test]
fn release_workflow_observation_binds_the_exact_live_attempt() -> Result<(), String> {
    let facts = observe(&environment(), &json!({"sender": {"id": 303}}))?;
    assert_eq!(facts.run_id, 202);
    assert_eq!(facts.run_attempt, 1);
    assert_eq!(facts.actor_id, 303);
    assert_eq!(facts.check_attempt(&attempt())?, 303);
    assert_eq!(facts.request, None);
    let wrong = [
        ("/id", json!(203)),
        ("/run_attempt", json!(2)),
        ("/repository/id", json!(102)),
        ("/repository/full_name", json!("other/source")),
        ("/head_repository/id", json!(102)),
        ("/head_repository/full_name", json!("other/source")),
        ("/event", json!("workflow_dispatch")),
        ("/actor/id", json!(304)),
        (
            "/head_sha",
            json!("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        ),
        ("/path", json!(".github/workflows/other.yml")),
        ("/status", json!("completed")),
        ("/conclusion", json!("success")),
        ("/triggering_actor/id", Json::Null),
    ];
    assert_eq!(wrong.len(), 13);
    for (pointer, value) in wrong {
        let mut changed = attempt();
        *changed.pointer_mut(pointer).ok_or("test pointer absent")? = value;
        assert!(facts.check_attempt(&changed).is_err(), "{pointer}");
    }
    let mut missing = attempt();
    missing
        .as_object_mut()
        .ok_or("attempt is not an object")?
        .remove("conclusion");
    assert!(facts.check_attempt(&missing).is_err_and(|error| {
        error == "live Actions attempt disagrees with the running workflow"
    }));
    let mut rerun = attempt();
    rerun["run_attempt"] = json!(2);
    rerun["triggering_actor"]["id"] = json!(404);
    let mut env = environment();
    env.insert("GITHUB_RUN_ATTEMPT".to_string(), "2".to_string());
    assert_eq!(observe(&env, &json!({}))?.check_attempt(&rerun)?, 404);
    Ok(())
}

#[test]
fn release_workflow_observation_uses_delivered_continuation_bytes() -> Result<(), String> {
    let envelope = "{\"event_envelope_id\":\"exact fixture\"}\n";
    for (event, payload) in [
        (
            "workflow_dispatch",
            json!({"inputs": {"release_authorization": envelope}}),
        ),
        (
            "repository_dispatch",
            json!({"client_payload": {"release_authorization": envelope}}),
        ),
    ] {
        let mut env = environment();
        env.insert("GITHUB_EVENT_NAME".to_string(), event.to_string());
        assert_eq!(
            observe(&env, &payload)?.request.as_deref(),
            Some(envelope.as_bytes())
        );
        for invalid in [
            json!({}),
            json!({"inputs": {"release_authorization": true}}),
            json!({"request": envelope}),
        ] {
            assert!(observe(&env, &invalid).is_err_and(|error| {
                error == "event did not carry an exact release_authorization string"
            }));
        }
    }
    Ok(())
}

#[test]
fn release_workflow_observation_refuses_unavailable_or_foreign_runtime() -> Result<(), String> {
    let payload = json!({});
    for name in environment().keys() {
        let mut env = environment();
        env.remove(name);
        assert!(observe(&env, &payload).is_err(), "missing {name}");
    }
    for (name, value) in [
        ("GITHUB_ACTIONS", "false"),
        ("GITHUB_SERVER_URL", "https://example.invalid"),
        ("GITHUB_API_URL", "https://example.invalid"),
        ("GITHUB_REPOSITORY", "owner/source/elsewhere"),
        ("GITHUB_RUN_ID", "0"),
        ("GITHUB_RUN_ATTEMPT", "01"),
        ("GITHUB_ACTOR_ID", "unknown"),
        ("GITHUB_SHA", "main"),
        ("GITHUB_WORKFLOW_SHA", "main"),
        (
            "GITHUB_WORKFLOW_REF",
            "other/source/.github/workflows/release.yml@refs/heads/main",
        ),
        (
            "GITHUB_WORKFLOW_REF",
            "owner/source/.github/workflows/../release.yml@refs/heads/main",
        ),
        ("GITHUB_EVENT_NAME", "pull_request"),
    ] {
        let mut env = environment();
        env.insert(name.to_string(), value.to_string());
        assert!(observe(&env, &payload).is_err(), "{name}: {value}");
    }
    let mut env = environment();
    env.insert("GITHUB_WORKFLOW_SHA".to_string(), "b".repeat(40));
    assert!(
        observe(&env, &payload)?
            .check_attempt(&attempt())
            .is_err_and(|error| {
                error == "the controller is not running the source workflow commit"
            })
    );
    assert!(
        observe(&environment(), &Json::Null)
            .is_err_and(|error| { error == "runner event payload is not an object" })
    );
    Ok(())
}
