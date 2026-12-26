#![cfg(not(ripr_lib_test_skip = "app"))]
use super::super::task_first::RefusalKind;
use super::*;
use std::path::PathBuf;

/// #10698: the printed commit step works from an unrelated working
/// directory and commits a tracked file whose name looks like a glob.
#[test]
fn commit_prerequisite_commits_literal_paths_from_a_decoy_directory() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("test clock failed: {error}"))?
        .as_nanos();
    let base =
        std::env::temp_dir().join(format!("ripr-commit-hint-{}-{stamp}", std::process::id()));
    let root = base.join("repo with space");
    let decoy = base.join("decoy");
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir: {error}"))?;
    std::fs::create_dir_all(&decoy).map_err(|error| format!("mkdir: {error}"))?;
    let result = (|| -> Result<(), String> {
        run_git(&root, &["init"])?;
        run_git(
            &root,
            &["config", "user.email", "ripr-test@example.invalid"],
        )?;
        run_git(&root, &["config", "user.name", "RIPR Test"])?;
        for file in ["src/[ab].py", "src/a.py", "src/b.py"] {
            std::fs::write(root.join(file), "x = 1\n").map_err(|e| format!("write: {e}"))?;
        }
        run_git(&root, &["add", "."])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        for file in ["src/[ab].py", "src/a.py", "src/b.py"] {
            std::fs::write(root.join(file), "x = 2\n").map_err(|e| format!("write: {e}"))?;
        }
        let route = GapRepairRoute {
            finding_id: "f".to_string(),
            gap_id: "gap-1".to_string(),
            base: "HEAD".to_string(),
            uncommitted_files: vec!["src/[ab].py".to_string()],
        };
        let root_text = root.display().to_string();
        let command = route
            .commit_prerequisite(&root_text)
            .ok_or("no commit step")?;
        // The root anchors at the analyzed tree with the shared quoting
        // (`shell_arg`: console quotes on Windows, single quotes on
        // Unix), and the glob-lookalike pathspec stays literal — the
        // quote form is owned by `shell_arg`, not spelled here (#10996).
        let expected_prefix = format!("git -C {}", shell_arg(&root_text));
        assert!(
            command.starts_with(&expected_prefix) && command.contains("--literal-pathspecs commit"),
            "Expected command to start with '{expected_prefix}' and contain '--literal-pathspecs commit'. Actual command: {command}"
        );
        let expected_suffix = format!("-- {}", shell_arg("src/[ab].py"));
        assert!(
            command.ends_with(&expected_suffix),
            "Expected command to end with '{expected_suffix}'. Actual command: {command}"
        );
        let command = command.replace("<message>", "hint");
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg(&command)
            .current_dir(&decoy)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .output()
            .map_err(|error| format!("run commit: {error}"))?;
        assert!(
            status.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&status.stderr)
        );
        let porcelain = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["status", "--porcelain"])
            .output()
            .map_err(|error| format!("status: {error}"))?;
        let text = String::from_utf8_lossy(&porcelain.stdout).into_owned();
        // Only the literal file was committed; the glob siblings stay dirty.
        assert!(!text.contains("[ab].py"), "{text}");
        assert!(
            text.contains("src/a.py") && text.contains("src/b.py"),
            "{text}"
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&base);
    result
}

/// The `--root` value a drill-in prints for a typed root: the resolved
/// repository, quoted for the shell.
fn bound(root: &str) -> String {
    shell_arg(&bound_root(root))
}

/// The `--diff` / `--from` value a drill-in prints for a typed file.
fn bound_file(path: &str) -> String {
    shell_arg(&bound_input_file(Path::new(path)))
}

#[test]
fn finding_navigation_preserves_diff_and_quotes_dynamic_values() {
    let input = CheckInput {
        root: PathBuf::from("repo root"),
        diff_file: Some(PathBuf::from("change set.diff")),
        ..CheckInput::default()
    };
    let navigation = finding_navigation(&input, None, false);

    let root = bound("repo root");
    let diff = bound_file("change set.diff");
    assert_eq!(
        navigation.explain_command("probe:src/lib.rs:error_path:abc123"),
        format!("ripr explain --root {root} --diff {diff} probe:src/lib.rs:error_path:abc123")
    );
    assert_eq!(
        navigation.context_command("probe:src/lib.rs:error_path:abc123"),
        format!("ripr context --root {root} --diff {diff} --at probe:src/lib.rs:error_path:abc123")
    );
}

#[test]
fn finding_navigation_prefers_artifact_identity_over_diff_source() {
    let input = CheckInput {
        root: PathBuf::from("repo"),
        diff_file: Some(PathBuf::from("old.diff")),
        mode: Mode::Ready,
        ..CheckInput::default()
    };
    let navigation = finding_navigation(&input, Some(Path::new("saved artifact.json")), false);

    assert_eq!(
        navigation.explain_command("probe:id"),
        format!(
            "ripr explain --root {} --from {} --mode ready probe:id",
            bound("repo"),
            bound_file("saved artifact.json")
        )
    );
}

/// #9340: a scoped check of an oversized diff prints drill-ins that
/// re-analyze the same `--path`/`--exclude` set. Without the flags the
/// pasted `explain`/`context`/`check --json` lines hit `diff_scope_oversized`.
#[test]
fn finding_navigation_appends_path_and_exclude_from_the_run_scope() -> Result<(), String> {
    let input = CheckInput {
        base: Some("HEAD".to_string()),
        scope: crate::analysis::DiffScopeFilter::new(
            ["src/lib.rs".to_string(), "crates/api".to_string()],
            ["generated/**".to_string(), "src/foo bar.rs".to_string()],
        )
        .map_err(|error| format!("valid scope expected: {error:?}"))?,
        ..CheckInput::default()
    };
    let navigation = finding_navigation_with_worktree(&input, None, false, true);
    let root = bound(".");
    let path_lib = format!("--path {}", shell_arg("src/lib.rs"));
    let path_api = format!("--path {}", shell_arg("crates/api"));
    let exclude_generated = format!("--exclude {}", shell_arg("generated/**"));
    let exclude_space = format!("--exclude {}", shell_arg("src/foo bar.rs"));
    let explain = navigation.explain_command("probe:src/lib.rs:error_path:abc123");
    let context = navigation.context_command("probe:src/lib.rs:error_path:abc123");
    let list = navigation.list_command();
    for command in [&explain, &context, &list] {
        assert!(
            command.contains(&path_lib)
                && command.contains(&path_api)
                && command.contains(&exclude_generated)
                && command.contains(&exclude_space),
            "scoped drill-in must carry every --path/--exclude, quoted: {command}"
        );
        let path_at = command
            .find(&path_lib)
            .ok_or_else(|| format!("first --path missing: {command}"))?;
        let exclude_at = command
            .find(&exclude_generated)
            .ok_or_else(|| format!("first --exclude missing: {command}"))?;
        assert!(
            path_at < exclude_at,
            "--path flags must precede --exclude, matching the check retry: {command}"
        );
    }
    assert_eq!(
        explain,
        format!(
            "ripr explain --root {root} --base HEAD --worktree {path_lib} {path_api} {exclude_generated} {exclude_space} probe:src/lib.rs:error_path:abc123"
        )
    );
    assert_eq!(
        context,
        format!(
            "ripr context --root {root} --base HEAD --worktree {path_lib} {path_api} {exclude_generated} {exclude_space} --at probe:src/lib.rs:error_path:abc123"
        )
    );
    assert_eq!(
        list,
        format!(
            "ripr check --root {root} --base HEAD --worktree {path_lib} {path_api} {exclude_generated} {exclude_space} --json"
        )
    );
    // An unrestricted run must not invent empty scope flags.
    let unrestricted = finding_navigation_with_worktree(
        &CheckInput {
            base: Some("HEAD".to_string()),
            ..CheckInput::default()
        },
        None,
        false,
        true,
    );
    let command = unrestricted.explain_command("probe:id");
    assert!(
        !command.contains("--path") && !command.contains("--exclude"),
        "unrestricted drill-in must omit scope flags: {command}"
    );
    // Repair still names only the seam and bound root: it reads the live
    // tree and does not re-analyze the git diff (#8166).
    assert_eq!(
        navigation.repair_command("67fc764ba37d77bd"),
        format!("ripr repair 67fc764ba37d77bd --root {root}")
    );
    Ok(())
}

/// `check --worktree` lists findings from uncommitted edits; its drill-in
/// commands must analyze the same edits, not the committed history.
#[test]
fn finding_navigation_carries_worktree_scope_after_the_base() {
    let input = CheckInput {
        base: Some("HEAD".to_string()),
        ..CheckInput::default()
    };
    let navigation = finding_navigation_with_worktree(&input, None, false, true);
    assert_eq!(
        navigation.explain_command("src/calc.py:5"),
        format!(
            "ripr explain --root {} --base HEAD --worktree src/calc.py:5",
            bound(".")
        )
    );
    assert_eq!(
        navigation.context_command("src/calc.py:5"),
        format!(
            "ripr context --root {} --base HEAD --worktree --at src/calc.py:5",
            bound(".")
        )
    );
    // A selector miss lists ids from the same worktree scope.
    assert_eq!(
        navigation.list_command(),
        format!(
            "ripr check --root {} --base HEAD --worktree --json",
            bound(".")
        )
    );
    // An artifact already records the worktree diff; `--from` wins.
    let from_artifact =
        finding_navigation_with_worktree(&input, Some(Path::new("wt.json")), false, true);
    assert_eq!(
        from_artifact.explain_command("probe:id"),
        format!(
            "ripr explain --root {} --from {} probe:id",
            bound("."),
            bound_file("wt.json")
        )
    );
    // `ripr check` has no `--from`: the listing re-runs the worktree scope.
    assert_eq!(
        from_artifact.list_command(),
        format!(
            "ripr check --root {} --base HEAD --worktree --json",
            bound(".")
        )
    );
}

/// #8166 Slice C: the repair command names the seam item first and the
/// bound root after it (`ripr repair [<item>] [--root PATH]`), with no
/// diff scope carried over from the explain/context prefixes.
#[test]
fn finding_navigation_repair_command_names_item_then_bound_root() {
    let input = CheckInput {
        root: PathBuf::from("repo"),
        base: Some("HEAD".to_string()),
        ..CheckInput::default()
    };
    let navigation = finding_navigation_with_worktree(&input, None, false, true);
    assert_eq!(
        navigation.repair_command("67fc764ba37d77bd"),
        format!("ripr repair 67fc764ba37d77bd --root {}", bound("repo"))
    );
    assert_eq!(
        FindingNavigation::legacy().repair_command("67fc764ba37d77bd"),
        "ripr repair 67fc764ba37d77bd"
    );
    // The route only answers for its own finding.
    let routed = navigation.with_repair_route_outcome(CheckRepairRoute::Route(RepairRoute {
        uncommitted_target: None,
        uncommitted_files: Vec::new(),
        finding_id: "probe:one".to_string(),
        seam_id: "67fc764ba37d77bd".to_string(),
    }));
    assert_eq!(
        routed
            .repair_route_for("probe:one")
            .map(|route| route.seam_id.as_str()),
        Some("67fc764ba37d77bd")
    );
    assert!(routed.repair_route_for("probe:two").is_none());
}

/// #13636: the seam start's commit step names the dirty production
/// premise plus any held inline target, and is absent on a clean tree.
#[test]
fn seam_route_commit_prerequisite_covers_premise_and_held_target() {
    let route = |files: &[&str], target: Option<&str>| RepairRoute {
        finding_id: "probe:one".to_string(),
        seam_id: "67fc764ba37d77bd".to_string(),
        uncommitted_target: target.map(str::to_string),
        uncommitted_files: files.iter().map(|file| file.to_string()).collect(),
    };
    assert_eq!(route(&[], None).commit_prerequisite("."), None);
    // A held target alone keeps its own wording, not this step.
    assert_eq!(
        route(&[], Some("src/lib.rs")).commit_prerequisite("."),
        None
    );
    assert_eq!(
        route(&["src/a.rs"], Some("src/b.rs"))
            .commit_prerequisite(".")
            .as_deref(),
        Some("git -C . --literal-pathspecs commit -m \"<message>\" -- src/a.rs src/b.rs")
    );
    assert_eq!(
        route(&["src/a.rs"], Some("src/a.rs"))
            .commit_prerequisite(".")
            .as_deref(),
        Some("git -C . --literal-pathspecs commit -m \"<message>\" -- src/a.rs")
    );
}

/// #8729: a named refusal renders a one-line advisory naming the state
/// and the full-gate recovery where one helps; the seam-budget arm names its own
/// recovery because the full gate re-checks the same truncated
/// authority.
#[test]
fn repair_route_refusal_advisory_names_state_and_recovery() {
    let gate = "ripr repair probe:one --root repo";
    // The ineligible arm still routes to the full gate for its answer.
    let ineligible = RepairRouteRefusal::Ineligible {
        reason: "not a headline repair target".to_string(),
        kind: RefusalKind::Other,
        missing: Vec::new(),
        boundary_input_observed: false,
    }
    .advisory(gate);
    assert!(
        ineligible.starts_with("no repair start offered: ")
            && ineligible.contains("not a headline repair target")
            && ineligible.contains(gate)
            && ineligible.contains("for the full gate's answer"),
        "advisory must name the state and the full-gate recovery: {ineligible}"
    );
    // #9244: a not-ready route states what the static evidence still
    // lacks and the rerun, not "not ready" plus a gate pointer.
    let not_ready = RepairRouteRefusal::Ineligible {
        reason: "repair route not ready (missing evidence: boundary_value; activation)".to_string(),
        kind: RefusalKind::RouteNotReady,
        missing: vec!["boundary_value".to_string(), "activation".to_string()],
        boundary_input_observed: false,
    }
    .advisory(gate);
    assert_eq!(
        not_ready,
        "no repair start offered: ripr cannot build a repair packet for this finding yet \
             because it is still missing: boundary_value; activation; follow the Next step \
             above, then rerun `ripr check`"
    );
    // #10622: a boundary input a related test already supplies is not "missing".
    let internal = "producer-owned missing discriminator fact: boundary_value".to_string();
    // Discriminating negative: boundary input not observed keeps the
    // producer-owned wording.
    let unobserved = RepairRouteRefusal::Ineligible {
        reason: "repair route not ready".to_string(),
        kind: RefusalKind::RouteNotReady,
        missing: vec![internal.clone()],
        boundary_input_observed: false,
    }
    .advisory(gate);
    assert!(
        unobserved.contains(
            "still missing: a test assertion that pins the changed boundary value exactly"
        ) && !unobserved.contains("producer-owned missing discriminator fact"),
        "unobserved boundary renders the plain phrase, not the internal code: {unobserved}"
    );
    let observed = RepairRouteRefusal::Ineligible {
        reason: "repair route not ready".to_string(),
        kind: RefusalKind::RouteNotReady,
        missing: vec![internal, "safe test target".to_string()],
        boundary_input_observed: true,
    }
    .advisory(gate);
    assert_eq!(
        observed,
        "no repair start offered: a related test already reaches the changed boundary \
             input, but ripr grades its assertion as a weak check, so ripr cannot build a \
             repair packet for this finding yet. It is also still missing: \
             safe test target. Follow the Next step above, then rerun `ripr check`"
    );
    assert!(
        !not_ready.contains("repair route not ready")
            && !not_ready.contains("ripr repair")
            && !not_ready.contains("full gate's answer"),
        "not-ready must not restate the refusal or route to the gate: {not_ready}"
    );
    let no_missing = RepairRouteRefusal::Ineligible {
        reason: "repair route not ready".to_string(),
        kind: RefusalKind::RouteNotReady,
        missing: Vec::new(),
        boundary_input_observed: false,
    }
    .advisory(gate);
    assert!(
        no_missing.contains("not complete enough to name a safe test target")
            && !no_missing.contains("full gate's answer"),
        "empty missing list must say the evidence is incomplete: {no_missing}"
    );
    // #9244: a refusal that is not a not-ready route (here the gate could
    // not decide) keeps its reason and the gate pointer.
    let unverified = RepairRouteRefusal::Ineligible {
        reason: "the gate could not decide".to_string(),
        kind: RefusalKind::Unverified,
        missing: vec!["ignored".to_string()],
        boundary_input_observed: false,
    }
    .advisory(gate);
    assert!(
        unverified.contains("the gate could not decide")
            && unverified.contains(gate)
            && !unverified.contains("still missing"),
        "non-RouteNotReady kinds keep their reason and gate pointer: {unverified}"
    );
    // A TypeScript/JavaScript preview finding names its packet state, not
    // a Rust seam it can never have.
    let preview = RepairRouteRefusal::PreviewPacketNotComplete {
        input_step: None,
        language: "TypeScript".to_string(),
        reason: "its repair packet is not complete".to_string(),
        production_side_limit: false,
        exposure_not_established: false,
        inspect_first: false,
    }
    .advisory(gate);
    assert!(
        preview.starts_with("no repair start offered: ripr has no complete repair packet")
            && preview.contains("TypeScript finding")
            && preview.contains("Next step above")
            && !preview.contains("no seam"),
        "preview refusal must name the packet, not a seam: {preview}"
    );
    // #17693: a production-side TypeScript limit is not cleared by a test, so
    // the line must not send the reader to add one.
    let production = RepairRouteRefusal::PreviewPacketNotComplete {
        language: "TypeScript".to_string(),
        reason: "static limit `dynamic_dispatch`".to_string(),
        production_side_limit: true,
        input_step: Some("try the input described in the Next step above"),
        exposure_not_established: false,
        inspect_first: false,
    }
    .advisory(gate);
    assert!(
        production.contains("a test change cannot clear that limit")
            && !production.contains("add or strengthen the test")
            && !production.contains("try the input"),
        "production-side limit must not ask for a test: {production}"
    );
    // #19440: when the finding reads `static_unknown`, the Next step asks for
    // a hand check, so the line must not ask for a new or stronger assertion.
    let unknown = RepairRouteRefusal::PreviewPacketNotComplete {
        input_step: None,
        language: "TypeScript".to_string(),
        reason: "its repair packet is not complete".to_string(),
        production_side_limit: false,
        exposure_not_established: true,
        inspect_first: false,
    }
    .advisory(gate);
    assert_eq!(
        unknown,
        "no repair start offered: ripr has no complete repair packet for this TypeScript \
         finding (its repair packet is not complete); whether a test notices this change is \
         not established, so check it by hand as the Next step above says before adding or \
         strengthening a test, then rerun `ripr check`"
    );
    // A named missing input is the more specific recovery, so it wins.
    let unknown_missed_input = RepairRouteRefusal::PreviewPacketNotComplete {
        input_step: Some("add the missing input described in the Next step above"),
        language: "TypeScript".to_string(),
        reason: "its repair packet is not complete".to_string(),
        production_side_limit: false,
        exposure_not_established: true,
        inspect_first: false,
    }
    .advisory(gate);
    assert!(
        unknown_missed_input.contains("add the missing input described in the Next step above"),
        "{unknown_missed_input}"
    );
    // Control: the same refusal for an established gap keeps the test advice.
    assert!(
        preview.contains("add or strengthen the test by hand as the Next step above says"),
        "an established gap keeps the test advice: {preview}"
    );
    // A production-side limit wins over the unknown class: no test clears it.
    let production_unknown = RepairRouteRefusal::PreviewPacketNotComplete {
        input_step: None,
        language: "TypeScript".to_string(),
        reason: "static limit `dynamic_dispatch`".to_string(),
        production_side_limit: true,
        exposure_not_established: true,
        inspect_first: false,
    }
    .advisory(gate);
    assert_eq!(production_unknown, production);
    // #18347: when the finding's Next step asks for inspection of existing
    // test calls first and a new test only when none observes the change, the
    // tail must not summarise it as "add or strengthen the test".
    let inspect_first = RepairRouteRefusal::PreviewPacketNotComplete {
        input_step: None,
        language: "TypeScript".to_string(),
        reason:
            "no trusted related test or observer is available for a bounded TypeScript repair route"
                .to_string(),
        production_side_limit: false,
        exposure_not_established: false,
        inspect_first: true,
    }
    .advisory(gate);
    assert!(
        inspect_first.contains("inspect existing test calls as the Next step above says")
            && inspect_first.contains("add a test only if none observes this change")
            && !inspect_first.contains("add or strengthen the test"),
        "no-path tail must name inspection first, not a test edit: {inspect_first}"
    );
    // A Python preview finding with no canonical gap names its packet state
    // and points at Safe next action (what Python check prints), not Next step
    // or "no gap ID" (#17046).
    let py_preview = RepairRouteRefusal::PreviewPacketNotComplete {
        input_step: None,
        language: "Python".to_string(),
        reason: "analysis limit: code generated at run time".to_string(),
        production_side_limit: false,
        exposure_not_established: false,
        inspect_first: false,
    }
    .advisory(gate);
    assert!(
        py_preview.starts_with("no repair start offered: ripr has no complete repair packet")
            && py_preview.contains("Python finding")
            && py_preview.contains("Safe next action above")
            && !py_preview.contains("Next step")
            && !py_preview.contains("no gap ID"),
        "Python preview refusal must name the packet and Safe next action: {py_preview}"
    );
    // #9244: a finding with no canonical gap would get the same refusal
    // from the full gate, so the advisory names its own recovery.
    let no_gap = RepairRouteRefusal::NoCanonicalGap.advisory(gate);
    assert_eq!(
        no_gap,
        "no repair start offered: this finding has no gap ID, so there is no \
             gap to start a repair from; follow the Next step above"
    );
    assert!(
        !no_gap.contains("ripr repair") && !no_gap.contains("full gate's answer"),
        "no-canonical-gap must not route back to the gate: {no_gap}"
    );
    // #9244: with no binding seam the advisory names the Next step
    // instead of routing back to the gate.
    let unbound = RepairRouteRefusal::NoBindingSeam { seams_in_file: 0 }.advisory(gate);
    assert_eq!(
        unbound,
        "no repair start offered: ripr found no spot in this finding's file to bind it \
             to, so there is no spot to start a repair from; follow the Next step above"
    );
    assert!(
        !unbound.contains("ripr repair") && !unbound.contains("full gate's answer"),
        "no-binding-seam must not route back to the gate: {unbound}"
    );
    // #10702: seams exist in the file, so the advisory must not claim there are none.
    let counted = RepairRouteRefusal::NoBindingSeam { seams_in_file: 3 }.advisory(gate);
    assert!(
        counted.contains("found 3 spots in this finding's file")
            && !counted.contains("no seam in this finding's file")
            && !counted.contains("found no seam"),
        "{counted}"
    );
    let one = RepairRouteRefusal::NoBindingSeam { seams_in_file: 1 }.advisory(gate);
    assert_eq!(
        one,
        "no repair start offered: ripr found 1 spot in this finding's file, but could not \
             tie one to this finding's changed line, so it cannot pick one for you; `ripr \
             pilot` lists them, or follow the Next step above"
    );
    // #15157: a tie on the changed line names the tied spots, not "could
    // not tie one", and caps the list.
    let tied = RepairRouteRefusal::SeveralSpotsOnChangedLine {
        spots: vec!["min_bound < j".to_string(), "a_elem == b_elem".to_string()],
    }
    .advisory(gate);
    assert_eq!(
        tied,
        "no repair start offered: this finding's changed line holds 2 spots \
             (`min_bound < j`, `a_elem == b_elem`) and ripr will not pick one for you; \
             follow the Next step above"
    );
    let many = RepairRouteRefusal::SeveralSpotsOnChangedLine {
        spots: ["a", "b", "c", "d", "e"].map(str::to_string).to_vec(),
    }
    .advisory(gate);
    assert!(
        many.contains("holds 5 spots (`a`, `b`, `c` and 2 more)")
            && !many.contains("`d`")
            && !many.contains("could not tie"),
        "{many}"
    );
    // A multi-line or long spot stays on the one advisory line.
    let long = "x".repeat(120);
    let bounded = RepairRouteRefusal::SeveralSpotsOnChangedLine {
        spots: vec!["a ==\n    \"two\nlines\"".to_string(), long.clone()],
    }
    .advisory(gate);
    assert!(!bounded.contains('\n'), "{bounded}");
    assert!(
        bounded.contains("holds 2 spots (`a == \"two lines\"`, `")
            && bounded.contains(&format!("{}…`", "x".repeat(80)))
            && !bounded.contains(&"x".repeat(81)),
        "{bounded}"
    );
    let exposed = RepairRouteRefusal::FindingAlreadyExposed.advisory(gate);
    assert_eq!(
        exposed,
        "no repair start offered: nothing to repair here; the related tests already \
             notice this change (exposed)"
    );
    let disagree = RepairRouteRefusal::SeamGrippedFindingNot.advisory(gate);
    assert!(
        disagree.contains("`ripr check` reads a gap or limit")
            && disagree.contains("conflicting evidence")
            && !disagree.contains("no static gap remains"),
        "{disagree}"
    );
    let config = RepairRouteRefusal::ConfigUnreadable.advisory(gate);
    assert!(
        config.starts_with("no repair start offered: ")
            && config.contains("config could not be read")
            && config.contains("ripr.toml")
            && config.contains("rerun `ripr check`")
            && !config.contains("full gate's answer"),
        "config refusal must name the file and the rerun: {config}"
    );
    // A lookup the check budget stopped names the budget and the command
    // that looks the start up without it; it is not a failure.
    let spent = RepairRouteRefusal::LookupBudgetSpent.advisory(gate);
    assert!(
        spent.starts_with("no repair start offered: ")
            && spent.contains("check time budget (`--timeout`)")
            && spent.contains("the finding above is complete")
            && spent.contains(gate)
            && !spent.contains("failed"),
        "{spent}"
    );
    let classification = RepairRouteRefusal::ClassificationFailed.advisory(gate);
    assert!(
        classification.contains("classifying the finding's spots failed")
            && classification.contains(&format!("`{gate}` may print the underlying error"))
            && !classification.contains("full gate's answer"),
        "classification refusal must say what the gate yields: {classification}"
    );
    let several = RepairRouteRefusal::SeveralBindingSeams.advisory(gate);
    assert!(
        several.contains("several gaps bind")
            && several.contains("needs the ID of the gap you choose")
            && !several.contains("ripr pilot")
            && !several.contains("full gate's answer"),
        "several-seams refusal must not promise a seam listing: {several}"
    );
    // #9102: a non-Rust finding has no seam to bind, so the full gate
    // would repeat the refusal; the advisory names the language, file
    // and manual route instead of routing back to it.
    let terminal = RepairRouteRefusal::NoSeamInventory {
        language: "Perl".to_string(),
        file: "lib/Pricing.pm".to_string(),
    }
    .advisory(gate);
    assert!(
        terminal.starts_with("no repair start offered: ")
            && terminal.contains("covers Rust files only")
            && terminal.contains("Perl finding in `lib/Pricing.pm`")
            && terminal.contains("manual route")
            && terminal.contains("no spot to start a repair from")
            && terminal.contains("add the missing check to that test")
            && !terminal.contains("seam")
            && !terminal.contains("discriminator")
            && !terminal.contains("ripr repair probe:one"),
        "terminal reason must name language, file and manual route: {terminal}"
    );
    // #17401: TypeScript, JavaScript and Python start from a gap, so the check screen
    // never tells them the Rust-only spot list is why there is no start. A
    // patch-only run that would otherwise start gets `PatchNeedsBase` (#17363).
    for language in ["Python", "TypeScript", "JavaScript"] {
        let preview = RepairRouteRefusal::NoSeamInventory {
            language: language.to_string(),
            file: "pricing/core.py".to_string(),
        }
        .advisory(gate);
        assert!(
            preview.starts_with("no repair start offered: ")
                && !preview.contains("Rust")
                && !preview.contains("terminal state")
                && preview.contains(&format!(
                    "no startable repair packet for this {language} finding"
                ))
                && preview.contains("add the missing check by hand"),
            "{language} reason must not claim a Rust-only route: {preview}"
        );
    }
    // #17363: a patch-only Python/TypeScript run names the missing base,
    // not the Rust-only seam inventory, and routes to the Git-selected check.
    let patch = RepairRouteRefusal::PatchNeedsBase {
        language: "Python".to_string(),
    }
    .advisory(gate);
    assert!(
        patch.starts_with("no repair start offered: ")
            && patch.contains("read a patch (`--diff`) without a base")
            && patch.contains("this Python finding")
            && patch.contains("rerun `ripr check --base <base>` without `--diff`")
            && !patch.contains("covers Rust files only")
            && !patch.contains("ripr repair probe:one"),
        "patch-only refusal must name the missing base and its recovery: {patch}"
    );
    let budget = RepairRouteRefusal::SeamLimit.advisory(gate);
    assert!(
        budget.contains("how many gaps ripr analyzes") && budget.contains("wider gap budget"),
        "seam-budget refusal must name the budget recovery: {budget}"
    );
    assert!(
        !budget.contains("ripr repair"),
        "seam-budget refusal must not route to the same truncated gate: {budget}"
    );
    // #15488: a subdirectory root names the top-level to rerun from,
    // never a start under that root.
    let subdir = RepairRouteRefusal::SubdirectoryRoot {
        top_level: "repo".to_string(),
    }
    .advisory(gate);
    assert_eq!(
        subdir,
        "no repair start offered: this root is not the exact Git top-level \
             (repo), and a repair attempt starts only there; rerun \
             `ripr check` from repo, then use the start it prints there"
    );
}

#[test]
fn finding_navigation_preserves_explicit_draft_mode() {
    // #3952: the default carries no base, so name the base explicitly;
    // the test pins mode preservation, not the old default.
    let input = CheckInput {
        base: Some("origin/main".to_string()),
        ..CheckInput::default()
    };
    let navigation = finding_navigation(&input, None, true);

    assert_eq!(
        navigation.explain_command("probe:id"),
        format!(
            "ripr explain --root {} --base origin/main --committed --mode draft probe:id",
            bound(".")
        )
    );
}

/// #3948: a relative typed root must not be repeated as typed. Pasted from
/// another directory it would name whatever sits at that relative path
/// there, so every drill-in (explain, context, list, stub) carries the
/// resolved repository.
#[test]
fn finding_navigation_binds_a_relative_root_for_every_drill_in() {
    let input = CheckInput {
        root: PathBuf::from("nested/repo"),
        base: Some("HEAD".to_string()),
        ..CheckInput::default()
    };
    let navigation = finding_navigation(&input, None, false);
    let resolved = bound_root("nested/repo");
    assert!(
        Path::new(&resolved).is_absolute(),
        "bound root must be absolute: {resolved}"
    );
    let root_arg = format!("--root {}", shell_arg(&resolved));
    for command in [
        navigation.explain_command("probe:id"),
        navigation.context_command("probe:id"),
        navigation.list_command(),
        navigation.stub_command("src/lib.rs", 5, "predicate"),
    ] {
        assert!(
            command.contains(&root_arg),
            "drill-in must carry the resolved root: {command}"
        );
        assert!(
            !command.contains("--root nested/repo"),
            "drill-in repeated the typed relative root: {command}"
        );
    }
}

/// #3948 (Devin on #6759): `--diff`, `--from` and `--perl-facts` resolve
/// against the process directory, not `--root`, so the drill-in names
/// them absolute; the stdin sentinel stays `-`.
#[test]
fn finding_navigation_binds_relative_input_files_and_keeps_the_stdin_sentinel() {
    let input = CheckInput {
        root: PathBuf::from("repo"),
        diff_file: Some(PathBuf::from("changes.patch")),
        perl_facts_path: Some(PathBuf::from("facts.json")),
        ..CheckInput::default()
    };
    let command = finding_navigation(&input, None, false).explain_command("probe:id");
    let facts = bound_input_file(Path::new("facts.json"));
    assert!(
        Path::new(&facts).is_absolute()
            && command.contains(&format!("--perl-facts {}", shell_arg(&facts))),
        "relative --perl-facts must be bound: {command}"
    );
    let diff = bound_input_file(Path::new("changes.patch"));
    assert!(
        Path::new(&diff).is_absolute() && command.contains(&format!("--diff {}", shell_arg(&diff))),
        "relative --diff must be bound: {command}"
    );
    assert!(
        !command.contains("--diff changes.patch"),
        "drill-in repeated the typed relative --diff: {command}"
    );

    let stdin = CheckInput {
        diff_file: Some(PathBuf::from("-")),
        ..CheckInput::default()
    };
    let command = finding_navigation(&stdin, None, false).explain_command("probe:id");
    assert!(
        command.contains("--diff -"),
        "stdin sentinel must stay `-`: {command}"
    );
}

/// #7257: selecting provenance from `worktree_explicitly_provided` alone
/// labels a dirty-default run `CommittedHistory` while analysis used the
/// working tree. The effective-source helper must disagree with that
/// flag-only selector on this case.
#[test]
fn worktree_flag_alone_misattributes_a_dirty_default_run() {
    let worktree_explicitly_provided = false;
    let worktree_run = true;
    let supplied_scope = false;
    let flag_only = if worktree_explicitly_provided {
        CheckDiffProvenance::Worktree
    } else if supplied_scope {
        CheckDiffProvenance::SuppliedScope
    } else {
        CheckDiffProvenance::CommittedHistory
    };
    assert_eq!(flag_only, CheckDiffProvenance::CommittedHistory);
    assert_eq!(
        CheckDiffProvenance::from_effective_source(worktree_run, supplied_scope),
        CheckDiffProvenance::Worktree
    );
    // Explicit `--committed` and a clean default stay committed.
    assert_eq!(
        CheckDiffProvenance::from_effective_source(false, false),
        CheckDiffProvenance::CommittedHistory
    );
    // `--diff` / `--candidate-tree` cannot become live-tree claims.
    assert_eq!(
        CheckDiffProvenance::from_effective_source(false, true),
        CheckDiffProvenance::SuppliedScope
    );
    // Explicit `--worktree` agrees with the dirty default.
    assert_eq!(
        CheckDiffProvenance::from_effective_source(true, false),
        CheckDiffProvenance::Worktree
    );
}

#[test]
fn unreadable_premise_on_unborn_head_names_commit_first_not_a_rerun() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    // #16959: pilot's "rerun `ripr check`" refuses on an unborn HEAD (circular).
    // A repair start needs a committed base, so the refusal says to commit once
    // first; the first-commit `ripr check` it names cannot start one, so
    // it is not offered as the way to a repair start.
    let root = std::env::temp_dir().join(format!("ripr-16959-unborn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    run_git(&root, &["init", "-q"])?;
    let fallback = || RepairRouteRefusal::SeamRouteUnavailable {
        reason: "could not validate the prerequisites for the repair start",
    };
    let advisory = RepairRouteRefusal::unreadable_premise(&root, fallback()).advisory("");
    let check = crate::domain::unborn_first_commit_check_command(&shell_arg(&bound_root(
        &root.to_string_lossy(),
    )));
    assert!(
        advisory.contains("a repair start needs a committed base; commit once first"),
        "{advisory}"
    );
    assert!(
        advisory.contains(&format!("`{check}` analyzes your `git add`-ed files")),
        "{advisory}"
    );
    assert!(!advisory.contains("rerun `ripr check`"), "{advisory}");
    // A repository with a commit keeps the fallback advisory.
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    run_git(&root, &["config", "user.email", "ripr@example.invalid"])?;
    run_git(
        &root,
        &["commit", "--no-gpg-sign", "-q", "--allow-empty", "-m", "x"],
    )?;
    let committed = RepairRouteRefusal::unreadable_premise(&root, fallback()).advisory("");
    let _ = std::fs::remove_dir_all(&root);
    assert!(committed.contains("rerun `ripr check`"), "{committed}");
    Ok(())
}

/// #17728: outside any Git repository the refusal names the missing
/// repository. "Rerun `ripr check`" cannot help there, and the two fallback
/// refusals keep that advice for a repository whose premise is unreadable.
#[test]
fn no_git_repository_refusal_names_the_repository_not_a_rerun() {
    let advisory = RepairRouteRefusal::NoGitRepository.advisory("");
    assert!(
        advisory.starts_with(
            "no repair start offered: this root is not inside a Git repository, and a repair \
             start needs a committed base"
        ),
        "{advisory}"
    );
    // Committing the already-changed project leaves nothing to check, so the
    // route puts the commit before the change.
    assert!(
        advisory.contains(
            "commit the project without the change first (`git init`, then commit), make the \
             change, then run `ripr check` there without `--diff`"
        ),
        "{advisory}"
    );
    assert!(!advisory.contains("rerun `ripr check`"), "{advisory}");
    for fallback in [
        RepairRouteRefusal::SeamRouteUnavailable {
            reason: "could not validate the prerequisites for the repair start",
        },
        RepairRouteRefusal::GapRouteUnavailable {
            reason: "could not validate the prerequisites for the repair start",
        },
    ] {
        let advisory = fallback.advisory("");
        assert!(advisory.contains("rerun `ripr check`"), "{advisory}");
        assert!(
            !advisory.contains("not inside a Git repository"),
            "{advisory}"
        );
    }
}
