#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| "test path must be UTF-8".to_string())
}

fn fixture(label: &str) -> Result<(PathBuf, Vec<String>, serde_json::Value), String> {
    let root = crate::app::kani_import::tests_root(label)?;
    let (native, binding) = crate::app::kani_import::test_inputs(&root)?;
    let mut arguments = args(&["kani", "--root", text(&root)?]);
    for (flag, name, contents) in [
        ("--input", "native.json", &native),
        ("--binding", "binding.json", &binding),
    ] {
        let path = root.join(name);
        std::fs::write(&path, contents).map_err(|error| error.to_string())?;
        arguments.extend(args(&[flag, text(&path)?]));
    }
    let native = serde_json::from_str(&native).map_err(|error| error.to_string())?;
    Ok((root, arguments, native))
}

#[test]
fn required_artifacts_are_enforced_through_reports_dispatch() {
    assert_eq!(
        super::super::reports(&args(&["kani"])),
        Err("reports kani requires --input PATH; see `ripr reports kani --help`".to_string())
    );
    assert_eq!(
        super::super::reports(&args(&["kani", "--input", "native.json"])),
        Err("reports kani requires --binding PATH; see `ripr reports kani --help`".to_string())
    );
}

#[test]
fn duplicate_blank_missing_and_unknown_options_are_refused() -> Result<(), String> {
    // #13237: every hand-written argument error names the command's own
    // help route (the same pointer `unknown_argument` emits), never the
    // top-level `ripr help` overview, which documents no kani options.
    assert_eq!(
        help_pointer(),
        "ripr reports kani --help",
        "hand-written errors must share the unknown-flag help pointer"
    );
    for flag in ["--input", "--binding", "--root", "--out", "--out-md"] {
        // #9008/#10542: `--root` reconciles duplicates instead of the
        // generic refusal — a conflicting repeat is a usage error naming
        // both values, an identical repeat is absorbed.
        let duplicate_error = if flag == "--root" {
            "reports kani takes --root once (got 'first' and 'second')".to_string()
        } else {
            format!("reports kani does not accept duplicate {flag}; see `ripr reports kani --help`")
        };
        assert_eq!(
            parse_options(&args(&[flag, "first", flag, "second"])),
            Err(duplicate_error)
        );
        assert_eq!(
            parse_options(&args(&[flag, " "])),
            Err(format!(
                "reports kani {flag} requires a non-empty path; see `ripr reports kani --help`"
            ))
        );
        assert_eq!(
            parse_options(&args(&[flag])),
            Err(format!(
                "missing value for {flag}; pass a value right after it"
            ))
        );
    }
    let error = parse_options(&args(&["--run-kani"]))
        .err()
        .ok_or("the report must not accept a verifier execution flag")?;
    assert!(error.contains("unknown reports kani argument"), "{error}");
    assert!(
        parse_options(&args(&["--bindng"]))
            .is_err_and(|error| error.contains("Did you mean `--binding`?"))
    );
    Ok(())
}

#[test]
fn native_failure_import_writes_reports_without_promoting_provenance() -> Result<(), String> {
    let (root, arguments, native) = fixture("kani-native-failure")?;
    super::super::reports(&arguments)?;
    let report: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join(DEFAULT_JSON)).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    let markdown =
        std::fs::read_to_string(root.join(DEFAULT_MARKDOWN)).map_err(|error| error.to_string())?;
    assert_eq!(report["provenance"], "external_unattested");
    assert_eq!(report["native"]["document"], native);
    assert_eq!(report["native"]["document"]["run_state"], "COMPLETE");
    assert_eq!(
        report["native"]["document"]["harnesses"][0]["outcome"]["verdict"],
        "FAILURE"
    );
    assert!(!markdown.trim().is_empty());
    assert!(markdown.contains("Kani"));
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn unreadable_input_writes_no_reports() -> Result<(), String> {
    let (root, arguments, _) = fixture("kani-missing-input")?;
    std::fs::remove_file(root.join("native.json")).map_err(|error| error.to_string())?;
    let result = super::super::reports(&arguments);
    assert!(result.is_err_and(|error| error.contains("read --input")));
    assert!(!root.join(DEFAULT_JSON).exists());
    assert!(!root.join(DEFAULT_MARKDOWN).exists());
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn output_aliases_cannot_replace_inputs_sources_or_each_other() -> Result<(), String> {
    let (root, base, _) = fixture("kani-output-alias")?;
    std::fs::create_dir(root.join("nested")).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    std::fs::hard_link(root.join("test.rs"), root.join("source-alias"))
        .map_err(|error| error.to_string())?;
    for (name, reason) in [
        ("native.json", "the --input artifact"),
        ("binding.json", "the --binding artifact"),
        ("test.rs", "a checked source file"),
        ("Cargo.lock", "a checked source file"),
        #[cfg(unix)]
        ("source-alias", "a checked source file"),
    ] {
        let path = root.join(name);
        let original = std::fs::read(&path).map_err(|error| error.to_string())?;
        let alias = root.join("nested").join("..").join(name);
        for flag in ["--out", "--out-md"] {
            let mut arguments = base.clone();
            arguments.extend(args(&[flag, text(&alias)?]));
            assert_eq!(
                super::super::reports(&arguments),
                Err(format!(
                    "reports kani output must not replace {reason}; see `ripr reports kani --help`"
                ))
            );
            assert_eq!(
                std::fs::read(&path).map_err(|error| error.to_string())?,
                original
            );
        }
    }
    let output = root.join("report.json");
    let mut arguments = base.clone();
    arguments.extend(args(&["--out", text(&output)?, "--out-md", text(&output)?]));
    assert_eq!(
        super::super::reports(&arguments),
        Err("reports kani requires distinct --out and --out-md paths; see `ripr reports kani --help`".into())
    );
    assert!(!root.join(DEFAULT_JSON).exists());
    assert!(!root.join(DEFAULT_MARKDOWN).exists());
    assert!(!root.join("report.json").exists());
    assert!(!root.join("report.md").exists());
    let json = root.join("fresh.json");
    let markdown = root.join("FRESH.JSON");
    let case_alias = root
        .join("TEST.RS")
        .try_exists()
        .map_err(|e| e.to_string())?;
    let mut arguments = base.clone();
    arguments.extend(args(&["--out", text(&json)?, "--out-md", text(&markdown)?]));
    match (case_alias, super::super::reports(&arguments)) {
        (false, Ok(())) => {
            let text = std::fs::read_to_string(markdown).map_err(|e| e.to_string())?;
            assert!(text.starts_with("# Kani observation"));
        }
        (true, Err(error)) => assert!(error.contains("distinct"), "{error}"),
        (_, result) => return Err(format!("unexpected case-alias outcome: {result:?}")),
    }
    if json.exists() {
        let text = std::fs::read_to_string(json).map_err(|e| e.to_string())?;
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        assert_eq!(value["schema_version"], "ripr_kani_report.v1");
    }
    #[cfg(unix)]
    {
        let outside = root.with_extension("outside");
        std::fs::create_dir(&outside).map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink(&outside, root.join("target"))
            .map_err(|error| error.to_string())?;
        let error = super::super::reports(&base)
            .err()
            .ok_or("default reports must refuse a target link outside the root")?;
        assert!(error.contains("resolves outside the workspace"), "{error}");
        let entries = std::fs::read_dir(&outside).map_err(|error| error.to_string())?;
        assert_eq!(entries.count(), 0);
        std::fs::remove_file(root.join("target")).map_err(|error| error.to_string())?;
        std::fs::remove_dir(outside).map_err(|error| error.to_string())?;
    }
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}
