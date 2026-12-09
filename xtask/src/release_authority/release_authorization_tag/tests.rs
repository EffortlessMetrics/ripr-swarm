//! Annotated tag and pre-event controls (ripr#1652), against local bare
//! remotes. Nothing here reaches a network remote. The numbered comments are
//! the ripr#1652 negative controls.

use std::cell::Cell;
use std::path::PathBuf;

use serde_json::Value as Json;

use super::super::release_authorization_consumption::{Consumption, RemoteTag, State};
use super::super::release_authorization_event::{Envelope, Outcome};
use super::super::release_authorization_packet::tests::{
    ISSUER_ID, Kind, RECORD_ISSUE, REPOSITORY, REPOSITORY_ID, draft, oid, seal,
};
use super::super::release_authorization_packet::{Packet, Profile};
use super::super::release_authorization_record::Locator;
use super::*;

fn locator() -> Locator {
    Locator {
        repository_id: REPOSITORY_ID,
        repository_name: REPOSITORY.to_string(),
        issue: RECORD_ISSUE,
        comment_id: 9001,
        body_sha256: "ab".repeat(32),
    }
}

/// A repository with one commit, and an empty bare repository to push to.
pub(crate) struct Sandbox {
    pub(crate) git: Git,
    remote: PathBuf,
    commit: String,
    tree: String,
}

pub(crate) fn sandbox(label: &str) -> Result<Sandbox, String> {
    let root = crate::tests::temp_dir(label);
    let (work, remote) = (root.join("control"), root.join("remote.git"));
    for dir in [&work, &remote] {
        std::fs::create_dir(dir).map_err(|e| e.to_string())?;
    }
    let git = Git::new(&work);
    let must = |git: &Git, args: &[&str]| -> Result<String, String> {
        git.text(args, None)?
            .ok_or_else(|| format!("git {args:?} failed in the sandbox"))
    };
    must(&Git::new(&remote), &["init", "--quiet", "--bare"])?;
    must(&git, &["init", "--quiet"])?;
    must(
        &git,
        &[
            "-c",
            "user.name=sandbox",
            "-c",
            "user.email=sandbox@ripr.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "candidate",
        ],
    )?;
    let commit = must(&git, &["rev-parse", "HEAD"])?;
    let tree = git
        .tree_of(&commit)?
        .ok_or("the sandbox commit has no tree")?;
    Ok(Sandbox {
        git,
        remote,
        commit,
        tree,
    })
}

impl Sandbox {
    fn remote(&self) -> String {
        self.remote.display().to_string()
    }

    /// Points `full_ref` at `oid` in the control repository.
    pub(crate) fn point(&self, full_ref: &str, oid: &str) -> Result<(), String> {
        self.git
            .text(&["update-ref", full_ref, oid], None)?
            .map(|_| ())
            .ok_or_else(|| format!("could not point {full_ref} at {oid}"))
    }

    /// The packet of `kind`, authorized for this sandbox's commit and tree.
    pub(crate) fn packet(&self, kind: Kind) -> Result<Packet, String> {
        let mut draft = draft(kind);
        draft["source"]["commit"] = Json::String(self.commit.clone());
        draft["source"]["tree"] = Json::String(self.tree.clone());
        Packet::parse(&seal(&draft)?)
    }
}

struct Derived {
    packet: Packet,
    envelope: Envelope,
    bytes: Vec<u8>,
    full_ref: String,
}

fn derived(packet: Packet) -> Result<Derived, String> {
    let envelope = Envelope::derive(&packet, &locator())?;
    let bytes = tag_object_bytes(&packet, &envelope)?;
    let full_ref = packet.event_ref.clone().ok_or("not tag-backed")?;
    Ok(Derived {
        packet,
        envelope,
        bytes,
        full_ref,
    })
}

// 10: the tag object is a pure function of the packet, so two controllers
// build the same object and one no-force ref has exactly one winner.
#[test]
fn release_authorization_tag_object_is_derived_and_has_one_winner() -> Result<(), String> {
    let sandbox = sandbox("release-authority-tag-winner")?;
    let tag = derived(sandbox.packet(Kind::StableGithub)?)?;
    let planned = sandbox.git.hash_tag(&tag.bytes, false)?;
    if sandbox.git.tree_of(&sandbox.tree)?.is_some() {
        return Err("a tree id passed as the candidate commit".to_string());
    }
    if sandbox.git.remote_tag(&sandbox.remote(), &tag.full_ref) != RemoteTag::Absent {
        return Err("the sandbox remote already holds the tag".to_string());
    }
    // Planning wrote nothing: the object is not in the store yet.
    if sandbox
        .git
        .text(&["cat-file", "-e", &planned], None)?
        .is_some()
    {
        return Err("planning a tag wrote the tag object".to_string());
    }
    let written = sandbox.git.hash_tag(&tag.bytes, true)?;
    if written != planned {
        return Err("the written object is not the planned object".to_string());
    }
    match sandbox
        .git
        .push_exact(&sandbox.remote(), &planned, &tag.full_ref)
    {
        PushResult::Created => {}
        other => return Err(format!("first push: {other:?}")),
    }
    match sandbox
        .git
        .push_exact(&sandbox.remote(), &planned, &tag.full_ref)
    {
        PushResult::AlreadyExact => {}
        other => return Err(format!("second identical push: {other:?}")),
    }
    if sandbox.git.remote_tag(&sandbox.remote(), &tag.full_ref)
        != RemoteTag::Present(planned.clone())
    {
        return Err("the remote does not hold the planned object".to_string());
    }
    // What the remote stored is byte for byte the derived annotated object.
    let stored = Git::new(&sandbox.remote).run(
        &["cat-file", "tag", planned.as_str()].map(str::to_string),
        None,
    )?;
    if stored != (true, tag_object_bytes(&tag.packet, &tag.envelope)?) {
        return Err("the stored tag is not the derived object".to_string());
    }
    Ok(())
}

// 9, 12: one exact refspec; an existing other object is never replaced.
#[test]
fn release_authorization_tag_push_is_one_exact_no_force_refspec() -> Result<(), String> {
    let object = oid('a');
    let argv = push_argv("origin", &object, "refs/tags/v0.11.0")?;
    let refspec = format!("{object}:refs/tags/v0.11.0");
    let expected = [
        "-c",
        "core.hooksPath=/dev/null",
        "push",
        "--porcelain",
        "--no-signed",
        "--no-follow-tags",
        "--no-recurse-submodules",
        "origin",
        refspec.as_str(),
    ];
    if argv != expected {
        return Err(format!("push argv is {argv:?}"));
    }
    if argv
        .iter()
        .any(|part| part.contains("force") || part.starts_with('+') || part == "--tags")
    {
        return Err("the push argv can force or widen".to_string());
    }
    for (remote, object, full_ref) in [
        ("origin", object.as_str(), "refs/heads/main"),
        ("origin", object.as_str(), "refs/tags/*"),
        ("origin", object.as_str(), "refs/tags/v1 refs/tags/v2"),
        ("origin", object.as_str(), "+refs/tags/v0.11.0"),
        ("origin", object.as_str(), "refs/tags/"),
        ("origin", object.as_str(), "refs/tags/a..b"),
        ("origin", object.as_str(), "refs/tags/-x"),
        ("origin", "", "refs/tags/v0.11.0"),
        ("origin", "HEAD", "refs/tags/v0.11.0"),
        ("--mirror", object.as_str(), "refs/tags/v0.11.0"),
        ("", object.as_str(), "refs/tags/v0.11.0"),
    ] {
        if push_argv(remote, object, full_ref).is_ok() {
            return Err(format!("accepted `{remote}` `{object}:{full_ref}`"));
        }
    }

    // A tag that already exists as another object is refused, not moved.
    let sandbox = sandbox("release-authority-tag-no-clobber")?;
    let tag = derived(sandbox.packet(Kind::StableGithub)?)?;
    let squatter = format!(
        "object {}\ntype commit\ntag v0.11.0\ntagger someone <s@ripr.invalid> 1 +0000\n\nmine\n",
        sandbox.commit
    );
    let squatting = sandbox.git.hash_tag(squatter.as_bytes(), true)?;
    match sandbox
        .git
        .push_exact(&sandbox.remote(), &squatting, &tag.full_ref)
    {
        PushResult::Created => {}
        other => return Err(format!("could not stage the conflicting tag: {other:?}")),
    }
    let planned = sandbox.git.hash_tag(&tag.bytes, true)?;
    match sandbox
        .git
        .push_exact(&sandbox.remote(), &planned, &tag.full_ref)
    {
        PushResult::Refused(_) => {}
        other => return Err(format!("a conflicting tag was not refused: {other:?}")),
    }
    if sandbox.git.remote_tag(&sandbox.remote(), &tag.full_ref) != RemoteTag::Present(squatting) {
        return Err("the existing tag was moved".to_string());
    }
    Ok(())
}

// An unreadable remote is never an absent tag.
#[test]
fn release_authorization_tag_unreadable_remote_is_not_absent() -> Result<(), String> {
    let sandbox = sandbox("release-authority-tag-unreadable")?;
    let name = "refs/tags/v0.11.0";
    if sandbox.git.remote_tag(&sandbox.remote(), name) != RemoteTag::Absent {
        return Err("an empty remote did not read as absent".to_string());
    }
    for remote in [
        "-upload-pack=x".to_string(),
        String::new(),
        sandbox.remote.join("missing").display().to_string(),
    ] {
        if !matches!(
            sandbox.git.remote_tag(&remote, name),
            RemoteTag::Unavailable(_)
        ) {
            return Err(format!("`{remote}` was not reported unavailable"));
        }
    }
    Ok(())
}

// 1: a lightweight tag is not an annotated tag, whatever its name.
#[test]
fn release_authorization_tag_lightweight_and_malformed_objects_are_not_tags() -> Result<(), String>
{
    let sandbox = sandbox("release-authority-tag-lightweight")?;
    let name = "refs/tags/v0.11.0";
    if sandbox.git.read_tag(name) != TagRead::Missing {
        return Err("an absent ref was read as something".to_string());
    }
    sandbox
        .git
        .text(&["update-ref", name, &sandbox.commit], None)?
        .ok_or("could not create the lightweight tag")?;
    match sandbox.git.read_tag(name) {
        TagRead::Lightweight(kind) if kind == "commit" => {}
        other => return Err(format!("a lightweight tag read as {other:?}")),
    }
    if sandbox.git.remote_tag("-upload-pack=x", name) == RemoteTag::Absent
        || sandbox
            .git
            .remote_tag(&sandbox.remote.join("missing").display().to_string(), name)
            == RemoteTag::Absent
    {
        return Err("an unreadable remote was reported as an absent tag".to_string());
    }

    let good = "object 1\ntype commit\ntag v1\ntagger t 1 +0000\n\nmessage\n";
    parse_tag_object("x", good.as_bytes())?;
    for (label, bytes) in [
        (
            "extra header",
            good.replacen("tagger", "gpgsig x\ntagger", 1),
        ),
        (
            "repeated header",
            good.replacen("tag v1", "tag v1\ntag v2", 1),
        ),
        ("missing tagger", good.replacen("tagger t 1 +0000\n", "", 1)),
        ("no message separator", good.replacen("\n\n", "\n", 1)),
    ] {
        if parse_tag_object("x", bytes.as_bytes()).is_ok() {
            return Err(format!("{label}: accepted"));
        }
    }
    Ok(())
}

struct Scene {
    tag: Derived,
    expected: String,
    disposition: &'static str,
    admits: bool,
    clean: Result<bool, String>,
    head: Result<Option<String>, String>,
    bound: Result<bool, String>,
    tree: Result<Option<String>, String>,
    executor: u64,
    consumption: Consumption,
    remote: RemoteTag,
}

fn scene(kind: Kind) -> Result<Scene, String> {
    let tag = derived(Packet::parse(&seal(&draft(kind))?)?)?;
    let tree = tag.packet.source_tree.clone();
    let head = tag.packet.workflow_commit.clone();
    Ok(Scene {
        tag,
        expected: oid('e'),
        disposition: "authorized",
        admits: true,
        clean: Ok(true),
        head: Ok(Some(head)),
        bound: Ok(true),
        tree: Ok(Some(tree)),
        executor: ISSUER_ID,
        consumption: Consumption {
            state: State::Unused,
            detail: "no reservation or consumption record".to_string(),
            records: Vec::new(),
            ignored: Vec::new(),
        },
        remote: RemoteTag::Absent,
    })
}

impl Scene {
    fn state(mut self, state: State) -> Self {
        self.consumption.state = state;
        self
    }

    /// Runs the decision. `push` is what the remote would answer; `None`
    /// plans without pushing. Returns the receipt and the number of pushes.
    fn run(&self, push: Option<PushResult>) -> (PreEventReceipt, usize) {
        let pushes = Cell::new(0);
        let pusher = |_: &str, _: &str| {
            pushes.set(pushes.get() + 1);
            push.clone().unwrap_or(PushResult::Created)
        };
        let seen = PreEvent {
            packet: Some(&self.tag.packet),
            record_receipt_id: "sha256:receipt",
            record_disposition: self.disposition,
            record_admits: self.admits,
            envelope: Some(&self.tag.envelope),
            expected_tag_object: Some(&self.expected),
            remote_bound: self.bound.clone(),
            checkout_clean: self.clean.clone(),
            checkout_head: self.head.clone(),
            candidate_tree: self.tree.clone(),
            executor_id: self.executor,
            consumption: &self.consumption,
            remote: &self.remote,
        };
        let receipt = prepare_tag(&seen, push.is_some().then_some(&pusher));
        (receipt, pushes.get())
    }

    fn verdict(
        &self,
        label: &str,
        push: Option<PushResult>,
        outcome: Outcome,
        check: &str,
        pushes: usize,
    ) -> Result<PreEventReceipt, String> {
        let (receipt, pushed) = self.run(push);
        let state = receipt.value["checks"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["id"] == check)
            .and_then(|entry| entry["state"].as_str())
            .unwrap_or("absent")
            .to_string();
        let expected_state = match outcome {
            Outcome::Rejected => "rejected",
            Outcome::Unavailable => "unavailable",
            Outcome::Admitted | Outcome::VerifyOnly => "passed",
        };
        if receipt.outcome != outcome || state != expected_state || pushed != pushes {
            return Err(format!(
                "{label}: {} with {check}={state} after {pushed} pushes; expected {} with \
                 {check}={expected_state} after {pushes}. reasons: {}",
                receipt.outcome.as_str(),
                outcome.as_str(),
                receipt.value["reasons"]
            ));
        }
        if receipt.pushed != (pushed == 1 && outcome == Outcome::Admitted) {
            return Err(format!("{label}: the receipt misreports the push"));
        }
        Ok(receipt)
    }
}

#[test]
fn release_authorization_tag_prepare_plans_then_pushes_exactly_once() -> Result<(), String> {
    let scene = scene(Kind::StableGithub)?;
    let plan = scene.verdict("plan", None, Outcome::Admitted, "remote_ref", 0)?;
    let operation = &plan.value["proposed_operation"];
    let refspec = format!("{}:refs/tags/v0.11.0", scene.expected);
    if plan.value["outcome"] != "ready"
        || operation["refspec"] != refspec.as_str()
        || operation["force"] != false
        || operation["push_requested"] != false
        || operation["pushed"] != false
    {
        return Err(format!("plan receipt: {operation}"));
    }
    let unrelated = plan.value["unrelated_operations"]
        .as_object()
        .ok_or("no unrelated-operation predicates")?;
    if unrelated.len() != 3 || unrelated.values().any(|value| value != false) {
        return Err("an unrelated operation is not false".to_string());
    }
    if plan.value["event_envelope_id"] != scene.tag.envelope.id.as_str()
        || plan.value["authorization_id"] != scene.tag.packet.authorization_id.as_str()
    {
        return Err("the receipt does not carry the derived identities".to_string());
    }
    // 20: the receipt names no credential, although the packet names one.
    if plan.value.to_string().contains("RELEASE_GITHUB_APP_KEY") {
        return Err("the pre-event receipt carries a credential name".to_string());
    }

    let pushed = scene.verdict(
        "push",
        Some(PushResult::Created),
        Outcome::Admitted,
        "push",
        1,
    )?;
    if pushed.value["proposed_operation"]["pushed"] != true {
        return Err("a created tag is not recorded as pushed".to_string());
    }
    // 10: losing the race to an identical object is verify-only, not a push.
    scene.verdict(
        "lost race",
        Some(PushResult::AlreadyExact),
        Outcome::VerifyOnly,
        "push",
        1,
    )?;
    // A failed push is not a reservation.
    scene.verdict(
        "refused push",
        Some(PushResult::Refused("remote said no".to_string())),
        Outcome::Rejected,
        "push",
        1,
    )?;
    Ok(())
}

// The remote is the packet's repository only when every fetch and push URL,
// after rewriting, names it: a diverging push URL would let the absence read
// and the push address two repositories.
#[test]
fn release_authorization_tag_remote_must_be_the_packets_repository() -> Result<(), String> {
    for (url, named) in [
        ("https://github.com/acme/ripr", true),
        ("https://github.com/acme/ripr.git", true),
        ("git@github.com:acme/ripr.git", true),
        ("ssh://git@github.com/acme/ripr", true),
        ("https://github.com/acme/ripr-fork.git", false),
        ("https://github.com/other/ripr", false),
        ("https://github.com.evil.example/acme/ripr", false),
        ("https://example.com/acme/ripr", false),
        ("/tmp/acme/ripr", false),
    ] {
        if names_repository(url, "acme/ripr") != named {
            return Err(format!("{url}: expected {named}"));
        }
    }
    let sandbox = sandbox("release-authority-tag-remote-identity")?;
    let git = &sandbox.git;
    let set = |args: &[&str]| -> Result<(), String> {
        git.text(args, None)?
            .map(|_| ())
            .ok_or_else(|| format!("git {args:?} failed"))
    };
    let canonical = "https://github.com/acme/ripr.git";
    set(&["remote", "add", "origin", canonical])?;
    let bound = || git.remote_is("origin", "acme/ripr");
    if !bound()?
        || git.remote_is("origin", "acme/other")?
        || git.remote_is(canonical, "acme/ripr")?
    {
        return Err("a configured canonical remote, and only that, is bound".to_string());
    }
    set(&[
        "remote",
        "set-url",
        "--push",
        "origin",
        "https://github.com/evil/ripr.git",
    ])?;
    if bound()? {
        return Err("a diverging push URL was accepted".to_string());
    }
    // Git applies `pushInsteadOf` only to a remote without an explicit push URL.
    set(&["config", "--unset", "remote.origin.pushurl"])?;
    if !bound()? {
        return Err("the canonical remote stopped being bound".to_string());
    }
    set(&[
        "config",
        "url.https://example.com/.pushInsteadOf",
        "https://github.com/",
    ])?;
    if bound()? {
        return Err("a pushInsteadOf rewrite was accepted".to_string());
    }
    Ok(())
}

// Every refusal happens before the push closure is ever called.
#[test]
fn release_authorization_tag_prepare_refuses_before_any_push() -> Result<(), String> {
    type Edit = fn(Scene) -> Scene;
    let push = || Some(PushResult::Created);
    let cases: [(&str, Kind, Edit, Outcome, &str); 20] = [
        (
            "remote of another repository or a diverging push URL",
            Kind::StableGithub,
            |mut s| {
                s.bound = Ok(false);
                s
            },
            Outcome::Rejected,
            "remote_identity",
        ),
        (
            "unreadable remote configuration",
            Kind::StableGithub,
            |mut s| {
                s.bound = Err("git timed out".to_string());
                s
            },
            Outcome::Unavailable,
            "remote_identity",
        ),
        (
            "clean checkout of another commit",
            Kind::StableGithub,
            |mut s| {
                s.head = Ok(Some(oid('7')));
                s
            },
            Outcome::Rejected,
            "control_checkout",
        ),
        (
            "record not authorized",
            Kind::StableGithub,
            |mut s| {
                (s.disposition, s.admits) = ("expired", false);
                s
            },
            Outcome::Rejected,
            "record_authorized",
        ),
        (
            "authorized only in a replay",
            Kind::StableGithub,
            |mut s| {
                s.admits = false;
                s
            },
            Outcome::Rejected,
            "record_authorized",
        ),
        (
            "record unavailable",
            Kind::StableGithub,
            |mut s| {
                (s.disposition, s.admits) = ("unavailable", false);
                s
            },
            Outcome::Unavailable,
            "record_authorized",
        ),
        (
            "continuation packet",
            Kind::StableCrates,
            |s| s,
            Outcome::Rejected,
            "tag_backed_packet",
        ),
        (
            "dirty control checkout",
            Kind::StableGithub,
            |mut s| {
                s.clean = Ok(false);
                s
            },
            Outcome::Rejected,
            "control_checkout",
        ),
        (
            "unreadable control checkout",
            Kind::StableGithub,
            |mut s| {
                s.clean = Err("git status failed".to_string());
                s
            },
            Outcome::Unavailable,
            "control_checkout",
        ),
        // 4: the candidate commit must have the authorized tree.
        (
            "candidate has another tree",
            Kind::StableGithub,
            |mut s| {
                s.tree = Ok(Some(oid('f')));
                s
            },
            Outcome::Rejected,
            "candidate_tree",
        ),
        (
            "candidate commit absent",
            Kind::StableGithub,
            |mut s| {
                s.tree = Ok(None);
                s
            },
            Outcome::Rejected,
            "candidate_tree",
        ),
        // 5: the executor must be one the packet allows.
        (
            "executor not allowed",
            Kind::StableGithub,
            |mut s| {
                s.executor = 42;
                s
            },
            Outcome::Rejected,
            "executor",
        ),
        // 17: unknown consumption state is non-green.
        (
            "consumption unavailable",
            Kind::StableGithub,
            |s| s.state(State::Unavailable),
            Outcome::Unavailable,
            "consumption_state",
        ),
        (
            "consumption conflict",
            Kind::StableGithub,
            |s| s.state(State::Conflict),
            Outcome::Rejected,
            "consumption_state",
        ),
        (
            "terminal failure needs a new packet",
            Kind::StableGithub,
            |s| s.state(State::FailedTerminal),
            Outcome::Rejected,
            "consumption_state",
        ),
        // 13, 15: a probe is never re-run, whatever its recorded state.
        (
            "consumed probe",
            Kind::Probe,
            |s| s.state(State::Consumed),
            Outcome::Rejected,
            "consumption_state",
        ),
        (
            "reserved probe",
            Kind::Probe,
            |mut s| {
                s.remote = RemoteTag::Present(s.expected.clone());
                s.state(State::ReservedTagExact)
            },
            Outcome::Rejected,
            "consumption_state",
        ),
        // 12: another object at the ref is never replaced.
        (
            "tag exists as another object",
            Kind::StableGithub,
            |mut s| {
                s.remote = RemoteTag::Present(oid('0'));
                s
            },
            Outcome::Rejected,
            "remote_ref",
        ),
        (
            "remote unavailable",
            Kind::StableGithub,
            |mut s| {
                s.remote = RemoteTag::Unavailable("ls-remote failed".to_string());
                s
            },
            Outcome::Unavailable,
            "remote_ref",
        ),
        (
            "execution recorded but the tag is gone",
            Kind::StableGithub,
            |s| s.state(State::CompletedExact),
            Outcome::Rejected,
            "remote_ref",
        ),
    ];
    for (label, kind, edit, outcome, check) in cases {
        let baseline = scene(Kind::StableGithub)?;
        baseline.verdict("baseline", push(), Outcome::Admitted, "push", 1)?;
        let scene = if kind == Kind::StableCrates {
            // A continuation derives no tag; the control passes none.
            let packet = Packet::parse(&seal(&draft(kind))?)?;
            if packet.profile != Profile::StableCore || packet.event_ref.is_some() {
                return Err("the continuation control is tag-backed".to_string());
            }
            let mut tagged = scene(Kind::StableGithub)?;
            tagged.tag.packet = packet;
            tagged
        } else {
            edit(scene(kind)?)
        };
        scene.verdict(label, push(), outcome, check, 0)?;
    }
    Ok(())
}

// 11: an exact existing tag makes a repeat verify-only and pushes nothing.
#[test]
fn release_authorization_tag_exact_existing_state_is_verify_only() -> Result<(), String> {
    for state in [
        State::ReservedTagExact,
        State::ExecutionStarted,
        State::CompletedExact,
        State::Consumed,
    ] {
        let mut scene = scene(Kind::StableGithub)?.state(state);
        scene.remote = RemoteTag::Present(scene.expected.clone());
        let receipt = scene.verdict(
            state.as_str(),
            Some(PushResult::Created),
            Outcome::VerifyOnly,
            "remote_ref",
            0,
        )?;
        if receipt.value["outcome"] != "verify_only" {
            return Err(format!("{}: {}", state.as_str(), receipt.value["outcome"]));
        }
    }
    Ok(())
}

// A replay or a workflow run can plan, and can never push.
#[test]
fn release_authorization_tag_push_is_refused_for_replays_and_workflow_runs() {
    use super::super::event_commands::push_requested;
    assert_eq!(push_requested(None, false, false), Ok(false));
    assert_eq!(push_requested(None, true, true), Ok(false));
    assert_eq!(push_requested(Some("exact-tag"), false, false), Ok(true));
    for (value, fixture, workflow_run, needle) in [
        (Some("exact-tag"), true, false, "--fixture"),
        (Some("exact-tag"), false, true, "workflow run"),
        (Some("exact-tag"), true, true, "--fixture"),
        (Some("all"), false, false, "exactly the value"),
        (Some(""), false, false, "exactly the value"),
        (Some("--force"), false, false, "exactly the value"),
    ] {
        let refused = push_requested(value, fixture, workflow_run);
        assert!(
            refused.as_ref().is_err_and(|error| error.contains(needle)),
            "{value:?} {fixture} {workflow_run}: {refused:?}"
        );
    }
}

// Review repair: the workflow file and the authorizer policy are read from a
// commit object, so an edited working tree cannot stand in for the commit.
#[test]
fn release_authorization_tag_files_are_read_from_the_commit_not_the_checkout() -> Result<(), String>
{
    let sandbox = sandbox("release-authorization-commit-read")?;
    let must = |args: &[&str]| -> Result<String, String> {
        sandbox
            .git
            .text(args, None)?
            .ok_or_else(|| format!("git {args:?} failed in the sandbox"))
    };
    let file = sandbox.git.dir.join("policy.toml");
    std::fs::write(&file, "committed\n").map_err(|e| e.to_string())?;
    must(&["add", "policy.toml"])?;
    must(&[
        "-c",
        "user.name=sandbox",
        "-c",
        "user.email=sandbox@ripr.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "-m",
        "policy",
    ])?;
    let commit = must(&["rev-parse", "HEAD"])?;
    let committed_blob = must(&["rev-parse", "HEAD:policy.toml"])?;

    // The checkout now disagrees with the commit, staged and unstaged.
    std::fs::write(&file, "edited in the working tree\n").map_err(|e| e.to_string())?;
    must(&["add", "policy.toml"])?;
    assert_eq!(
        sandbox.git.blob_at(&commit, "policy.toml")?,
        Some(committed_blob)
    );
    assert_eq!(
        sandbox.git.file_at(&commit, "policy.toml")?,
        Some(b"committed\n".to_vec())
    );

    // The earlier commit has no such file; neither does an absent commit, and
    // nothing but a full object id is resolved.
    assert_eq!(sandbox.git.blob_at(&sandbox.commit, "policy.toml")?, None);
    assert_eq!(sandbox.git.file_at(&sandbox.commit, "policy.toml")?, None);
    assert_eq!(sandbox.git.blob_at(&oid('9'), "policy.toml")?, None);
    for not_an_id in ["HEAD", "", "--all", &commit[..12]] {
        assert_eq!(
            sandbox.git.blob_at(not_an_id, "policy.toml")?,
            None,
            "{not_an_id}"
        );
    }
    // A directory in the commit's tree is not a file.
    assert_eq!(sandbox.git.file_at(&commit, "")?, None);
    Ok(())
}
