//! Consumption and replay controls (ripr#1652), driven through the production
//! `ConsumptionRecord::parse`, `render_consumption` and `state_of`.

use serde_json::{Value as Json, json};

use super::super::release_authorization_packet::tests::{
    ISSUER_ID, ISSUER_LOGIN, KINDS, Kind, RECORD_ISSUE, REPOSITORY, REPOSITORY_ID, draft, oid,
    parsed, sha,
};
use super::*;

const POLICY: &str = include_str!("../../../../policy/release-authorizers.toml");
const CREATED: &str = "2026-11-21T06:00:00Z";
/// A packet executor who is not a policy authorizer.
const OPERATOR_ID: u64 = 777;
const OPERATOR: &str = "release-operator";
const RECORDABLE: [&str; 5] = [
    "execution_started",
    "completed_exact",
    "failed_terminal",
    "cleanup_pending",
    "consumed",
];

fn tag() -> String {
    oid('a')
}

fn ensure(ok: bool, message: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(message()) }
}

fn refused<T>(label: &str, outcome: Result<T, String>, needle: &str) -> Result<(), String> {
    match outcome {
        Ok(_) => Err(format!("{label}: accepted")),
        Err(error) if error.contains(needle) => Ok(()),
        Err(error) => Err(format!(
            "{label}: refused for `{error}`, expected `{needle}`"
        )),
    }
}

struct Scene {
    packet: Packet,
    policy: AuthorizerPolicy,
    comments: Vec<CommentObservation>,
    remote: RemoteTag,
}

impl Scene {
    fn new(kind: Kind) -> Result<Self, String> {
        let mut draft = draft(kind);
        draft["executors"] = json!([
            {"kind": "user", "id": OPERATOR_ID},
            {"kind": "user", "id": ISSUER_ID},
        ]);
        let packet = parsed(&draft)?;
        let remote = if packet.event_kind == EventKind::AnnotatedTagPush {
            RemoteTag::Present(tag())
        } else {
            RemoteTag::NotTagBacked
        };
        Ok(Self {
            packet,
            policy: AuthorizerPolicy::parse(POLICY)?,
            comments: Vec::new(),
            remote,
        })
    }

    fn tag_backed(&self) -> bool {
        self.packet.event_kind == EventKind::AnnotatedTagPush
    }

    fn probe(&self) -> bool {
        self.packet.profile == Profile::ReservedProbe
    }

    /// A valid consumption draft. `spec` is a state, optionally followed by
    /// `:failed` to give a state that admits either result a failed one.
    fn record(&self, spec: &str) -> Json {
        let (state, failed) = match spec.split_once(':') {
            Some((state, _)) => (state, true),
            None => (spec, spec == "failed_terminal"),
        };
        let started = state == "execution_started";
        let mut channels = self.packet.authorized_channels();
        channels.sort_by_key(|channel| channel.as_str());
        let results = channels
            .iter()
            .enumerate()
            .map(|(index, channel)| {
                let result = match (started, failed && index == 0) {
                    (true, _) => "not_started",
                    (false, true) => "failed_terminal",
                    (false, false) => "completed_exact",
                };
                json!({"channel": channel.as_str(), "result": result})
            })
            .collect::<Vec<_>>();
        let aggregate = match (started, failed) {
            (true, _) => "pending",
            (false, true) => "failed_terminal",
            (false, false) => "completed_exact",
        };
        let published = !self.probe() && !started && !failed;
        json!({
            "schema": CONSUMPTION_RECEIPT_SCHEMA,
            "repository": {"id": REPOSITORY_ID, "name": REPOSITORY},
            "record": {"issue": RECORD_ISSUE, "purpose": CONSUMPTION_PURPOSE},
            "issuer": {"user_id": ISSUER_ID, "login": ISSUER_LOGIN},
            "authorization_id": self.packet.authorization_id,
            "event_envelope_id": sha('b'),
            "tag_object": self.tag_backed().then(tag),
            "run_id": 4711,
            "state": state,
            "channels": results,
            "aggregate": aggregate,
            "credentials": {"requested": !self.probe(), "used": published},
            "publication_performed": published,
            "probe_tag_deleted": self.probe().then_some(state == "consumed"),
            "created_at": "2026-11-21T05:00:00Z",
        })
    }

    fn post(&mut self, body: String) -> &mut CommentObservation {
        let id = 9100 + self.comments.len() as u64;
        self.comments.push(CommentObservation {
            id,
            issue: RECORD_ISSUE,
            author_id: ISSUER_ID,
            author_login: ISSUER_LOGIN.to_string(),
            created_at: CREATED.to_string(),
            updated_at: CREATED.to_string(),
            body,
        });
        let last = self.comments.len() - 1;
        &mut self.comments[last]
    }

    fn post_states(&mut self, specs: &[&str]) -> Result<(), String> {
        for spec in specs {
            let body = body(&self.record(spec))?;
            self.post(body);
        }
        Ok(())
    }

    fn eval(&self) -> Consumption {
        let expected = self.tag_backed().then(tag);
        state_of(
            Ok(&self.comments),
            &self.policy,
            &self.packet,
            expected.as_deref(),
            &self.remote,
        )
    }

    /// The derived state, after checking that nothing was ignored.
    fn clean_state(&self, label: &str) -> Result<Consumption, String> {
        let seen = self.eval();
        ensure(seen.ignored.is_empty(), || {
            format!("{label}: baseline record ignored: {:?}", seen.ignored)
        })?;
        Ok(seen)
    }
}

fn body(record: &Json) -> Result<String, String> {
    render_consumption(record.to_string().as_bytes()).map(|(_, comment)| comment)
}

fn block(body: &str) -> Result<&str, String> {
    extract_marked_block(body, CONSUMPTION_MARKER, CONSUMPTION_RECEIPT_SCHEMA)
}

fn expect_state(label: &str, seen: &Consumption, state: State, needle: &str) -> Result<(), String> {
    ensure(seen.state == state && seen.detail.contains(needle), || {
        format!(
            "{label}: state {} ({}), expected {} ({needle})",
            seen.state.as_str(),
            seen.detail,
            state.as_str()
        )
    })
}

#[test]
fn release_authorization_consumption_recordable_states_round_trip() -> Result<(), String> {
    for kind in KINDS {
        let scene = Scene::new(kind)?;
        for state in RECORDABLE {
            if state == "cleanup_pending" && !scene.probe() {
                continue;
            }
            let label = format!("{kind:?} {state}");
            let record = scene.record(state);
            let (id, comment) = render_consumption(record.to_string().as_bytes())?;
            let parsed = ConsumptionRecord::parse(block(&comment)?.as_bytes())
                .map_err(|error| format!("{label}: {error}"))?;
            ensure(
                parsed.state.as_str() == state
                    && parsed.consumption_id == id
                    && parsed.authorization_id == scene.packet.authorization_id,
                || format!("{label}: the rendered record does not round-trip"),
            )?;
            // Key order and whitespace of the draft are not part of the identity.
            let pretty = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
            ensure(render_consumption(&pretty)?.0 == id, || {
                format!("{label}: the identity depends on draft formatting")
            })?;
            let mut scene = Scene::new(kind)?;
            if scene.probe() && state == "consumed" {
                scene.remote = RemoteTag::Absent;
            }
            scene.post(comment);
            let seen = scene.clean_state(&label)?;
            ensure(seen.records == [id] && seen.state.as_str() == state, || {
                format!("{label}: the posted record did not count")
            })?;
        }
        for state in [
            "unused",
            "reserved_tag_exact",
            "conflict",
            "unavailable",
            "done",
        ] {
            let mut record = scene.record("consumed");
            record["state"] = json!(state);
            refused(state, body(&record), "cannot be recorded")?;
        }
    }
    Ok(())
}

#[test]
fn release_authorization_consumption_flags_are_json_booleans() -> Result<(), String> {
    let scene = Scene::new(Kind::Probe)?;
    let valid = scene.record("consumed");
    body(&valid)?;
    let cases: [(&str, Json, &str); 6] = [
        (
            "/credentials/requested",
            json!("false"),
            "expected true or false",
        ),
        (
            "/credentials/used",
            json!("false"),
            "expected true or false",
        ),
        (
            "/publication_performed",
            json!("false"),
            "expected true or false",
        ),
        (
            "/publication_performed",
            Json::Null,
            "expected true or false",
        ),
        (
            "/probe_tag_deleted",
            json!("true"),
            "true, false or an explicit null",
        ),
        (
            "/probe_tag_deleted",
            json!(1),
            "true, false or an explicit null",
        ),
    ];
    for (pointer, value, needle) in cases {
        let mut record = valid.clone();
        *record
            .pointer_mut(pointer)
            .ok_or_else(|| format!("{pointer}: fixture field missing"))? = value;
        refused(pointer, body(&record), needle)?;
    }
    let mut record = valid.clone();
    record["credentials"] = json!({"requested": false, "used": true});
    refused("used", body(&record), "used without being requested")
}

/// One row: `kind | recorded states | remote tag | expected state | detail`.
const TRUTH_TABLE: &[&str] = &[
    // No record: the tag observation alone decides.
    "probe | - | absent | unused | no reservation",
    "probe | - | present | reserved_tag_exact | exact tag exists",
    "probe | - | other | conflict | not the expected tag object",
    "probe | - | down | unavailable | ls-remote timed out",
    "probe | - | none | unavailable | does not fit",
    "github | - | absent | unused | no reservation",
    "github | - | present | reserved_tag_exact | exact tag exists",
    // Continuation packets have no tag; only records move them.
    "crates | - | none | unused | no reservation",
    "crates | - | absent | unavailable | does not fit",
    "crates | - | present | unavailable | does not fit",
    "crates | execution_started | none | execution_started | furthest",
    "crates | execution_started completed_exact | none | completed_exact | furthest",
    "crates | failed_terminal execution_started | none | failed_terminal | furthest",
    "crates | completed_exact consumed | none | consumed | furthest",
    "crates | consumed | down | unavailable | ls-remote timed out",
    // An immutable release tag never disappears.
    "github | completed_exact | present | completed_exact | furthest",
    "github | completed_exact | other | conflict | not the expected tag object",
    "github | completed_exact | absent | conflict | tag is absent",
    "github | consumed | absent | conflict | tag is absent",
    // Probe lifecycle.
    "probe | execution_started | present | execution_started | furthest",
    "probe | execution_started completed_exact | present | completed_exact | furthest",
    "probe | completed_exact cleanup_pending | present | cleanup_pending | furthest",
    "probe | cleanup_pending:failed | present | cleanup_pending | furthest",
    "probe | cleanup_pending | absent | cleanup_pending | not yet recorded",
    "probe | cleanup_pending consumed | absent | consumed | deletion recorded",
    "probe | consumed | absent | consumed | deletion recorded",
    "probe | failed_terminal consumed:failed | absent | consumed | deletion recorded",
    "probe | consumed | present | conflict | still present",
    "probe | execution_started | absent | conflict | tag is absent",
    "probe | completed_exact | absent | conflict | tag is absent",
    "probe | failed_terminal | absent | conflict | tag is absent",
];

fn cells<const N: usize>(row: &str) -> Result<[&str; N], String> {
    let cells = row.split(" | ").collect::<Vec<_>>();
    <[&str; N]>::try_from(cells)
        .map_err(|cells| format!("`{row}` has {} cells, not {N}", cells.len()))
}

#[test]
fn release_authorization_consumption_state_truth_table() -> Result<(), String> {
    use State as S;
    for row in TRUTH_TABLE {
        let [kind, specs, remote, state, needle] = cells(row)?;
        let mut scene = Scene::new(match kind {
            "probe" => Kind::Probe,
            "github" => Kind::StableGithub,
            "crates" => Kind::StableCrates,
            _ => return Err(format!("{row}: unknown kind")),
        })?;
        scene.remote = match remote {
            "absent" => RemoteTag::Absent,
            "present" => RemoteTag::Present(tag()),
            "other" => RemoteTag::Present(oid('f')),
            "down" => RemoteTag::Unavailable("ls-remote timed out".to_string()),
            "none" => RemoteTag::NotTagBacked,
            _ => return Err(format!("{row}: unknown remote")),
        };
        let all = [S::Unused, S::ReservedTagExact, S::Conflict, S::Unavailable];
        let state = all
            .into_iter()
            .find(|known| known.as_str() == state)
            .or_else(|| State::recorded(state))
            .ok_or_else(|| format!("{row}: unknown state"))?;
        let specs = specs
            .split(' ')
            .filter(|spec| *spec != "-")
            .collect::<Vec<_>>();
        scene.post_states(&specs)?;
        let seen = scene.clean_state(row)?;
        expect_state(row, &seen, state, needle)?;
        let counted = if state == S::Unavailable {
            0
        } else {
            specs.len()
        };
        ensure(seen.records.len() == counted, || {
            format!("{row}: {} records counted", seen.records.len())
        })?;
        scene.comments.reverse();
        ensure(scene.eval() == seen, || {
            format!("{row}: order changed the result")
        })?;
    }
    Ok(())
}

#[test]
fn release_authorization_consumption_missing_observation_is_never_unused() -> Result<(), String> {
    let mut scene = Scene::new(Kind::Probe)?;
    scene.remote = RemoteTag::Absent;
    expect_state(
        "readable index",
        &scene.eval(),
        State::Unused,
        "no reservation",
    )?;
    let cause = Unavailable::new("http_403", "GET comments failed");
    let unread = |remote: &RemoteTag| {
        let expected = tag();
        state_of(
            Err(&cause),
            &scene.policy,
            &scene.packet,
            Some(&expected),
            remote,
        )
    };
    for remote in [RemoteTag::Absent, RemoteTag::Present(tag())] {
        let seen = unread(&remote);
        expect_state(
            "unread index",
            &seen,
            State::Unavailable,
            "consumption index: http_403",
        )?;
    }
    let value = unread(&RemoteTag::Absent).json();
    ensure(
        value["state"] == "unavailable"
            && value["records"] == json!([])
            && value["ignored_records"] == json!([]),
        || format!("unexpected projection {value}"),
    )
}

// Replay control: a deleted probe tag looks exactly like a tag never created.
// Only the durable record tells them apart.
#[test]
fn release_authorization_consumption_deleted_probe_tag_is_not_unused() -> Result<(), String> {
    let mut scene = Scene::new(Kind::Probe)?;
    scene.remote = RemoteTag::Absent;
    expect_state("never used", &scene.eval(), State::Unused, "no reservation")?;
    scene.post_states(&["consumed"])?;
    let seen = scene.clean_state("consumed")?;
    expect_state("consumed", &seen, State::Consumed, "deletion recorded")?;
    // The same record cannot be consumed while it says the tag was not deleted.
    for (state, deleted, needle) in [
        ("consumed", json!(false), "consumed exactly when"),
        ("completed_exact", json!(true), "consumed exactly when"),
        ("cleanup_pending", json!(true), "consumed exactly when"),
        ("consumed", Json::Null, "probe_tag_deleted: required"),
    ] {
        let mut scene = Scene::new(Kind::Probe)?;
        scene.remote = RemoteTag::Absent;
        let mut record = scene.record(state);
        record["probe_tag_deleted"] = deleted;
        scene.post(body(&record)?);
        let seen = scene.eval();
        expect_state(state, &seen, State::Unused, "no reservation")?;
        ensure(
            seen.records.is_empty()
                && matches!(&seen.ignored[..], [(_, reason)] if reason.contains(needle)),
            || format!("{state}: ignored as {:?}", seen.ignored),
        )?;
    }
    let mut scene = Scene::new(Kind::StableCrates)?;
    let mut record = scene.record("consumed");
    record["probe_tag_deleted"] = json!(false);
    scene.post(body(&record)?);
    let seen = scene.eval();
    ensure(
        matches!(&seen.ignored[..], [(_, reason)] if reason.contains("only a probe record")),
        || {
            format!(
                "a release record carried probe_tag_deleted: {:?}",
                seen.ignored
            )
        },
    )
}

#[test]
fn release_authorization_consumption_probe_cannot_report_publication() -> Result<(), String> {
    let mut baseline = Scene::new(Kind::Probe)?;
    baseline.post_states(&["completed_exact"])?;
    let seen = baseline.clean_state("probe baseline")?;
    expect_state("probe baseline", &seen, State::CompletedExact, "furthest")?;
    let cases: [(&str, Json, Json); 3] = [
        (
            "publication",
            json!(true),
            json!({"requested": false, "used": false}),
        ),
        (
            "credential request",
            json!(false),
            json!({"requested": true, "used": false}),
        ),
        (
            "credential use",
            json!(false),
            json!({"requested": true, "used": true}),
        ),
    ];
    for (label, published, credentials) in cases {
        let mut scene = Scene::new(Kind::Probe)?;
        let mut record = scene.record("completed_exact");
        record["publication_performed"] = published;
        record["credentials"] = credentials;
        scene.post(body(&record)?);
        let seen = scene.eval();
        expect_state(
            label,
            &seen,
            State::ReservedTagExact,
            "no execution is recorded",
        )?;
        ensure(
            matches!(&seen.ignored[..], [(_, reason)]
                if reason.contains("a probe record reports publication or credential use")),
            || format!("{label}: ignored as {:?}", seen.ignored),
        )?;
    }
    // The same predicates are ordinary on a publishing packet.
    let mut release = Scene::new(Kind::StableCrates)?;
    release.post_states(&["completed_exact"])?;
    let seen = release.clean_state("release")?;
    expect_state("release", &seen, State::CompletedExact, "furthest")
}

type EditRecord = fn(&mut Json);

fn token() -> String {
    format!("ghp_{}", "Zx9Qw3Er".repeat(5))
}

/// One row: `label | record edit (pointer=json) | comment edit | reason`.
const INVALID_RECORDS: &[&str] = &[
    "edited | - | edited | the record was edited",
    r#"unauthorized author | /issuer={"user_id":42,"login":"mallory"} | mallory | neither a policy authorizer nor a packet executor"#,
    "issuer id mismatch | - | operator id | not the record's named issuer",
    "issuer login mismatch | - | renamed | not the record's named issuer",
    r#"authorizer renamed | /issuer/login="Renamed" | renamed | no longer has the policy login"#,
    "pasted credential | - | token | credential-shaped value (github_token); value withheld",
    r#"another repository | /repository/name="EffortlessMetrics/other" | - | another repository or record issue"#,
    "another repository id | /repository/id=7 | - | another repository or record issue",
    "another record issue | /record/issue=1 | - | another repository or record issue",
    "posted on another issue | - | issue | not on the packet's record issue",
    "no channels | /channels=[] | - | channels: a result is required",
    r#"extra channel | /channels=[{"channel":"crates_io","result":"completed_exact"},{"channel":"npm","result":"completed_exact"}] | - | channels: a result is required"#,
    r#"aggregate overstated | /channels/0/result="failed_terminal" | - | aggregate disagrees"#,
    r#"aggregate understated | /aggregate="failed_terminal" | - | aggregate disagrees"#,
    r#"dated before the packet | /created_at="2026-11-20T23:59:59Z" | - | dated before the packet"#,
    r#"tag on a continuation | /tag_object="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" | - | tag_object: required exactly"#,
    "noncanonical | - | spaced | not canonical JSON",
    "two markers | - | marker | exactly one release-authorization marker",
];

fn edit_record(record: &mut Json, edit: &str) -> Result<(), String> {
    let Some((pointer, value)) = edit.split_once('=') else {
        return ensure(edit == "-", || format!("`{edit}` is not pointer=json"));
    };
    let value = serde_json::from_str(value).map_err(|e| format!("{edit}: {e}"))?;
    let slot = record.pointer_mut(pointer);
    *slot.ok_or_else(|| format!("{pointer}: fixture field missing"))? = value;
    Ok(())
}

fn edit_comment(comment: &mut CommentObservation, edit: &str) -> Result<(), String> {
    match edit {
        "-" => {}
        "edited" => comment.updated_at = "2026-11-21T06:00:01Z".to_string(),
        "mallory" => (comment.author_id, comment.author_login) = (42, "mallory".to_string()),
        "operator id" => comment.author_id = OPERATOR_ID,
        "renamed" => comment.author_login = "Renamed".to_string(),
        "token" => comment.body.push_str(&token()),
        "issue" => comment.issue = 1,
        "spaced" => {
            comment.body = comment
                .body
                .replacen("{\"aggregate\"", "{ \"aggregate\"", 1)
        }
        "marker" => comment.body.push_str(CONSUMPTION_MARKER),
        _ => return Err(format!("unknown comment edit `{edit}`")),
    }
    Ok(())
}

#[test]
fn release_authorization_consumption_invalid_records_change_nothing() -> Result<(), String> {
    let valid = |scene: &Scene| body(&scene.record("consumed"));
    for row in INVALID_RECORDS {
        let [label, record_edit, comment_edit, needle] = cells(row)?;
        let mut scene = Scene::new(Kind::StableCrates)?;
        let mut record = scene.record("consumed");
        edit_record(&mut record, record_edit)?;
        let attempt = body(&record)?;
        ensure(attempt.contains(&scene.packet.authorization_id), || {
            format!("{label}: the attempt does not name this authorization")
        })?;
        let comment = scene.post(attempt);
        let unedited = comment.clone();
        edit_comment(comment, comment_edit)?;
        ensure(record_edit != "-" || *comment != unedited, || {
            format!("{label}: the attempt is identical to a valid record")
        })?;
        let id = comment.id;
        let alone = scene.eval();
        expect_state(label, &alone, State::Unused, "no reservation")?;
        ensure(
            alone.records.is_empty()
                && matches!(&alone.ignored[..], [(seen, reason)] if *seen == id && reason.contains(needle)),
            || {
                format!(
                    "{label}: ignored as {:?}, expected `{needle}`",
                    alone.ignored
                )
            },
        )?;
        ensure(!format!("{alone:?}").contains(&token()), || {
            format!("{label}: a credential was echoed")
        })?;
        // Beside a valid record it neither adds to nor removes from the result.
        let real = valid(&scene)?;
        scene.post(real);
        let both = scene.eval();
        expect_state(label, &both, State::Consumed, "furthest")?;
        ensure(
            both.records.len() == 1 && both.ignored == alone.ignored,
            || format!("{label}: the invalid record changed a valid result"),
        )?;
    }
    // Discriminating positives: the unedited record counts, and so does one
    // written by a packet executor who is not a policy authorizer.
    let mut scene = Scene::new(Kind::StableCrates)?;
    let mut record = scene.record("consumed");
    record["issuer"] = json!({"user_id": OPERATOR_ID, "login": OPERATOR});
    let comment = scene.post(body(&record)?);
    (comment.author_id, comment.author_login) = (OPERATOR_ID, OPERATOR.to_string());
    let seen = scene.clean_state("executor")?;
    expect_state("executor", &seen, State::Consumed, "furthest")
}

#[test]
fn release_authorization_consumption_other_authorization_is_not_listed() -> Result<(), String> {
    let mut scene = Scene::new(Kind::StableCrates)?;
    let mut record = scene.record("consumed");
    record["authorization_id"] = json!(sha('d'));
    let foreign = body(&record)?;
    ConsumptionRecord::parse(block(&foreign)?.as_bytes())?;
    scene.post(foreign.clone());
    // Not even a defective record of another authorization is this packet's.
    scene.post(foreign).updated_at = "2026-11-21T09:00:00Z".to_string();
    scene.post("Consumed, trust me.".to_string());
    let seen = scene.clean_state("foreign")?;
    expect_state("foreign", &seen, State::Unused, "no reservation")?;
    ensure(seen.records.is_empty(), || {
        "a foreign record counted".to_string()
    })?;
    // The same comments with this packet's id do count.
    scene.post_states(&["consumed"])?;
    expect_state(
        "own",
        &scene.clean_state("own")?,
        State::Consumed,
        "furthest",
    )
}

#[test]
fn release_authorization_consumption_disagreeing_sources_conflict() -> Result<(), String> {
    let terminal: [(&[&str], State, &str); 4] = [
        (&["completed_exact"], State::CompletedExact, "furthest"),
        (
            &["completed_exact", "consumed"],
            State::Consumed,
            "furthest",
        ),
        (
            &["completed_exact", "failed_terminal"],
            State::Conflict,
            "disagree on the terminal result",
        ),
        (
            &["failed_terminal", "consumed"],
            State::Conflict,
            "disagree on the terminal result",
        ),
    ];
    for (specs, state, needle) in terminal {
        let mut scene = Scene::new(Kind::StableCrates)?;
        scene.post_states(specs)?;
        let seen = scene.clean_state(needle)?;
        expect_state(&format!("{specs:?}"), &seen, state, needle)?;
        ensure(seen.records.len() == specs.len(), || {
            format!("{specs:?}: a disagreeing record was dropped instead of reported")
        })?;
    }
    for (object, state, needle) in [
        (tag(), State::CompletedExact, "furthest"),
        (oid('f'), State::Conflict, "names another tag object"),
    ] {
        let mut scene = Scene::new(Kind::StableGithub)?;
        let mut record = scene.record("completed_exact");
        record["tag_object"] = json!(object);
        scene.post(body(&record)?);
        expect_state(&object, &scene.clean_state(&object)?, state, needle)?;
    }
    Ok(())
}

#[test]
fn release_authorization_consumption_enumeration_order_is_irrelevant() -> Result<(), String> {
    let mut scene = Scene::new(Kind::Probe)?;
    scene.post_states(&["execution_started", "completed_exact", "cleanup_pending"])?;
    scene.post_states(&["completed_exact"])?;
    let edited = body(&scene.record("consumed"))?;
    scene.post(edited).updated_at = "2026-11-21T09:00:00Z".to_string();
    let unauthorized = body(&scene.record("failed_terminal"))?;
    scene.post(unauthorized).author_id = 42;
    let first = scene.eval();
    expect_state("mixed", &first, State::CleanupPending, "furthest")?;
    ensure(first.records.len() == 3 && first.ignored.len() == 2, || {
        format!("unexpected baseline {first:?}")
    })?;
    for turn in 0..scene.comments.len() {
        scene.comments.rotate_left(1);
        let mut reversed = scene.comments.clone();
        reversed.reverse();
        for order in [scene.comments.clone(), reversed] {
            let expected = tag();
            let seen = state_of(
                Ok(&order),
                &scene.policy,
                &scene.packet,
                Some(&expected),
                &scene.remote,
            );
            ensure(seen == first && seen.json() == first.json(), || {
                format!("rotation {turn} changed the result")
            })?;
        }
    }
    Ok(())
}

#[test]
fn release_authorization_consumption_only_the_canonical_closed_record_parses() -> Result<(), String>
{
    let scene = Scene::new(Kind::StableGithub)?;
    let record = scene.record("completed_exact");
    let rendered = body(&record)?;
    let canonical = block(&rendered)?;
    ConsumptionRecord::parse(canonical.as_bytes())?;
    let variants: [(&str, String, &str); 5] = [
        (
            "whitespace",
            canonical.replacen("\":", "\": ", 1),
            "not canonical JSON",
        ),
        (
            "trailing newline",
            format!("{canonical}\n"),
            "not canonical JSON",
        ),
        (
            "duplicate key",
            canonical.replacen(
                "{\"aggregate\"",
                "{\"aggregate\":\"pending\",\"aggregate\"",
                1,
            ),
            "not canonical JSON",
        ),
        (
            "tampered field",
            canonical.replacen("\"run_id\":4711", "\"run_id\":4712", 1),
            "consumption_id does not match",
        ),
        (
            "string boolean",
            canonical.replacen(
                "\"publication_performed\":true",
                "\"publication_performed\":\"true\"",
                1,
            ),
            "expected true or false",
        ),
    ];
    for (label, bytes, needle) in variants {
        ensure(bytes != canonical, || {
            format!("{label}: the variant did not change the bytes")
        })?;
        refused(label, ConsumptionRecord::parse(bytes.as_bytes()), needle)?;
    }
    let closed: [(&str, EditRecord, &str); 7] = [
        (
            "extra field",
            |r| r["note"] = json!("x"),
            "$.note: unknown field",
        ),
        (
            "extra nested field",
            |r| r["credentials"]["token"] = json!("x"),
            "$.credentials.token: unknown field",
        ),
        (
            "missing field",
            |r| {
                r.as_object_mut().map(|map| map.remove("run_id"));
            },
            "$.run_id: required field is missing",
        ),
        (
            "carried id",
            |r| r["consumption_id"] = json!(sha('1')),
            "must not carry consumption_id",
        ),
        (
            "repeated channel",
            |r| r["channels"] = json!([r["channels"][0].clone(), r["channels"][0].clone()]),
            "one entry per channel, ascending",
        ),
        (
            "completed state with a failed result",
            |r| r["aggregate"] = json!("failed_terminal"),
            "completed_exact is claimed",
        ),
        (
            "pending result",
            |r| r["aggregate"] = json!("pending"),
            "pending exactly while",
        ),
    ];
    for (label, edit, needle) in closed {
        let mut record = record.clone();
        edit(&mut record);
        refused(label, body(&record), needle)?;
    }
    Ok(())
}

// A rendered comment is public and permanent, so a value never renders.
#[test]
fn release_authorization_consumption_draft_secrets_do_not_render() -> Result<(), String> {
    let scene = Scene::new(Kind::StableCrates)?;
    let mut record = scene.record("consumed");
    let (_, comment) = render_consumption(record.to_string().as_bytes())?;
    ensure(comment.starts_with(CONSUMPTION_MARKER), || {
        "no marker".to_string()
    })?;
    record["issuer"]["login"] = json!(token());
    match body(&record) {
        Err(error) if error.contains("credential-shaped") && !error.contains(&token()) => Ok(()),
        Err(error) => Err(format!("unexpected refusal: {error}")),
        Ok(_) => Err("a consumption record carrying a token was rendered".to_string()),
    }
}
