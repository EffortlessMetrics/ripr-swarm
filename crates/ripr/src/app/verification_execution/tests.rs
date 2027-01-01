#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use crate::agent::command_specs::agent_verify_command_spec;

/// Build a canonical producer-shaped envelope for `displays`.
///
/// This mirrors `output::agent_seam_packets::gap_record_command_specs_json`
/// — `command_specs.verify` is an array derived from
/// `verification_commands` — so the fixture cannot drift into a shape the
/// producer never emits.
///
/// `root` is the selected root the producer bound its displays to and the
/// consumer recovers them against (#3999).
fn producer_envelope(root: &Path, displays: &[String], headline: &str) -> Value {
    let verify = displays
        .iter()
        .filter_map(|display| agent_command_spec_from_display(display, root))
        .collect::<Vec<_>>();
    serde_json::json!({
        "schema_version": PACKET_SCHEMA_VERSION,
        "packets_total": 1,
        "packets": [{
            "verify_command": headline,
            "verification_commands": displays,
            "command_specs": {"verify": verify, "receipt": []},
        }],
    })
}

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(label: &str) -> Result<Self, String> {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "ripr-vexec-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        let path = path.canonicalize().map_err(|error| error.to_string())?;
        Ok(Self {
            path: normalize(&path),
        })
    }

    /// The selected root as a producer binds it into a display.
    fn bound(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    fn write(&self, name: &str, contents: &[u8]) -> Result<(), String> {
        fs::write(self.path.join(name), contents).map_err(|error| error.to_string())
    }

    fn write_packet(&self, name: &str, envelope: &Value) -> Result<PathBuf, String> {
        let bytes = serde_json::to_vec(envelope).map_err(|error| error.to_string())?;
        self.write(name, &bytes)?;
        Ok(self.path.join(name))
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn seeded_root(label: &str) -> Result<TempRoot, String> {
    let root = TempRoot::new(label)?;
    root.write("before.json", b"{}")?;
    root.write("after.json", b"{}")?;
    Ok(root)
}

#[test]
fn digest_is_prefixed_and_stable() {
    assert_eq!(digest(b"secret-canary"), digest(b"secret-canary"));
    assert!(digest(b"secret-canary").starts_with("sha256:"));
}

#[test]
fn accepts_the_canonical_producer_array_shape() -> Result<(), String> {
    let root = seeded_root("accept")?;
    let display =
        agent_verify_command_spec(&root.bound(), "before.json", "after.json", None).display;
    let envelope = producer_envelope(&root.path, std::slice::from_ref(&display), &display);
    let packet = root.write_packet("packet.json", &envelope)?;
    let candidate = validate_packet_route(&root.path, &packet)?;
    assert_eq!(candidate.command_spec.program, "ripr");
    assert_eq!(candidate.declared_before, "before.json");
    assert_eq!(candidate.declared_after, "after.json");
    // Provenance binding is a separate layer, demonstrated end-to-end in
    // `cli_smoke`, where real `ripr check` artifacts exist.
    Ok(())
}

#[test]
fn rejects_a_single_object_verify_spec_the_producer_never_emits() -> Result<(), String> {
    let root = seeded_root("object")?;
    let spec = agent_verify_command_spec(&root.bound(), "before.json", "after.json", None);
    let envelope = serde_json::json!({
        "schema_version": PACKET_SCHEMA_VERSION,
        "packets": [{
            "verify_command": spec.display,
            "verification_commands": [spec.display],
            "command_specs": {"verify": spec},
        }],
    });
    let packet = root.write_packet("packet.json", &envelope)?;
    let error = validate_packet_route(&root.path, &packet)
        .err()
        .ok_or("expected a refusal")?;
    assert_eq!(error.disposition, DISPOSITION_REJECTED);
    assert!(error.reason.contains("must be an array"));
    Ok(())
}

#[test]
fn rejects_caller_authored_typed_spec_not_reproducible_from_displays() -> Result<(), String> {
    let root = seeded_root("forged")?;
    let display =
        agent_verify_command_spec(&root.bound(), "before.json", "after.json", None).display;
    let mut envelope = producer_envelope(&root.path, std::slice::from_ref(&display), &display);
    // Swap the verify route for a receipt route while leaving the display
    // text untouched: the classic borrowed-authority forgery.
    envelope["packets"][0]["command_specs"]["verify"][0]["args"][1] =
        Value::String("receipt".to_string());
    let packet = root.write_packet("packet.json", &envelope)?;
    let error = validate_packet_route(&root.path, &packet)
        .err()
        .ok_or("expected a refusal")?;
    assert!(error.reason.contains("not reproducible"));
    Ok(())
}

#[test]
fn rejects_every_caller_mutated_typed_field() -> Result<(), String> {
    let root = seeded_root("fields")?;
    let display =
        agent_verify_command_spec(&root.bound(), "before.json", "after.json", None).display;
    let mutations: Vec<(&str, Value)> = vec![
        ("program", Value::String("cmd".to_string())),
        ("cwd", Value::String("..".to_string())),
        ("timeout_ms", Value::from(1_u64)),
        ("environment_policy", Value::String("inherit".to_string())),
        ("network_policy", Value::String("allowed".to_string())),
        ("role", Value::String("receipt".to_string())),
        (
            "authority_boundary",
            Value::String("receipt_route_only".to_string()),
        ),
        (
            "execution_mode",
            Value::String("shell_required".to_string()),
        ),
        ("display", Value::String("ripr agent verify".to_string())),
        (
            "command_id",
            Value::String("ripr:agent:receipt".to_string()),
        ),
    ];
    for (field, replacement) in mutations {
        let mut envelope = producer_envelope(&root.path, std::slice::from_ref(&display), &display);
        envelope["packets"][0]["command_specs"]["verify"][0][field] = replacement;
        let packet = root.write_packet(&format!("packet-{field}.json"), &envelope)?;
        let error = validate_packet_route(&root.path, &packet)
            .err()
            .ok_or_else(|| format!("expected a refusal for a mutated {field}"))?;
        assert_eq!(
            error.disposition, DISPOSITION_REJECTED,
            "mutated {field} produced {}",
            error.reason
        );
    }
    Ok(())
}

/// The load-bearing negative result for this module's trust story.
///
/// A caller who mutates *every* duplicated route representation coherently —
/// `verification_commands`, the typed `command_specs.verify`, and the
/// headline `verify_command` — passes the consistency layer, because all of
/// those fields are caller-supplied and therefore agree with each other.
///
/// The provenance layer is what refuses it: the rewritten route points at
/// files that are not provenance-valid repo-exposure producer artifacts, so
/// no route can be recomputed and execution is refused. This is the test
/// that separates "self-consistent" from "producer-owned".
#[test]
fn coherent_whole_packet_mutation_passes_consistency_but_fails_provenance() -> Result<(), String> {
    let root = seeded_root("coherent")?;
    root.write("alt-before.json", b"{}")?;
    root.write("alt-after.json", b"{}")?;
    // A route the producer never emitted, rewritten consistently everywhere.
    let forged = crate::agent::loop_commands::agent_verify_command(
        &root.bound(),
        "alt-before.json",
        "alt-after.json",
        None,
    );
    let envelope = producer_envelope(&root.path, std::slice::from_ref(&forged), &forged);
    let packet = root.write_packet("coherent.json", &envelope)?;
    // Consistency alone cannot tell this apart from a producer packet.
    let candidate = validate_packet_route(&root.path, &packet)?;
    assert!(
        candidate
            .command_spec
            .args
            .iter()
            .any(|arg| arg == "alt-before.json"),
        "the consistency layer sees a well-formed, self-agreeing route"
    );

    // Provenance is what refuses it: these inputs are not producer artifacts.
    let error = validate_packet(&root.path, &packet)
        .err()
        .ok_or("a coherent forgery must be refused by the provenance layer")?;
    assert_eq!(error.disposition, DISPOSITION_REJECTED);
    assert!(
        error.reason.contains("provenance validation"),
        "refusal must name the provenance failure, got: {}",
        error.reason
    );

    // And coherence still cannot buy a different command, a shell, or an
    // escape from the root even before provenance is consulted.
    for escape in [
        crate::agent::loop_commands::agent_verify_command(
            &root.bound(),
            "../outside.json",
            "alt-after.json",
            None,
        ),
        format!("{forged} > written.json"),
        "ripr agent receipt --root . --verify-json alt-before.json --seam-id x --json".to_string(),
    ] {
        let envelope = producer_envelope(&root.path, std::slice::from_ref(&escape), &escape);
        let packet = root.write_packet("escape-attempt.json", &envelope)?;
        assert!(
            validate_packet_route(&root.path, &packet).is_err(),
            "coherent rewriting must not admit {escape}"
        );
    }
    Ok(())
}

#[test]
fn rejects_ambiguous_and_empty_executable_route_sets() -> Result<(), String> {
    let root = seeded_root("ambiguous")?;
    let display =
        agent_verify_command_spec(&root.bound(), "before.json", "after.json", None).display;

    // Two identical executable routes are ambiguous, not "obviously the same".
    let envelope = producer_envelope(&root.path, &[display.clone(), display.clone()], &display);
    let packet = root.write_packet("two.json", &envelope)?;
    let error = validate_packet_route(&root.path, &packet)
        .err()
        .ok_or("expected a refusal for two routes")?;
    assert!(error.reason.contains("exactly one executable verify route"));

    // A redirect route is shell-required, so nothing is executable.
    let redirect = format!("{display} > out.json");
    let envelope = producer_envelope(&root.path, std::slice::from_ref(&redirect), &redirect);
    let packet = root.write_packet("redirect.json", &envelope)?;
    let error = validate_packet_route(&root.path, &packet)
        .err()
        .ok_or("expected a refusal for a redirect route")?;
    assert!(error.reason.contains("exactly one executable verify route"));
    Ok(())
}

#[test]
fn rejects_inputs_outside_the_selected_root() -> Result<(), String> {
    let root = seeded_root("escape")?;
    let display = crate::agent::loop_commands::agent_verify_command(
        &root.bound(),
        "../escaped.json",
        "after.json",
        None,
    );
    let envelope = producer_envelope(&root.path, std::slice::from_ref(&display), &display);
    let packet = root.write_packet("packet.json", &envelope)?;
    let error = validate_packet_route(&root.path, &packet)
        .err()
        .ok_or("expected a refusal")?;
    assert_eq!(error.disposition, DISPOSITION_WRONG_ROOT);
    Ok(())
}

#[test]
fn unauthorized_execution_is_refused_with_a_public_disposition() -> Result<(), String> {
    let root = seeded_root("unauthorized")?;
    let display =
        agent_verify_command_spec(&root.bound(), "before.json", "after.json", None).display;
    let envelope = producer_envelope(&root.path, std::slice::from_ref(&display), &display);
    let packet = root.write_packet("packet.json", &envelope)?;
    let outcome = execute_verify_packet(&root.path, &packet, Path::new("result.json"), false, None);
    assert_eq!(outcome.disposition, DISPOSITION_REJECTED);
    assert!(outcome.failed);
    // A typed refusal maps to the decision exit code 3 at the CLI.
    assert!(outcome.refused);
    let parsed: Value =
        serde_json::from_str(&outcome.rendered).map_err(|error| error.to_string())?;
    assert_eq!(
        parsed.get("disposition").and_then(Value::as_str),
        Some(DISPOSITION_REJECTED)
    );
    assert_eq!(parsed.get("executed").and_then(Value::as_bool), Some(false));
    assert!(!root.path.join("result.json").exists());
    Ok(())
}

#[test]
fn output_reader_caps_without_returning_raw_content() -> Result<(), String> {
    let payload = vec![b'x'; (MAX_OUTPUT_BYTES + 10) as usize];
    let (rx, handle) = spawn_capture(std::io::Cursor::new(payload));
    let output = handle
        .join()
        .map_err(|_panic| "reader panicked".to_string())??;
    assert!(rx.recv().map_err(|error| error.to_string())?);
    assert!(output.truncated);
    assert_eq!(output.bytes.len() as u64, MAX_OUTPUT_BYTES);
    assert!(!String::from_utf8_lossy(&output.bytes).contains("secret-canary"));
    Ok(())
}

/// Build a result carrying `disposition` so the real
/// `response_disposition` is exercised rather than a restated copy of it.
fn result_with(
    disposition: VerificationProcessDispositionV1,
    exit_status: Option<i32>,
    head_after: &str,
) -> VerificationExecutionResultV1 {
    VerificationExecutionResultV1 {
        schema_version: VerificationExecutionResultV1::SCHEMA_VERSION.to_string(),
        root_identity: "/root".to_string(),
        head_before: "a".repeat(40),
        head_after: head_after.to_string(),
        command_spec_sha256: format!("sha256:{}", "0".repeat(64)),
        process_disposition: disposition,
        exit_status,
        stdout_sha256: format!("sha256:{}", "0".repeat(64)),
        stderr_sha256: format!("sha256:{}", "0".repeat(64)),
        currentness: VerificationCurrentnessV1::Current,
        duration_ms: 1,
        exit_signal: None,
        stdout_bytes: 0,
        stderr_bytes: 0,
        stdout_truncated: false,
        stderr_truncated: false,
        cancellation_requested: false,
    }
}

#[test]
fn every_process_disposition_maps_to_its_public_token() {
    let spec = agent_verify_command_spec(".", "before.json", "after.json", None);
    let head = "a".repeat(40);
    let cases: Vec<(VerificationProcessDispositionV1, Option<i32>, &str)> = vec![
        (
            VerificationProcessDispositionV1::Completed,
            Some(0),
            DISPOSITION_PASS,
        ),
        (
            VerificationProcessDispositionV1::Completed,
            Some(1),
            DISPOSITION_FAIL,
        ),
        (
            VerificationProcessDispositionV1::Completed,
            None,
            DISPOSITION_FAIL,
        ),
        (
            VerificationProcessDispositionV1::FailedToStart,
            None,
            DISPOSITION_NOT_FOUND,
        ),
        (
            VerificationProcessDispositionV1::TimedOut,
            None,
            DISPOSITION_TIMED_OUT,
        ),
        (
            VerificationProcessDispositionV1::Cancelled,
            None,
            DISPOSITION_CANCELLED,
        ),
        (
            VerificationProcessDispositionV1::OutputLimitExceeded,
            None,
            DISPOSITION_OUTPUT_LIMITED,
        ),
    ];
    for (disposition, exit_status, expected) in cases {
        let result = result_with(disposition, exit_status, &head);
        assert_eq!(
            response_disposition(&result, &spec),
            expected,
            "{disposition:?} with exit {exit_status:?}"
        );
    }
}

#[test]
fn head_movement_outranks_a_clean_exit() {
    let spec = agent_verify_command_spec(".", "before.json", "after.json", None);
    let moved = result_with(
        VerificationProcessDispositionV1::Completed,
        Some(0),
        &"b".repeat(40),
    );
    assert_eq!(
        response_disposition(&moved, &spec),
        DISPOSITION_REPOSITORY_CHANGED
    );
}

/// A truncated-but-clean exit must not be committed as a pass, and must not
/// carry an exit status the transported contract forbids.
#[test]
fn truncated_clean_exit_is_limited_and_drops_its_exit_status() -> Result<(), String> {
    let spec = agent_verify_command_spec(".", "before.json", "after.json", None);
    let result = result_with(
        VerificationProcessDispositionV1::OutputLimitExceeded,
        None,
        &"a".repeat(40),
    );
    assert_eq!(
        response_disposition(&result, &spec),
        DISPOSITION_OUTPUT_LIMITED
    );
    // The domain validator is the authority that forbids the pairing.
    let paired = result_with(
        VerificationProcessDispositionV1::OutputLimitExceeded,
        Some(0),
        &"a".repeat(40),
    );
    assert!(
        paired
            .validate_against(
                &spec,
                &paired.root_identity,
                &paired.head_before,
                &paired.head_after
            )
            .is_err(),
        "an exit status paired with output_limit_exceeded must fail closed"
    );
    Ok(())
}

/// An ambient credential must not cross the process boundary. `PATH` must,
/// or the verify route cannot find `git` and every run reports a false
/// failure.
#[test]
fn environment_floor_drops_secrets_and_keeps_the_platform_minimum() {
    let canaries = [
        "RIPR_TEST_SECRET_CANARY",
        "GITHUB_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
    ];
    for name in canaries {
        assert!(
            !ENVIRONMENT_FLOOR.contains(&name),
            "{name} must never be in the environment floor"
        );
    }
    assert!(
        ENVIRONMENT_FLOOR.contains(&"PATH"),
        "PATH is required for the verify route to resolve git"
    );
    let names = child_environment()
        .into_iter()
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    for name in canaries {
        assert!(!names.contains(&name.to_string()), "{name} leaked to child");
    }
    // Every name that survives is one the floor declared.
    for name in &names {
        assert!(
            ENVIRONMENT_FLOOR.contains(&name.as_str()),
            "undeclared variable {name} reached the child"
        );
    }
}

/// Native proof for the Windows home variables in the floor: the child's
/// git finds the user's global config only when USERPROFILE crosses, and
/// the floor carries it. HOME and HOMEDRIVE/HOMEPATH are removed so
/// USERPROFILE alone decides, and the control without it must not see the
/// marker.
#[cfg(windows)]
#[test]
fn windows_child_git_reads_global_config_through_userprofile() -> Result<(), String> {
    let profile = std::env::temp_dir().join(format!("ripr-verify-profile-{}", std::process::id()));
    std::fs::create_dir_all(&profile).map_err(|err| format!("create profile: {err}"))?;
    std::fs::write(
        profile.join(".gitconfig"),
        "[ripr]\n\tprobe = floor-home-ok\n",
    )
    .map_err(|err| format!("write gitconfig: {err}"))?;
    let profile_text = profile.display().to_string();
    let run = |with_profile: bool| -> Result<String, String> {
        let mut env: Vec<(String, String)> = child_environment()
            .into_iter()
            .filter(|(name, _)| {
                !["HOME", "HOMEDRIVE", "HOMEPATH", "USERPROFILE"].contains(&name.as_str())
            })
            .collect();
        if with_profile {
            env.push(("USERPROFILE".to_string(), profile_text.clone()));
        }
        let output = Command::new("git")
            .args(["config", "--global", "--get", "ripr.probe"])
            .env_clear()
            .envs(env)
            .stdin(Stdio::null())
            .output()
            .map_err(|err| format!("spawn git: {err}"))?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let with_profile = run(true);
    let without_profile = run(false);
    let _ = std::fs::remove_dir_all(&profile);
    if !ENVIRONMENT_FLOOR.contains(&"USERPROFILE") {
        return Err("USERPROFILE must be in the environment floor".to_string());
    }
    if with_profile? != "floor-home-ok" {
        return Err("git did not read the global config through USERPROFILE".to_string());
    }
    let control = without_profile?;
    if !control.is_empty() {
        return Err(format!(
            "control without USERPROFILE still read global config: {control}"
        ));
    }
    Ok(())
}

/// Native control for the verify-execute route (#9306): cancelling a
/// command whose descendant inherited the output pipes must end that
/// descendant, so the reader joins return at once instead of waiting out
/// its 60 s lifetime. Pipe EOF is the observable: a surviving descendant
/// holds the write end open, so the call could not return in time.
#[cfg(windows)]
#[test]
fn windows_cancellation_ends_a_pipe_inheriting_descendant() -> Result<(), String> {
    let mut spec = agent_verify_command_spec(".", "before.json", "after.json", None);
    spec.args = vec![
        "/d".to_string(),
        "/s".to_string(),
        "/c".to_string(),
        "start /b ping -n 60 127.0.0.1 & echo descendant-started & ping -n 60 127.0.0.1 >NUL"
            .to_string(),
    ];
    spec.timeout_ms = 120_000;
    let root = std::env::temp_dir();
    let started = Instant::now();
    let observation = run_process(Path::new("cmd"), &spec, &root, Some(2_000))
        .map_err(|refusal| format!("run_process refused: {refusal:?}"))?;
    let elapsed = started.elapsed();
    if observation.disposition != VerificationProcessDispositionV1::Cancelled {
        return Err(format!(
            "expected a cancelled observation, got {:?}",
            observation.disposition
        ));
    }
    if !observation.cancellation_requested {
        return Err("cancellation was not recorded on the observation".to_string());
    }
    // Without this the control could pass vacuously: the descendant must
    // have been launched (`start` returns after creating it, then the primary
    // prints) before the 2 s cancellation ended the job.
    let stdout = String::from_utf8_lossy(&observation.stdout.bytes);
    if !stdout.contains("descendant-started") {
        return Err(format!(
            "the descendant never started, so containment was not exercised: {stdout:?}"
        ));
    }
    if elapsed >= Duration::from_secs(30) {
        return Err(format!(
            "returned after {}s; a pipe-inheriting descendant outlived cancellation",
            elapsed.as_secs()
        ));
    }
    Ok(())
}

#[test]
fn normalize_strips_only_drive_letter_verbatim_prefixes() {
    // `check-local-context` forbids drive-letter path literals anywhere in
    // tracked files, so the Windows shapes are assembled from parts.
    let drive = "C:";
    let plain = format!(r"{drive}\work\repo");
    assert_eq!(
        normalize(Path::new(&format!(r"\\?\{plain}"))),
        PathBuf::from(&plain)
    );
    // Stripping a UNC verbatim prefix would change the path's meaning.
    assert_eq!(
        normalize(Path::new(r"\\?\UNC\server\share")),
        PathBuf::from(r"\\?\UNC\server\share")
    );
    assert_eq!(
        normalize(Path::new("/work/repo")),
        PathBuf::from("/work/repo")
    );
}

#[test]
fn result_destination_failure_is_reported_and_not_overwritten() -> Result<(), String> {
    let root = TempRoot::new("write")?;
    root.write("result.json", b"existing")?;
    let error = atomic_write(&root.path.join("result.json"), b"replacement")
        .err()
        .ok_or("expected a write refusal")?;
    assert!(error.contains("refusing to overwrite"));
    assert_eq!(
        fs::read_to_string(root.path.join("result.json")).map_err(|error| error.to_string())?,
        "existing"
    );
    // No temporary file is left behind.
    let leftovers = fs::read_dir(&root.path)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);
    Ok(())
}

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn digest_matches_the_known_sha256_vector() {
    assert_eq!(
        digest(b"abc"),
        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_ne!(digest(b"abc"), digest(b"abd"));
}

#[test]
fn route_arg_path_requires_exactly_one_flag_with_a_usable_value() {
    let ok = route_arg_path(&args(&["verify", "--before", "a.json"]), "--before");
    assert_eq!(
        ok.map(|path| path.to_string_lossy().into_owned()).ok(),
        Some("a.json".to_string())
    );

    let cases: [(&[&str], &str); 5] = [
        (&["verify"], "command is missing --before"),
        (
            &["--before", "a", "--before", "b"],
            "command repeats --before",
        ),
        (
            &["verify", "--before"],
            "command is missing a value for --before",
        ),
        (&["--before", ""], "invalid value for --before"),
        (&["--before", "a\0b"], "invalid value for --before"),
    ];
    for (input, reason) in cases {
        let error = route_arg_path(&args(input), "--before")
            .err()
            .map(|refusal| (refusal.disposition, refusal.reason));
        assert_eq!(
            error,
            Some((DISPOSITION_REJECTED, reason.to_string())),
            "{input:?}"
        );
    }
}

#[test]
fn confined_paths_refuse_escapes_and_accept_files_under_root() -> Result<(), String> {
    let root = seeded_root("confine")?;
    fs::create_dir_all(root.path.join("out")).map_err(|error| error.to_string())?;
    let outside = TempRoot::new("confine-outside")?;
    outside.write("secret.json", b"{}")?;

    let inside = confined_existing_file(&root.path, Path::new("before.json"), "before")?;
    assert_eq!(inside, root.path.join("before.json"));
    let absolute_outside = outside.path.join("secret.json");
    let error = confined_existing_file(&root.path, &absolute_outside, "before")
        .err()
        .ok_or("an absolute path outside the root must be refused")?;
    assert_eq!(error.disposition, DISPOSITION_WRONG_ROOT);
    assert_eq!(error.reason, "before must be a file under root");
    let error = confined_existing_file(&root.path, Path::new("out"), "before")
        .err()
        .ok_or("a directory is not a file")?;
    assert_eq!(error.disposition, DISPOSITION_WRONG_ROOT);
    assert_eq!(error.reason, "before must be a file under root");
    let error = confined_existing_file(&root.path, Path::new("missing.json"), "before")
        .err()
        .ok_or("a missing file must be refused")?;
    assert_eq!(error.disposition, DISPOSITION_WRONG_ROOT);
    assert!(
        error.reason.starts_with("canonicalize before failed: "),
        "{}",
        error.reason
    );

    assert_eq!(
        confined_output_path(&root.path, Path::new("out/result.json"), "result")?,
        root.path.join("out").join("result.json")
    );
    for bad in [Path::new("../result.json"), absolute_outside.as_path()] {
        let error = confined_output_path(&root.path, bad, "result")
            .err()
            .ok_or("an escaping output path must be refused")?;
        assert_eq!(error.disposition, DISPOSITION_WRONG_ROOT);
        assert_eq!(
            error.reason,
            "result must be a root-relative path without .."
        );
    }
    let error = confined_output_path(&root.path, Path::new("nodir/result.json"), "result")
        .err()
        .ok_or("a missing parent directory must be refused")?;
    assert_eq!(error.disposition, DISPOSITION_WRONG_ROOT);
    assert!(
        error
            .reason
            .starts_with("canonicalize result parent failed: "),
        "{}",
        error.reason
    );

    let error = canonical_directory(&root.path.join("before.json"), "root")
        .err()
        .ok_or("a file is not a directory root")?;
    assert_eq!(error.disposition, DISPOSITION_WRONG_ROOT);
    assert_eq!(error.reason, "root is not a directory");
    assert_eq!(canonical_directory(&root.path, "root")?, root.path);
    Ok(())
}

#[test]
fn atomic_write_creates_a_new_result_exactly() -> Result<(), String> {
    let root = TempRoot::new("write-new")?;
    let target = root.path.join("result.json");
    atomic_write(&target, b"{\"ok\":true}")?;
    assert_eq!(
        fs::read(&target).map_err(|error| error.to_string())?,
        b"{\"ok\":true}"
    );
    let leftovers = fs::read_dir(&root.path)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);
    Ok(())
}

/// #23777: a whole-repository snapshot and a seam-file snapshot are not a
/// pair. Both are provenance-valid producer artifacts, so only the scope
/// check refuses the route. Control: two seam-file snapshots of the same file
/// bind a route.
#[test]
fn refuses_a_whole_snapshot_paired_with_a_seam_file_snapshot() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok;
    use crate::testing::verify_fixture::{
        mint_repo_exposure_snapshot, mint_seam_file_snapshot, snapshot_seam,
    };
    let root = TempRoot::new("scope")?;
    fixture_git_ok(&root.path, &["init", "-q"])?;
    fixture_git_ok(&root.path, &["config", "user.name", "RIPR test"])?;
    fixture_git_ok(
        &root.path,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    root.write("Cargo.toml", b"[workspace]\n")?;
    fixture_git_ok(&root.path, &["add", "Cargo.toml"])?;
    fixture_git_ok(&root.path, &["commit", "--no-gpg-sign", "-qm", "fixture"])?;
    let seams = || {
        serde_json::json!([snapshot_seam(
            "seam-a",
            "predicate_boundary",
            "src/pricing.rs",
            1,
            "weakly_gripped"
        )])
    };
    let whole = mint_repo_exposure_snapshot(&root.path, seams())?;
    let scoped = mint_seam_file_snapshot(&root.path, "src/pricing.rs", seams())?;
    root.write("before.json", whole.as_bytes())?;
    root.write("scoped-before.json", scoped.as_bytes())?;
    root.write("after.json", scoped.as_bytes())?;
    let packet_for = |before: &str, name: &str| -> Result<PathBuf, String> {
        let route = crate::agent::loop_commands::agent_verify_command(
            &root.bound(),
            before,
            "after.json",
            None,
        );
        let envelope = producer_envelope(&root.path, std::slice::from_ref(&route), &route);
        root.write_packet(name, &envelope)
    };

    let mixed = packet_for("before.json", "mixed.json")?;
    let error = validate_packet(&root.path, &mixed)
        .err()
        .ok_or("a whole snapshot paired with a seam-file snapshot must be refused")?;
    assert_eq!(error.disposition, DISPOSITION_REJECTED);
    assert!(
        error.reason.contains("cover different scopes")
            && error
                .reason
                .contains("`ripr repair` lists each gap's start command"),
        "the refusal must name the scopes and the next step, got: {}",
        error.reason
    );

    let same = packet_for("scoped-before.json", "same.json")?;
    if let Err(error) = validate_packet(&root.path, &same) {
        return Err(format!(
            "two seam-file snapshots of one file must bind a route: {}",
            error.reason
        ));
    }
    Ok(())
}
