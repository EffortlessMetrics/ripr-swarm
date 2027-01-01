//! `ripr help --json` flag inventory and JSON-flag contract (#11599).
//!
//! The catalog's `accepts_json_flag` must agree with the flag inventory parsed
//! from each command's own help body, so a script can trust one field instead
//! of probing every command.

use std::process::Command;

/// Run the real binary with no stdin, so a command that reads it sees EOF.
fn run_ripr(args: &[&str]) -> Result<std::process::Output, String> {
    run_ripr_in(std::path::Path::new("."), args)
}

fn run_ripr_in(dir: &std::path::Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(dir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("failed to run ripr {args:?}: {error}"))
}

fn catalog() -> Result<serde_json::Value, String> {
    let output = run_ripr(&["help", "--json"])?;
    if !output.status.success() {
        return Err(format!("help --json failed: {:?}", output.status));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| format!("invalid JSON: {error}"))
}

fn flag_names(row: &serde_json::Value) -> Vec<String> {
    row["flags"]
        .as_array()
        .map(|flags| {
            flags
                .iter()
                .filter_map(|flag| flag["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn format_accepts_json(row: &serde_json::Value) -> bool {
    row["flags"].as_array().is_some_and(|flags| {
        flags.iter().any(|flag| {
            flag["name"] == "--format"
                && flag["values"]
                    .as_array()
                    .is_some_and(|values| values.iter().any(|value| value == "json"))
        })
    })
}

#[test]
fn json_flag_field_agrees_with_the_parsed_flag_inventory() -> Result<(), String> {
    let document = catalog()?;
    assert_eq!(document["schema_version"], 5);
    let commands = document["commands"].as_array().ok_or("commands missing")?;
    // `checked` counts own-body rows; `discriminating` counts those whose
    // body documents a JSON flag, the only rows where a wrong declared
    // spelling can be caught. Body-less and shared-body rows are not counted.
    let mut checked = 0;
    let mut discriminating = 0;
    for row in commands {
        if row["flags_scope"] != "own_help_body" {
            continue;
        }
        let path = row["path"].as_str().unwrap_or("?");
        let names = flag_names(row);
        // The remaining exemptions rely on the catalog's accepts_json_flag.
        if matches!(path, "help" | "context" | "calibrate cargo-mutants") {
            continue;
        }
        match row["accepts_json_flag"].as_str() {
            Some("--json") => assert!(
                names.iter().any(|name| name == "--json"),
                "{path} claims --json but its help documents {names:?}"
            ),
            Some("--format json") => assert!(
                format_accepts_json(row),
                "{path} claims --format json but --format does not list json"
            ),
            Some(other) => return Err(format!("{path}: unknown spelling {other}")),
            None => assert!(
                !names.iter().any(|name| name == "--json") && !format_accepts_json(row),
                "{path} documents a JSON flag but claims none"
            ),
        }
        checked += 1;
        if names.iter().any(|name| name == "--json") || format_accepts_json(row) {
            discriminating += 1;
        }
    }
    assert!(checked >= 35, "only {checked} own-body rows were checked");
    assert!(
        discriminating >= 15,
        "only {discriminating} rows had a documented JSON flag to discriminate on"
    );
    Ok(())
}

/// `writes_json_artifacts` is independent of `accepts_json_flag`: a command
/// may print JSON on stdout, write JSON files, both, or neither. Pin one real
/// row of each quadrant so the definition cannot drift to "file-only".
#[test]
fn writes_json_artifacts_is_independent_of_the_stdout_json_flag() -> Result<(), String> {
    let document = catalog()?;
    let commands = document["commands"].as_array().ok_or("commands missing")?;
    let row = |path: &str| {
        commands
            .iter()
            .find(|row| row["path"] == path)
            .ok_or_else(|| format!("{path} missing from help --json"))
    };
    // Both: stdout JSON mode and artifact files.
    for (path, spelling) in [
        ("check", "--json"),
        ("pilot", "--format json"),
        ("agent receipt", "--json"),
    ] {
        let r = row(path)?;
        assert_eq!(r["accepts_json_flag"], spelling, "{path}");
        assert_eq!(r["writes_json_artifacts"], true, "{path}");
    }
    // Every row carrying both fields is reported with both populated.
    let both = commands
        .iter()
        .filter(|r| r["accepts_json_flag"].is_string() && r["writes_json_artifacts"] == true)
        .count();
    assert!(both >= 6, "expected at least 6 rows with both, got {both}");
    // Artifacts only: writes files, accepts no stdout JSON flag.
    let artifact_only = commands
        .iter()
        .filter(|r| r["accepts_json_flag"].is_null() && r["writes_json_artifacts"] == true)
        .count();
    assert!(artifact_only > 0, "no artifact-only row is reported");
    // Stdout JSON only: prints JSON, writes no artifact files.
    let stdout_only = commands
        .iter()
        .filter(|r| r["accepts_json_flag"].is_string() && r["writes_json_artifacts"] == false)
        .count();
    assert!(stdout_only > 0, "no stdout-JSON-only row is reported");
    // Neither: the metadata is not all-true.
    let neither = commands
        .iter()
        .filter(|r| r["accepts_json_flag"].is_null() && r["writes_json_artifacts"] == false)
        .count();
    assert!(neither > 0, "no row reports neither");
    Ok(())
}

/// Body-less rows are labelled so an empty `flags` list is not read as "no
/// flags documented".
#[test]
fn rows_without_a_help_body_are_scoped_no_help_body() -> Result<(), String> {
    let document = catalog()?;
    let commands = document["commands"].as_array().ok_or("commands missing")?;
    let agent = commands
        .iter()
        .find(|row| row["path"] == "agent")
        .ok_or("agent row missing")?;
    assert_eq!(agent["flags_scope"], "no_help_body");
    assert_eq!(agent["flags"], serde_json::json!([]));
    let no_body = commands
        .iter()
        .filter(|row| row["flags_scope"] == "no_help_body")
        .count();
    assert!(no_body >= 10, "expected body-less rows, got {no_body}");
    Ok(())
}

fn leaf_rows(document: &serde_json::Value) -> Result<Vec<&serde_json::Value>, String> {
    Ok(document["commands"]
        .as_array()
        .ok_or("commands missing")?
        .iter()
        .filter(|row| row["flags_scope"] == "leaf_section")
        .collect())
}

/// Gate's machine rows are scoped, but its human page documents both forms.
fn human_leaf_rows(document: &serde_json::Value) -> Result<Vec<&serde_json::Value>, String> {
    Ok(leaf_rows(document)?
        .into_iter()
        .filter(|row| {
            !matches!(
                row["path"].as_str(),
                Some("gate" | "gate evaluate" | "gate check")
            )
        })
        .collect())
}

fn run_ripr_text(args: &[&str]) -> Result<(bool, String, String), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .output()
        .map_err(|error| format!("failed to run ripr {args:?}: {error}"))?;
    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// #14314: a shared-body family leaf lists only its own flags, never a
/// sibling's, and says so in `flags_scope`.
#[test]
fn shared_body_leaf_rows_list_only_the_leaf_flags() -> Result<(), String> {
    let document = catalog()?;
    let leaves = leaf_rows(&document)?;
    assert_eq!(
        leaves.len(),
        26,
        "every option_section leaf of a leaf-scoped family is leaf_section"
    );
    let families: Vec<&str> = leaves
        .iter()
        .filter_map(|row| row["path"].as_str()?.split(' ').next())
        .collect();
    let shared: Vec<&str> = document["commands"]
        .as_array()
        .ok_or("commands missing")?
        .iter()
        .filter(|row| row["flags_scope"] == "shared_help_body")
        .filter_map(|row| row["path"].as_str())
        .filter(|path| {
            families
                .iter()
                .any(|family| path.split(' ').next() == Some(*family))
        })
        .collect();
    assert!(
        shared.is_empty(),
        "unexpected shared_help_body rows: {shared:?}"
    );
    let kani = leaves
        .iter()
        .find(|row| row["path"] == "reports kani")
        .ok_or("reports kani row missing")?;
    let names = flag_names(kani);
    for wanted in ["--input", "--binding", "--root", "--out", "--out-md"] {
        assert!(names.iter().any(|name| name == wanted), "{names:?}");
    }
    for foreign in ["--step", "--records", "--corpus", "--upload-sarif"] {
        assert!(!names.iter().any(|name| name == foreign), "{names:?}");
    }
    let input = kani["flags"]
        .as_array()
        .and_then(|flags| flags.iter().find(|flag| flag["name"] == "--input"))
        .ok_or("--input flag missing")?;
    assert_eq!(input["required"], true, "{input}");
    Ok(())
}

/// #14314: every flag a leaf row lists is accepted by that leaf's parser, i.e.
/// the refusal (if any) is never the unknown-argument refusal for that flag.
#[test]
fn every_leaf_row_flag_is_accepted_by_the_leaf_parser() -> Result<(), String> {
    let document = catalog()?;
    let scratch = std::env::temp_dir().join(format!("ripr-14314-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).map_err(|error| error.to_string())?;
    // Commands without `--root` resolve the workspace root by walking up from
    // the current directory (#17768). TMPDIR can sit inside this checkout, so
    // make the scratch directory its own workspace: a placeholder `--out x`
    // must land here, never in the enclosing repository.
    std::fs::write(scratch.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;
    let mut checked = 0;
    for row in leaf_rows(&document)? {
        let path = row["path"].as_str().ok_or("path missing")?;
        let flags = row["flags"].as_array().ok_or("flags missing")?;
        assert!(!flags.is_empty(), "{path}: no flags listed");
        for flag in flags {
            let name = flag["name"].as_str().ok_or("flag name missing")?;
            let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
            command.args(path.split(' ')).arg(name);
            if flag["takes_value"] == true {
                command.arg("x");
            }
            let output = command
                .current_dir(&scratch)
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(|error| format!("failed to run ripr {path} {name}: {error}"))?;
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                !stderr.contains(&format!("argument {name:?}")),
                "{path} rejects its own listed flag {name}: {stderr}"
            );
            checked += 1;
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(checked > 100, "expected many leaf flags, checked {checked}");
    Ok(())
}

/// #14314: a leaf row is complete: every flag its scoped usage line names is
/// in the row, so a generator never misses an accepted flag such as `--root`.
#[test]
fn every_leaf_usage_flag_is_in_the_leaf_row() -> Result<(), String> {
    let document = catalog()?;
    let mut checked = 0;
    for row in human_leaf_rows(&document)? {
        let path = row["path"].as_str().ok_or("path missing")?;
        let names = flag_names(row);
        let mut args: Vec<&str> = path.split(' ').collect();
        args.push("--help");
        let (ok, stdout, stderr) = run_ripr_text(&args)?;
        assert!(ok, "ripr {path} --help failed: {stderr}");
        // Usage is either `Usage: ripr <path> ...` or a `Usage:` heading
        // followed by indented `ripr <path> ...` lines; take every one.
        let prefix = format!("ripr {path}");
        let usage = stdout
            .lines()
            .map(|line| line.trim_start_matches("Usage:").trim())
            .filter(|line| line.starts_with(&prefix))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(!usage.is_empty(), "{path}: no usage line in {stdout}");
        for token in usage.split(|c: char| c.is_whitespace() || "[]|()".contains(c)) {
            let Some(flag) = token.strip_prefix("--").map(|rest| format!("--{rest}")) else {
                continue;
            };
            if flag == "--" {
                continue;
            }
            assert!(
                names.contains(&flag),
                "{path}: usage names {flag} but the catalog row lists {names:?}"
            );
            checked += 1;
        }
    }
    assert!(checked > 50, "expected many usage flags, checked {checked}");
    Ok(())
}

/// #14314: scoped help carries the leaf's own section and no sibling section,
/// both spellings agree, and bare family help still has every section.
#[test]
fn leaf_help_is_scoped_and_family_help_is_unchanged() -> Result<(), String> {
    let document = catalog()?;
    let (_, family_stdout, _) = run_ripr_text(&["help", "reports"])?;
    assert!(family_stdout.contains("Kani result options:"));
    assert!(family_stdout.contains("Index options:"));
    for row in human_leaf_rows(&document)? {
        let path = row["path"].as_str().ok_or("path missing")?;
        let words: Vec<&str> = path.split(' ').collect();
        let mut via_flag = words.clone();
        via_flag.push("--help");
        let mut via_help = vec!["help"];
        via_help.extend(&words);
        let (ok_flag, scoped, stderr) = run_ripr_text(&via_flag)?;
        assert!(ok_flag && stderr.is_empty(), "{path}: {stderr}");
        let (ok_help, scoped_help, _) = run_ripr_text(&via_help)?;
        assert!(ok_help);
        assert_eq!(scoped, scoped_help, "{path}: help spellings differ");
        let headings: Vec<&str> = scoped
            .lines()
            .filter(|line| line.ends_with(" options:") && !line.starts_with(' '))
            .collect();
        assert_eq!(headings.len(), 1, "{path}: {headings:?}");
        assert!(scoped.contains(&format!("ripr {path}")), "{path}");
        assert!(
            scoped.contains(&format!("ripr help {}", words[0])),
            "{path}: family pointer missing"
        );
        for name in flag_names(row) {
            assert!(scoped.contains(&name), "{path}: {name} not in help");
        }
        let (_, family_help, _) = run_ripr_text(&[words[0], "--help"])?;
        assert!(
            scoped.lines().count() < family_help.lines().count(),
            "{path}: scoped help not shorter than family help"
        );
    }
    Ok(())
}

/// Gate keeps one human help page. Probe every documented gate option on
/// all three spellings, including the implicit evaluator. The sentinel stops
/// each accepted flag at parsing, before a report or analysis can run.
#[test]
fn gate_rows_match_the_gate_parsers() -> Result<(), String> {
    const SENTINEL: &str = "--zz-catalog-probe";
    let document = catalog()?;
    let commands = document["commands"].as_array().ok_or("commands missing")?;
    let row = |path: &str| {
        commands
            .iter()
            .find(|row| row["path"] == path)
            .ok_or("gate row missing")
    };
    let check = row("gate check")?;
    let evaluate = row("gate evaluate")?;
    assert_eq!(row("gate")?["flags"], evaluate["flags"]);
    let names = [
        "--acknowledgement-label",
        "--acknowledgements",
        "--agent-receipt",
        "--agent-verify",
        "--base",
        "--baseline",
        "--exception-policy",
        "--gap-ledger",
        "--guidance-out",
        "--head",
        "--label",
        "--labels-json",
        "--mode",
        "--mutation-calibration",
        "--out",
        "--out-md",
        "--pr-guidance",
        "--recommendation-calibration",
        "--repo-exposure",
        "--root",
        "--sarif-policy",
        "--suppression-policy",
        "--timeout-ms",
    ];
    let catalog_names: std::collections::BTreeSet<_> = flag_names(check)
        .into_iter()
        .chain(flag_names(evaluate))
        .collect();
    assert_eq!(
        catalog_names,
        names.map(str::to_owned).into_iter().collect()
    );
    for path in ["gate", "gate check", "gate evaluate"] {
        let row = row(path)?;
        assert_eq!(row["flags_scope"], "leaf_section");
        let flags = row["flags"].as_array().ok_or("flags missing")?;
        for name in names {
            let value = match name {
                "--root" => ".",
                "--mode" => "visible-only",
                "--timeout-ms" => "1",
                _ => "x",
            };
            let mut args: Vec<_> = path.split(' ').collect();
            args.extend([name, value, SENTINEL]);
            let output = run_ripr(&args)?;
            let refused = if let Some(flag) = flags.iter().find(|flag| flag["name"] == name) {
                assert_eq!(flag["takes_value"], true, "{path} {name}");
                assert_eq!(
                    flag["required"],
                    path == "gate check" && name == "--base",
                    "{path} {name}"
                );
                assert_eq!(
                    flag["repeatable"],
                    matches!(name, "--label" | "--acknowledgement-label"),
                    "{path} {name}"
                );
                SENTINEL
            } else {
                name
            };
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{args:?}");
            assert!(
                stderr.contains(&format!("unknown {path} argument {refused:?}")),
                "{args:?}: {stderr}"
            );
        }
    }
    Ok(())
}

/// The bare command has two forms. Its catalog metadata must cover every
/// status and file the evaluator can produce, while help alone writes nothing.
#[test]
fn bare_gate_row_covers_help_and_evaluation() -> Result<(), Box<dyn std::error::Error>> {
    let document = catalog()?;
    let gate = document["commands"]
        .as_array()
        .ok_or("commands missing")?
        .iter()
        .find(|row| row["path"] == "gate")
        .ok_or("gate missing")?;
    let empty = tempfile::tempdir()?;
    let help = run_ripr_in(empty.path(), &["gate"])?;
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8(help.stdout)?.contains("Usage: ripr gate evaluate"));
    assert_eq!(std::fs::read_dir(empty.path())?.count(), 0);

    let guidance = include_bytes!(
        "../../../fixtures/boundary_gap/expected/pr-guidance/exact-line/comments.json"
    );
    for (input, mode, code, status) in [
        (guidance.as_slice(), None, 0, "advisory"),
        (guidance.as_slice(), Some("acknowledgeable"), 3, "blocked"),
        (b"{broken".as_slice(), None, 2, "config_error"),
    ] {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("input.json"), input)?;
        let mut args = vec!["gate", "--pr-guidance", "input.json"];
        if let Some(mode) = mode {
            args.extend(["--mode", mode]);
        }
        let run = run_ripr_in(dir.path(), &args)?;
        assert_eq!(
            run.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let report = dir.path().join("target/ripr/reports");
        let decision: serde_json::Value =
            serde_json::from_slice(&std::fs::read(report.join("gate-decision.json"))?)?;
        assert_eq!(decision["status"], status);
        assert_eq!(decision["mode"], mode.unwrap_or("visible-only"));
        assert!(!std::fs::read_to_string(report.join("gate-decision.md"))?.is_empty());
    }
    let malformed = run_ripr_in(empty.path(), &["gate", "--pr-guidance"])?;
    assert_eq!(malformed.status.code(), Some(2));
    assert_eq!(std::fs::read_dir(empty.path())?.count(), 0);

    assert_eq!(gate["operation"], "writes-artifacts");
    assert_eq!(gate["writes_json_artifacts"], true);
    assert_eq!(
        gate["exit"],
        serde_json::json!({"kind":"gate_evaluate","completed":0,"config_error":2,"blocked":3})
    );
    assert!(gate["outputs"]["default"].is_null());
    let outputs = gate["outputs"]["optional"]
        .as_array()
        .ok_or("optional outputs missing")?;
    for path in [
        "target/ripr/reports/gate-decision.json",
        "target/ripr/reports/gate-decision.md",
    ] {
        assert!(
            outputs
                .iter()
                .any(|role| role.as_str().is_some_and(|s| s.contains(path))),
            "{path}"
        );
    }
    Ok(())
}

/// A row that claims its help body as its own lists the flags that command
/// accepts. Run each one through the real parser, followed by a token no
/// command accepts: the parser reads left to right and refuses the first
/// argument it does not know, so the refusal names the sentinel, never the
/// documented flag. The sentinel also ends every probe at argument parsing,
/// before any analysis or write.
///
/// `gate` used to fail this: its row listed `gate check`'s `--base` and
/// `--head`, which the bare command rejects (#14086).
#[test]
fn every_flag_an_own_body_row_lists_is_accepted_by_the_parser() -> Result<(), String> {
    const SENTINEL: &str = "--zz-not-a-ripr-flag";
    // `check --all` is the help modifier (`ripr check --help --all`). It is
    // listed among check's help options but left out of the catalog (#17342);
    // the skip stays so a reappearance is caught by the test below.
    const HELP_ONLY: &[(&str, &str)] = &[("check", "--all")];
    // Listed in the help body as rejected, with the reason.
    const DOCUMENTED_AS_REJECTED: &[(&str, &str)] =
        &[("feedback record", "--file"), ("feedback record", "--line")];
    const DUMMY: &str = "zzdummy";
    let document = catalog()?;
    let commands = document["commands"].as_array().ok_or("commands missing")?;
    let mut probed = 0;
    let mut reached_sentinel = 0;
    let mut rejected: Vec<String> = Vec::new();
    for row in commands {
        if row["flags_scope"] != "own_help_body" {
            continue;
        }
        let path = row["path"].as_str().ok_or("path missing")?;
        for flag in row["flags"].as_array().ok_or("flags missing")? {
            let name = flag["name"].as_str().ok_or("flag name missing")?;
            if HELP_ONLY.contains(&(path, name)) || DOCUMENTED_AS_REJECTED.contains(&(path, name)) {
                continue;
            }
            let mut args: Vec<&str> = path.split(' ').collect();
            args.push(name);
            if flag["takes_value"] == true {
                args.push(flag["values"][0].as_str().unwrap_or(DUMMY));
            }
            args.push(SENTINEL);
            let output = run_ripr(&args)?;
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains(&format!("unknown {path} argument {name:?}")) {
                rejected.push(format!("ripr {}: {}", args.join(" "), stderr.trim()));
            }
            if stderr.contains(&format!("unknown {path} argument {SENTINEL:?}")) {
                reached_sentinel += 1;
            } else if !(output.status.success()
                || stderr.contains(&format!("{DUMMY:?}"))
                || stderr.contains(name))
            {
                // A probe that stops before the sentinel must show the flag
                // was read: the run succeeded (`--help`, `--version`), or the
                // refusal is about the flag's value, quoting the dummy or
                // naming the flag. A refusal that mentions neither did not
                // come from reading this flag.
                rejected.push(format!("ripr {}: {}", args.join(" "), stderr.trim()));
            }
            probed += 1;
        }
    }
    assert!(
        rejected.is_empty(),
        "help documents flags the parser rejects:\n{}",
        rejected.join("\n")
    );
    // Guards the stimulus, not the surface: a short count means the probe
    // stopped reaching the parsers. Some flags end the run before the
    // sentinel is read (`--help`, an eagerly validated value); each of
    // those is checked above, so the sentinel floor sits below the probe
    // floor.
    assert!(probed >= 300, "only {probed} documented flags were probed");
    assert!(
        reached_sentinel >= 250,
        "only {reached_sentinel} of {probed} probes were refused at the sentinel"
    );
    Ok(())
}

fn required_flags(document: &serde_json::Value, path: &str) -> Result<Vec<String>, String> {
    let row = document["commands"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["path"] == path))
        .ok_or_else(|| format!("{path} row missing"))?;
    let flags = row["flags"]
        .as_array()
        .ok_or_else(|| format!("{path} flags missing"))?;
    Ok(flags
        .iter()
        .filter(|flag| flag["required"] == true)
        .filter_map(|flag| flag["name"].as_str().map(str::to_string))
        .collect())
}

/// `required` names a flag every invocation must pass. One branch of a
/// `(A|B)` choice, or a flag only one of several usage forms names, is not
/// required: an agent that trusted the old inventory sent all four sources
/// to `agent brief` and both `--remove-resolved` and
/// `--migrate-legacy-identities` to `baseline update`.
#[test]
fn required_names_only_flags_every_usage_form_needs() -> Result<(), String> {
    let document = catalog()?;
    let cases: [(&str, &[&str]); 13] = [
        // (--diff PATH|--base REV|--files PATHS|--seam-id ID) --json
        ("agent brief", &["--json"]),
        // four forms; only --phase appears outside brackets in each
        ("agent repair", &["--phase"]),
        // two forms that share --baseline and --current
        ("baseline update", &["--baseline", "--current"]),
        // (--from PATH | --from-check PATH)
        ("baseline create", &[]),
        // --seam-id form and --gap-ledger --gap-id form
        ("agent packet", &["--json"]),
        // one --records / --check-output / --repo-exposure per form
        ("reports gap-ledger", &[]),
        // single form: the controls stay required
        ("reports kani", &["--binding", "--input"]),
        (
            "calibrate cargo-mutants",
            &["--mutants-json", "--repo-exposure-json"],
        ),
        // (--at <finding-id|file:line> | --finding ID): --finding is an alias
        ("context", &[]),
        // (--repo-exposure-summary <path> | --gap-ledger <path>)
        ("plus", &[]),
        ("pr-ledger record", &["--base", "--head", "--pr-number"]),
        // one shared body; only the `ripr gate check` form needs --base
        ("gate check", &["--base"]),
        ("gate evaluate", &[]),
    ];
    for (path, expected) in cases {
        let mut actual = required_flags(&document, path)?;
        actual.sort();
        assert_eq!(actual, expected, "{path} required flags");
    }
    Ok(())
}

/// #17342: `Usage:` forms wrap onto indented continuation lines at 80
/// columns. A line may run longer only when it is one bracketed group that
/// cannot be split without breaking `usage_lines_parenthesise_flag_choices`
/// (for example a long `(--a PATH|--b PATH|...)` choice). The wrapped
/// flags must still reach the catalog: `policy readiness` lists
/// `--previous-readiness`, which now sits on a continuation line.
#[test]
fn usage_lines_wrap_at_80_columns_and_keep_their_flags() -> Result<(), String> {
    let document = catalog()?;
    let rows = document["commands"].as_array().ok_or("commands missing")?;
    let mut offenders = Vec::new();
    for row in rows {
        let Some(path) = row["path"].as_str() else {
            continue;
        };
        let mut args: Vec<&str> = path.split(' ').collect();
        args.push("--help");
        let output = run_ripr(&args)?;
        let body = String::from_utf8_lossy(&output.stdout);
        let mut in_usage = false;
        for line in body.lines() {
            if line.starts_with("Usage:") {
                in_usage = true;
            } else if line.trim().is_empty() {
                in_usage = false;
            }
            if !in_usage || line.chars().count() <= 80 {
                continue;
            }
            let content = line.trim_start().trim_start_matches("Usage:").trim_start();
            let mut depth = 0i32;
            let top_level_space = content.chars().any(|ch| {
                match ch {
                    '[' | '(' | '<' => depth += 1,
                    ']' | ')' | '>' => depth -= 1,
                    _ => {}
                }
                ch == ' ' && depth == 0
            });
            if top_level_space {
                offenders.push(format!("{path}: {line}"));
            }
        }
    }
    if !offenders.is_empty() {
        return Err(format!("usage lines over 80 columns: {offenders:#?}"));
    }
    let readiness = rows
        .iter()
        .find(|row| row["path"] == "policy readiness")
        .ok_or("policy readiness row missing")?;
    let listed = readiness["flags"].as_array().is_some_and(|flags| {
        flags
            .iter()
            .any(|flag| flag["name"] == "--previous-readiness")
    });
    if !listed {
        return Err(
            "policy readiness lost --previous-readiness from its catalog flags".to_string(),
        );
    }
    Ok(())
}

/// A choice between flags is written `(A | B)`. A bare `--a X | --b Y` in a
/// usage line reads as two required flags to the catalog (and to a person),
/// so every own-body usage line keeps its flag alternatives in parentheses.
/// A value list such as `--phase before|after` is not a flag choice.
#[test]
fn usage_lines_parenthesise_flag_choices() -> Result<(), String> {
    let document = catalog()?;
    let rows = document["commands"].as_array().ok_or("commands missing")?;
    let mut offenders = Vec::new();
    let mut usage_lines = 0;
    for row in rows {
        let Some(path) = row["path"].as_str() else {
            continue;
        };
        let mut args: Vec<&str> = path.split(' ').collect();
        args.push("--help");
        let output = run_ripr(&args)?;
        let body = String::from_utf8_lossy(&output.stdout);
        let mut in_usage = false;
        for line in body.lines() {
            if line.starts_with("Usage:") {
                in_usage = true;
            } else if line.trim().is_empty() {
                in_usage = false;
            }
            if !in_usage {
                continue;
            }
            usage_lines += 1;
            let mut depth = 0i32;
            for (index, ch) in line.char_indices() {
                match ch {
                    '[' | '(' | '<' => depth += 1,
                    ']' | ')' | '>' => depth -= 1,
                    '|' if depth == 0 && line[index + 1..].trim_start().starts_with("--") => {
                        offenders.push(format!("{path}: {line}"));
                    }
                    _ => {}
                }
            }
        }
    }
    assert!(usage_lines >= 90, "only {usage_lines} usage lines read");
    assert!(offenders.is_empty(), "{offenders:#?}");
    Ok(())
}

/// The command lines of `ripr help --all`: everything between the `Setup:`
/// group and the `What it does:` prose, one entry per `ripr ...` line.
/// Comment lines (`# ...`) and the task map above `Setup:` are not usage.
fn help_all_usage_lines() -> Result<Vec<String>, String> {
    let (ok, stdout, stderr) = run_ripr_text(&["help", "--all"])?;
    if !ok {
        return Err(format!("help --all failed: {stderr}"));
    }
    let start = stdout
        .find("\nSetup:\n")
        .ok_or("help --all lost its Setup: group")?;
    let end = stdout
        .find("\nWhat it does:")
        .ok_or("help --all lost its What it does: prose")?;
    Ok(stdout[start..end]
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("ripr "))
        .map(str::to_string)
        .collect())
}

/// Whole-token flag spellings on one usage line, so `--out` never matches
/// `--out-md` and `--from` never matches `--from-check`.
fn usage_flag_tokens(line: &str) -> Vec<&str> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .filter(|token| token.starts_with("--"))
        .collect()
}

/// #17770: the hand-written `help --all` lines drifted behind per-command
/// help. For every command row whose own help (or leaf section) lists flags,
/// the union of its `--all` lines must name each of them, unless a line says
/// `[options]`. Reverse: a flag a line names must exist in that command's
/// help, so a removed flag cannot linger. `--help`/`--version` are universal
/// and `help --all` documents `-v/--verbose` globally.
#[test]
fn help_all_lines_name_every_flag_the_leaf_help_lists() -> Result<(), String> {
    let document = catalog()?;
    let commands = document["commands"].as_array().ok_or("commands missing")?;
    let paths: Vec<&str> = commands
        .iter()
        .filter_map(|row| row["path"].as_str())
        .collect();
    let mut lines_by_path: std::collections::BTreeMap<&str, Vec<String>> =
        std::collections::BTreeMap::new();
    for line in help_all_usage_lines()? {
        let words: Vec<&str> = line.split_whitespace().skip(1).collect();
        let path = (1..=3)
            .rev()
            .filter(|n| *n <= words.len())
            .map(|n| words[..n].join(" "))
            .find_map(|candidate| paths.iter().find(|p| **p == candidate).copied())
            .ok_or_else(|| format!("help --all line names no catalog command: {line}"))?;
        // One notation: real defaults and example paths live in leaf help.
        assert!(
            !line.contains("target/ripr") && !line.contains(".ripr/"),
            "help --all must use metavars, not example or default paths: {line}"
        );
        lines_by_path.entry(path).or_default().push(line);
    }
    let mut checked = 0;
    for row in commands {
        if !matches!(
            row["flags_scope"].as_str(),
            Some("own_help_body" | "leaf_section")
        ) {
            continue;
        }
        let path = row["path"].as_str().ok_or("row without path")?;
        let Some(lines) = lines_by_path.get(path) else {
            return Err(format!("help --all has no line for `{path}`"));
        };
        let documented = flag_names(row);
        let shown: Vec<&str> = lines
            .iter()
            .flat_map(|line| usage_flag_tokens(line))
            .collect();
        for extra in &shown {
            assert!(
                documented.iter().any(|name| name == extra)
                    || matches!(*extra, "--help" | "--version"),
                "help --all names `{extra}` for `{path}` but its help does not list it"
            );
        }
        if lines.iter().any(|line| line.contains("[options]")) {
            continue;
        }
        for name in &documented {
            if matches!(name.as_str(), "--help" | "--version") {
                continue;
            }
            assert!(
                shown.iter().any(|token| token == name),
                "help --all omits `{name}` for `{path}`: add it to the line in \
                 cli/help/overview.rs or end the line with `[options]` ({lines:?})"
            );
        }
        checked += 1;
    }
    assert!(checked >= 50, "only {checked} commands were compared");
    Ok(())
}

/// #17342: `--all` only widens `ripr check --help`; the parser refuses it
/// alone, so no catalog row may list it as a flag to pass.
#[test]
fn no_catalog_row_lists_the_help_only_all_modifier() -> Result<(), String> {
    let document = catalog()?;
    let commands = document["commands"].as_array().ok_or("commands missing")?;
    let listed: Vec<&str> = commands
        .iter()
        .filter(|row| {
            row["flags"]
                .as_array()
                .is_some_and(|flags| flags.iter().any(|flag| flag["name"] == "--all"))
        })
        .filter_map(|row| row["path"].as_str())
        .collect();
    if listed.is_empty() {
        Ok(())
    } else {
        Err(format!("rows list the help-only --all flag: {listed:?}"))
    }
}
