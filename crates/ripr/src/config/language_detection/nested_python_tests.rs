#![cfg(not(ripr_lib_test_skip = "config"))]
use super::*;

fn scratch(name: &str, files: &[&str]) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-13618-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    for file in files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|err| format!("create dir: {err}"))?;
        std::fs::write(&path, "x = 1\n").map_err(|err| format!("write: {err}"))?;
    }
    Ok(root)
}

#[cfg(unix)]
#[test]
fn shallow_extensions_follow_one_directory_link_and_match_entry_names() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let external = tempfile::tempdir()?;
    std::fs::create_dir(external.path().join("deep"))?;
    std::fs::write(external.path().join("deep/ignored.ts"), "")?;
    std::fs::write(external.path().join("visible.mjs"), "")?;
    std::os::unix::fs::symlink(external.path(), root.path().join("linked"))?;
    std::os::unix::fs::symlink("missing", root.path().join("dangling.py"))?;
    assert_eq!(
        detect_languages(root.path()),
        [LanguageId::JavaScript, LanguageId::Python]
    );

    std::fs::create_dir(root.path().join("named.ts"))?;
    assert_eq!(
        detect_languages(root.path()),
        [LanguageId::TypeScript, LanguageId::Python]
    );
    Ok(())
}

#[test]
fn nested_package_detects_python_only_when_no_other_language_claims_the_root() -> Result<(), String>
{
    let mono = scratch("mono", &["services/a/pyproject.toml"])?;
    assert_eq!(detect_languages(&mono), vec![LanguageId::Python]);
    // Negative controls: a PyO3-style Rust root and a TypeScript root with a
    // nested Python package are not Python monorepos.
    let rust = scratch("rust", &["Cargo.toml", "bindings/python/pyproject.toml"])?;
    assert!(!detect_languages(&rust).contains(&LanguageId::Python));
    assert!(nested_python_packages_unclaimed(&rust).is_empty());
    let ts = scratch("ts", &["tsconfig.json", "tools/py/pyproject.toml"])?;
    assert!(!detect_languages(&ts).contains(&LanguageId::Python));
    let js = scratch("js", &["jsconfig.json", "tools/py/pyproject.toml"])?;
    assert!(!detect_languages(&js).contains(&LanguageId::Python));
    for root in [mono, rust, ts, js] {
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
    }
    Ok(())
}

/// #16387: cargo build residue (`target-*`, `target.*`) and common cache,
/// environment, and build output directories must not trigger false-positive
/// Perl or nested-Python detection.
#[test]
fn target_prefix_and_build_dirs_are_skipped_by_language_detection() -> Result<(), String> {
    let baseline = scratch(
        "target-main-baseline",
        &["Cargo.toml", "target-main-baseline/lib/Widget.pm"],
    )?;
    assert_eq!(
        detect_languages(&baseline),
        vec![LanguageId::Rust],
        "target-main-baseline/lib/Widget.pm must not detect Perl"
    );

    let others = scratch(
        "skipped-build-dirs",
        &[
            "Cargo.toml",
            "target.dev/lib/Widget.pm",
            "__pycache__/Widget.pm",
            "venv/lib/Widget.pm",
            "dist/Widget.pm",
            "build/Widget.pm",
            "out/Widget.pm",
            "vendor/Widget.pm",
        ],
    )?;
    assert_eq!(
        detect_languages(&others),
        vec![LanguageId::Rust],
        "skipped build/env/cache dirs must not detect Perl"
    );

    // Control: a real lib/Widget.pm alongside Cargo.toml still detects Perl.
    let control = scratch("perl-control", &["Cargo.toml", "lib/Widget.pm"])?;
    assert_eq!(
        detect_languages(&control),
        vec![LanguageId::Rust, LanguageId::Perl]
    );

    // Unclaimed root with a nested Python marker only under target-main-baseline
    // must not claim Python.
    let nested_skipped = scratch(
        "nested-py-target-prefix",
        &["target-main-baseline/pkg/pyproject.toml"],
    )?;
    assert!(detect_languages(&nested_skipped).is_empty());
    assert!(nested_python_packages_unclaimed(&nested_skipped).is_empty());

    for root in [baseline, others, control, nested_skipped] {
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
    }
    Ok(())
}

/// #16387: when workspace language detection hits its entry budget, it stops
/// promptly and reports `partial == true` instead of walking unbounded.
#[test]
fn bounded_walk_discloses_partial_language_detection() -> Result<(), String> {
    let root = tempfile::tempdir().map_err(|err| format!("tempdir: {err}"))?;
    let sub = root.path().join("many");
    std::fs::create_dir_all(&sub).map_err(|err| format!("mkdir: {err}"))?;
    for i in 0..30 {
        std::fs::write(sub.join(format!("file_{i}.txt")), "x\n")
            .map_err(|err| format!("write: {err}"))?;
    }

    let capped = detect_languages_with_budget(root.path(), 10);
    assert!(capped.partial, "small budget must disclose partial walk");
    assert_eq!(capped.entries_visited, 10);
    assert_eq!(capped.entry_budget, 10);

    let complete = detect_languages_with_budget(root.path(), 1_000);
    assert!(
        !complete.partial,
        "sufficient budget must complete without partial disclosure"
    );
    Ok(())
}

/// #17168 review: the Rust `.rs` probe shares the budgeted, skip-aware walk.
/// An oversized skipped directory is never enumerated, an exhausted budget
/// discloses a partial walk instead of reading past it, and `.rs` files at the
/// root, under `src/`, or one child level down still detect Rust.
#[test]
fn rust_extension_probe_honours_the_entry_budget_and_skip_rules() -> Result<(), String> {
    let root = tempfile::tempdir().map_err(|err| format!("tempdir: {err}"))?;
    let skipped = root.path().join("target-local");
    std::fs::create_dir_all(&skipped).map_err(|err| format!("mkdir: {err}"))?;
    for i in 0..40 {
        std::fs::write(skipped.join(format!("file_{i}.txt")), "x\n")
            .map_err(|err| format!("write: {err}"))?;
    }
    std::fs::write(skipped.join("stray.rs"), "fn main() {}\n")
        .map_err(|err| format!("write: {err}"))?;
    let outcome = detect_languages_with_budget(root.path(), 10);
    assert!(
        !outcome.partial,
        "a skipped directory spends no budget: {outcome:?}"
    );
    assert!(outcome.entries_visited < 10, "{outcome:?}");
    assert!(
        !outcome.languages.contains(&LanguageId::Rust),
        "{outcome:?}"
    );

    let wide = root.path().join("many");
    std::fs::create_dir_all(&wide).map_err(|err| format!("mkdir: {err}"))?;
    for i in 0..30 {
        std::fs::write(wide.join(format!("file_{i}.txt")), "x\n")
            .map_err(|err| format!("write: {err}"))?;
    }
    let capped = detect_languages_with_budget(root.path(), 5);
    assert!(capped.partial, "{capped:?}");
    assert!(capped.entries_visited <= 5, "{capped:?}");

    for layout in ["lib.rs", "src/lib.rs", "crate_a/main.rs"] {
        let rust = scratch("rust-shallow", &[layout])?;
        let detected = detect_languages(&rust);
        std::fs::remove_dir_all(&rust).map_err(|err| format!("remove: {err}"))?;
        assert!(
            detected.contains(&LanguageId::Rust),
            "{layout}: {detected:?}"
        );
    }
    Ok(())
}

/// #16387: a cancelled analysis token stops the language-detection walk
/// immediately instead of scanning the rest of the tree.
#[test]
fn cancelled_token_aborts_language_detection_walk_promptly() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};

    let root = scratch("cancel-walk", &["Cargo.toml", "lib/Widget.pm"])?;
    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Cancelled);

    let outcome = with_token(&token, || detect_languages_with_outcome(&root));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;

    assert_eq!(outcome.entries_visited, 0);
    assert!(outcome.languages.is_empty());
    assert!(!outcome.partial);
    Ok(())
}

#[test]
fn doctor_inventory_shares_the_root_budget_without_changing_scope()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let package = root.path().join("tools/py");
    std::fs::create_dir_all(&package)?;
    std::fs::write(package.join("pyproject.toml"), "[project]")?;
    std::fs::write(root.path().join("tsconfig.json"), "{}")?;
    let scope = detect_languages_with_budget(root.path(), 100);
    let inventory = doctor_language_inventory(root.path(), &scope);
    if scope.languages != [LanguageId::TypeScript]
        || scope.partial
        || inventory.languages != [LanguageId::TypeScript, LanguageId::Python]
        || inventory.partial
        || inventory.entries_visited <= scope.entries_visited
    {
        return Err(format!("scope {scope:?}, inventory {inventory:?}").into());
    }
    let remaining_one = detect_languages_with_budget(root.path(), scope.entries_visited + 1);
    let limited = doctor_language_inventory(root.path(), &remaining_one);
    if remaining_one.partial
        || !limited.partial
        || limited.entries_visited != remaining_one.entry_budget
        || limited.languages != remaining_one.languages
        || doctor_language_inventory(root.path(), &limited) != limited
    {
        return Err(format!("scope {remaining_one:?}, inventory {limited:?}").into());
    }
    Ok(())
}

#[test]
fn doctor_inventory_honors_cancellation_after_root_detection()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};

    let root = tempfile::tempdir()?;
    std::fs::create_dir(root.path().join("pkg"))?;
    std::fs::write(root.path().join("pkg/pyproject.toml"), "[project]")?;
    std::fs::write(root.path().join("Cargo.toml"), "[workspace]")?;
    let scope = detect_languages_with_outcome(root.path());
    if !doctor_language_inventory(root.path(), &scope)
        .languages
        .contains(&LanguageId::Python)
    {
        return Err("control did not find the nested package".into());
    }
    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Cancelled);
    let stopped = with_token(&token, || doctor_language_inventory(root.path(), &scope));
    if stopped != scope {
        return Err(format!("cancelled inventory continued: {stopped:?}").into());
    }
    Ok(())
}

#[test]
fn a_nested_requirements_file_counts_beside_python_tests_or_manage_py() -> Result<(), String> {
    for (name, files, expected) in [
        (
            "requirements-tests",
            &["backend/requirements.txt", "backend/tests/test_a.py"][..],
            true,
        ),
        (
            "requirements-manage",
            &["services/shop/requirements.txt", "services/shop/manage.py"],
            true,
        ),
        // Tooling and docs directories hold one without a test tree.
        (
            "requirements-tools",
            &["tools/requirements.txt", "tools/release.py"],
            false,
        ),
        (
            "requirements-docs",
            &["docs/requirements.txt", "docs/tests/test_a.py"],
            false,
        ),
        // The tests of the web code beside it are not Python.
        (
            "requirements-web",
            &["web/requirements.txt", "web/tests/a.txt"],
            false,
        ),
    ] {
        let root = scratch(name, &[&["Cargo.toml"], files].concat())?;
        let found = nested_python_turns_adapter_on(&root);
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
        assert_eq!(found, expected, "{name}");
    }
    Ok(())
}
