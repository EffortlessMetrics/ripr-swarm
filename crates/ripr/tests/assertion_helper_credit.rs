//! Public-API controls for same-file assertion-helper credit (#4574).
//!
//! The helper's owner call and assertion are credited to the test that
//! calls it, but the caller's arguments are not: a helper that ignores them
//! does not see the caller's boundary value, and a helper asserting on
//! something else reads the same as that assertion written inline.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const GATE: &str = "pub fn gate(input: u32) -> bool {\n    input >= 10\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn gate(input: u32) -> bool {
-    input > 10
+    input >= 10
 }
";

struct TempRepo {
    root: PathBuf,
}

/// The checkout's `target/`, where Cargo's fallback temp directory has always
/// put these fixtures. Cargo now honours a caller's own temp directory
/// (#13964), which can sit outside every Git work tree, and the repeated-analysis fixture needs one above its root.
fn checkout_temp_dir() -> std::path::PathBuf {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let checkout = manifest
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap_or(manifest);
    let dir = checkout.join("target");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

impl TempRepo {
    fn create(tests: &str) -> Result<Self, String> {
        Self::create_files(&[("src/lib.rs", format!("{GATE}{tests}"))])
    }

    fn create_files(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = checkout_temp_dir().join(format!(
            "ripr-assertion-helper-credit-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let this = Self { root };
        std::fs::create_dir_all(this.root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            this.root.join("Cargo.toml"),
            "[package]\nname = \"assertion-helper-credit\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        for (relative, source) in files {
            let path = this.root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} parent failed: {error}"))?;
            }
            std::fs::write(&path, source)
                .map_err(|error| format!("write {relative} failed: {error}"))?;
        }
        std::fs::write(this.root.join("diff.patch"), DIFF)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(this)
    }

    /// The finding for the changed `input >= 10` predicate.
    fn predicate(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut predicates = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == 2
        });
        match (predicates.next(), predicates.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one predicate finding on line 2, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn state(stage: &impl std::fmt::Debug) -> String {
    format!("{stage:?}")
}

fn tests_module(helper: &str, calls: &str) -> String {
    format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{helper}\n    #[test]\n    fn boundary() {{\n{calls}    }}\n}}\n"
    )
}

fn returned_helper_module(body: &str, calls: &str) -> String {
    format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    fn check(input: u32, want: bool) -> Result<(), ()> {{\n        {body}\n    }}\n    #[test]\n    fn boundary() -> Result<(), ()> {{\n        {calls}\n    }}\n}}\n"
    )
}

#[test]
fn returned_helper_panic_assertion_exposes_even_when_result_is_discarded() -> Result<(), String> {
    for (body, calls) in [
        ("assert_eq!(gate(input), want); Ok(())", "check(10, true)"),
        (
            "assert_eq!(gate(input), want); Ok(())",
            "let _ = check(10, true);\n        Ok(())",
        ),
        (
            "assert_eq!(gate(input), want); Err(())",
            "let _ = check(10, true);\n        Ok(())",
        ),
    ] {
        let finding = TempRepo::create(&returned_helper_module(body, calls))?.predicate()?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
        assert_eq!(finding.source_currentness.as_str(), "candidate_current");
        assert_eq!(finding.probe.before.as_deref(), Some("input > 10"));
        assert_eq!(finding.probe.after.as_deref(), Some("input >= 10"));
        assert!(
            finding.related_tests.iter().any(|test| {
                test.name == "boundary"
                    && test.oracle.as_deref() == Some("assert_eq!(gate(input), want);")
            }),
            "the caller must retain the helper's exact oracle: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn returned_helper_keeps_execution_binding_and_value_refusals() -> Result<(), String> {
    for (body, calls) in [
        (
            "if input == 10 { return Ok(()); } assert_eq!(gate(input), want); Ok(())",
            "check(10, true)",
        ),
        (
            "let _: () = Err(())?; assert_eq!(gate(input), want); Ok(())",
            "let _ = check(10, true);\n        Ok(())",
        ),
        (
            "let _later = || { assert_eq!(gate(input), want); }; Ok(())",
            "check(10, true)",
        ),
        (
            "if input != 10 { assert_eq!(gate(input), want); } Ok(())",
            "check(10, true)",
        ),
        (
            "macro_rules! assert_eq { ($a:expr, $b:expr) => {{ let _ = ($a, $b); }}; } assert_eq!(gate(input), want); Ok(())",
            "check(10, true)",
        ),
        (
            "let _ = gate(input); assert_eq!(input, 10); Ok(())",
            "check(10, true)",
        ),
        (
            "assert_eq!(gate(input), want); Ok(())",
            "let _ = gate(10); Ok(())",
        ),
        (
            "assert_eq!(gate(input), want); Ok(())",
            "check(10, gate(10))",
        ),
        (
            "macro_rules! ensure { ($c:expr) => { if !$c { return Err(()); } }; } ensure!(input != 10); assert_eq!(gate(input), want); Ok(())",
            "let _ = check(10, true);\n        Ok(())",
        ),
        (
            "let _ = gate(input); Err(())",
            "let _ = check(10, true);\n        Ok(())",
        ),
        (
            "assert_eq!(gate(input), want); Ok(())",
            "let check = |_: u32, _: bool| Ok(()); check(10, true)",
        ),
    ] {
        let finding = TempRepo::create(&returned_helper_module(body, calls))?.predicate()?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{body} / {calls}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn helper_ignoring_its_arguments_does_not_take_the_callers_boundary() -> Result<(), String> {
    let calls = "        check(10, true);\n        check(9, false);\n";
    // Positive control: the helper forwards the caller's `10` to `gate`.
    let forwarding = TempRepo::create(&tests_module(
        "    fn check(input: u32, expected: bool) {\n        assert!(gate(input) == expected);\n    }\n",
        calls,
    ))?
    .predicate()?;
    assert_eq!(state(&forwarding.ripr.reach.state), "Yes", "{forwarding:?}");
    assert_eq!(
        state(&forwarding.ripr.infect.state),
        "Yes",
        "premise: the forwarded boundary value is seen: {forwarding:?}"
    );

    // Same calls, but only the helper's own `gate(0)` runs.
    let ignoring = TempRepo::create(&tests_module(
        "    fn check(_input: u32, _expected: bool) {\n        assert!(gate(0) == false);\n    }\n",
        calls,
    ))?
    .predicate()?;
    assert_eq!(state(&ignoring.ripr.reach.state), "Yes", "{ignoring:?}");
    assert_ne!(state(&ignoring.ripr.infect.state), "Yes", "{ignoring:?}");
    assert_ne!(ignoring.class, ExposureClass::Exposed, "{ignoring:?}");
    Ok(())
}

#[test]
fn helper_asserting_on_something_else_reads_as_the_inline_assertion() -> Result<(), String> {
    // The helper calls `gate` but never observes its result.
    let helper = TempRepo::create(&tests_module(
        "    fn check(input: u32) {\n        let _ = gate(input);\n        assert!(input < 100);\n    }\n",
        "        check(10);\n",
    ))?
    .predicate()?;
    let inline = TempRepo::create(&tests_module(
        "",
        "        let input = 10;\n        let _ = gate(input);\n        assert!(input < 100);\n",
    ))?
    .predicate()?;

    assert_ne!(helper.class, ExposureClass::Exposed, "{helper:?}");
    assert_eq!(helper.class, inline.class, "{helper:?}\n{inline:?}");
    Ok(())
}

fn check_eq_helper() -> &'static str {
    "fn check(input: u32, want: bool) {\n    assert_eq!(gate(input), want);\n}\n"
}

fn package_manifest(extra: &str) -> String {
    format!(
        "[package]\nname = \"assertion-helper-credit\"\nversion = \"0.0.0\"\nedition = \"2024\"\n{extra}\n[workspace]\n"
    )
}

fn boundary_calls() -> &'static str {
    "    check(10, true);\n    check(9, false);\n"
}

fn integration_source(helper: &str) -> String {
    format!(
        "use assertion_helper_credit::gate;\n\n{helper}#[test]\nfn boundary() {{\n{}}}",
        boundary_calls()
    )
}

#[test]
fn integration_target_check_helper_exposes_the_changed_predicate() -> Result<(), String> {
    let cfg_test = TempRepo::create(&tests_module(
        "    fn check(input: u32, want: bool) {\n        assert_eq!(gate(input), want);\n    }\n",
        "        check(10, true);\n        check(9, false);\n",
    ))?
    .predicate()?;
    assert_eq!(
        cfg_test.class,
        ExposureClass::Exposed,
        "control: #6482 cfg(test) helper still exposes: {cfg_test:?}"
    );

    let integration = TempRepo::create_files(&[
        ("src/lib.rs", GATE.to_string()),
        ("tests/gate.rs", integration_source(check_eq_helper())),
    ])?
    .predicate()?;
    assert_eq!(
        integration.class,
        ExposureClass::Exposed,
        "tests/*.rs helper must expose the same way: {integration:?}"
    );
    Ok(())
}

#[test]
fn integration_assert_macro_helper_does_not_expose() -> Result<(), String> {
    // RIPR-SPEC-0114: tests/*.rs assert!(public_api(..)) is a named
    // limitation witness, not #7125 check-helper credit.
    let finding = TempRepo::create_files(&[
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/gate.rs",
            integration_source(
                "fn check(input: u32, want: bool) {\n    assert!(gate(input) == want);\n}\n",
            ),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "assert! integration helpers are not the #7125 assert_eq! cell: {finding:?}"
    );
    Ok(())
}

#[test]
fn integration_contains_helper_does_not_expose() -> Result<(), String> {
    // RIPR-SPEC-0155: a tests/*.rs harness .contains() helper is not
    // exact-oracle evidence for the production owner.
    let finding = TempRepo::create_files(&[
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/gate.rs",
            integration_source(concat!(
                "fn check(input: u32, want: bool) {\n",
                "    let output = gate(input).to_string();\n",
                "    if !output.contains(\"true\") && want {\n",
                "        panic!(\"{output}\");\n",
                "    }\n",
                "}\n",
            )),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "harness contains helpers must not become exact evidence: {finding:?}"
    );
    Ok(())
}

#[test]
fn production_top_level_check_helper_does_not_expose() -> Result<(), String> {
    let finding = TempRepo::create(&format!(
        "{}#[test]\nfn boundary() {{\n{}}}",
        check_eq_helper(),
        boundary_calls()
    ))?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a src/ helper must not become test evidence: {finding:?}"
    );
    Ok(())
}

#[test]
fn nested_package_integration_helper_exposes_the_changed_predicate() -> Result<(), String> {
    // A workspace member nested under tests/ still runs tests/gate.rs
    // relative to its own manifest. First-repository-`tests` credit would
    // leave this weakly_exposed.
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            "[package]\nname = \"assertion-helper-credit\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\nmembers = [\"tests/harness\"]\n"
                .to_string(),
        ),
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/harness/Cargo.toml",
            "[package]\nname = \"harness\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\nassertion-helper-credit = { path = \"../..\" }\n"
                .to_string(),
        ),
        ("tests/harness/src/lib.rs", String::new()),
        (
            "tests/harness/tests/gate.rs",
            integration_source(check_eq_helper()),
        ),
    ])?
    .predicate()?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "tests/harness/tests/gate.rs is the nested member's autotest root: {finding:?}"
    );
    Ok(())
}

#[test]
fn excluded_nested_package_integration_helper_does_not_expose() -> Result<(), String> {
    // A tests/harness package that the workspace excludes is not a Cargo
    // member. Its tests/*.rs helper must not promote the root owner.
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            "[package]\nname = \"assertion-helper-credit\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\nexclude = [\"tests/harness\"]\n"
                .to_string(),
        ),
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/harness/Cargo.toml",
            "[package]\nname = \"harness\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\nassertion-helper-credit = { path = \"../..\" }\n"
                .to_string(),
        ),
        ("tests/harness/src/lib.rs", String::new()),
        (
            "tests/harness/tests/gate.rs",
            integration_source(check_eq_helper()),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "an excluded nested package is not workspace test evidence: {finding:?}"
    );
    Ok(())
}

#[test]
fn nested_tests_support_tests_check_helper_does_not_expose() -> Result<(), String> {
    // Same remaining-path shape as tests/harness/tests/gate.rs without a
    // nested package manifest must not become exposed.
    let finding = TempRepo::create_files(&[
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/support/tests/gate.rs",
            format!(
                "use assertion_helper_credit::gate;\n\n{}#[test]\nfn boundary() {{\n{}}}",
                check_eq_helper(),
                boundary_calls()
            ),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "tests/support/tests/ is not a package autotest root: {finding:?}"
    );
    Ok(())
}

#[test]
fn nested_tests_support_check_helper_does_not_expose() -> Result<(), String> {
    let finding = TempRepo::create_files(&[
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/support/gate.rs",
            format!(
                "use assertion_helper_credit::gate;\n\n{}#[test]\nfn boundary() {{\n{}}}",
                check_eq_helper(),
                boundary_calls()
            ),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "tests/support/ is not a Cargo autotest root: {finding:?}"
    );
    Ok(())
}

#[test]
fn examples_tests_check_helper_does_not_expose() -> Result<(), String> {
    let finding = TempRepo::create_files(&[
        ("src/lib.rs", GATE.to_string()),
        (
            "examples/tests/gate.rs",
            format!(
                "use assertion_helper_credit::gate;\n\n{}#[test]\nfn boundary() {{\n{}}}",
                check_eq_helper(),
                boundary_calls()
            ),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "examples/tests/ is not a package autotest root: {finding:?}"
    );
    Ok(())
}

#[test]
fn undeclared_integration_helper_with_autotests_false_does_not_expose() -> Result<(), String> {
    // #6965: autotests=false leaves undeclared tests/*.rs unbuilt. Diff
    // analysis drops that file before helper credit, so this producer
    // must not promote the owner to exposed. Cargo-target identity stays
    // with that drop, not a second inference here.
    let finding = TempRepo::create_files(&[
        ("Cargo.toml", package_manifest("autotests = false\n")),
        ("src/lib.rs", GATE.to_string()),
        ("tests/unbuilt.rs", integration_source(check_eq_helper())),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "autotests=false leaves tests/unbuilt.rs unbuilt (#6965): {finding:?}"
    );
    Ok(())
}

#[test]
fn harness_false_integration_helper_does_not_expose() -> Result<(), String> {
    // A declared [[test]] with harness = false is a real Cargo target, so
    // the #6965 drop keeps tests/gate.rs, but libtest never collects its
    // #[test] items. Crediting that helper would promote an unrun test.
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            package_manifest("\n[[test]]\nname = \"gate\"\nharness = false\n"),
        ),
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/gate.rs",
            format!(
                "{}\nfn main() {{}}\n",
                integration_source(check_eq_helper())
            ),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "harness=false does not collect #[test] helpers as libtest evidence: {finding:?}"
    );
    Ok(())
}

#[test]
fn test_false_integration_helper_does_not_expose() -> Result<(), String> {
    // A declared [[test]] with test = false is still a Cargo target, so
    // the #6965 drop keeps tests/gate.rs, but `cargo test` does not run
    // it. ManifestInventory must not treat that target as HarnessEnabled.
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            package_manifest("\n[[test]]\nname = \"gate\"\ntest = false\n"),
        ),
        ("src/lib.rs", GATE.to_string()),
        ("tests/gate.rs", integration_source(check_eq_helper())),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "test=false is skipped by cargo test and must not become evidence: {finding:?}"
    );
    Ok(())
}

#[test]
fn test_false_parent_path_spelling_helper_does_not_expose() -> Result<(), String> {
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            package_manifest(
                "\n[[test]]\nname = \"gate\"\npath = \"tests/../tests/gate.rs\"\ntest = false\n",
            ),
        ),
        ("src/lib.rs", GATE.to_string()),
        ("tests/gate.rs", integration_source(check_eq_helper())),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "test=false with tests/../tests/gate.rs must still skip collection: {finding:?}"
    );
    Ok(())
}

#[test]
fn required_features_unmet_integration_helper_does_not_expose() -> Result<(), String> {
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            package_manifest(
                "\n[features]\ndefault = []\nspecial = []\n[[test]]\nname = \"gate\"\nrequired-features = [\"special\"]\n",
            ),
        ),
        ("src/lib.rs", GATE.to_string()),
        ("tests/gate.rs", integration_source(check_eq_helper())),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "unmet required-features is skipped by cargo test and must not become evidence: {finding:?}"
    );
    Ok(())
}

#[test]
fn required_features_default_enabled_integration_helper_exposes() -> Result<(), String> {
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            package_manifest(
                "\n[features]\ndefault = [\"special\"]\nspecial = []\n[[test]]\nname = \"gate\"\nrequired-features = [\"special\"]\n",
            ),
        ),
        ("src/lib.rs", GATE.to_string()),
        ("tests/gate.rs", integration_source(check_eq_helper())),
    ])?
    .predicate()?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "the same target stays live when special is a default feature: {finding:?}"
    );
    Ok(())
}

#[test]
fn declared_integration_helper_with_autotests_false_still_exposes() -> Result<(), String> {
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            package_manifest("autotests = false\n\n[[test]]\nname = \"gate\"\n"),
        ),
        ("src/lib.rs", GATE.to_string()),
        ("tests/gate.rs", integration_source(check_eq_helper())),
    ])?
    .predicate()?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "a declared [[test]] target remains a Cargo test under autotests=false: {finding:?}"
    );
    Ok(())
}

/// The predicate finding when `Cargo.toml` carries `extra` and the
/// integration helper lives at `test_file`, with an unrelated passing test
/// at `checks/gate.rs`.
fn shadow_case(extra: &str, test_file: &str) -> Result<Finding, String> {
    shadow_case_with(extra, test_file, &[])
}

/// [`shadow_case`] with `more` files beside the helper.
fn shadow_case_with(
    extra: &str,
    test_file: &str,
    more: &[(&str, &str)],
) -> Result<Finding, String> {
    let mut files = vec![
        ("Cargo.toml", package_manifest(extra)),
        ("src/lib.rs", GATE.to_string()),
        (test_file, integration_source(check_eq_helper())),
        ("checks/gate.rs", "#[test]\nfn z() {}\n".to_string()),
    ];
    files.extend(more.iter().map(|(path, text)| (*path, (*text).to_string())));
    TempRepo::create_files(&files)?.predicate()
}

const SHADOWING_ENTRY: &str = "\n[[test]]\nname = \"gate\"\npath = \"checks/gate.rs\"\n";

#[test]
fn integration_file_shadowed_by_an_explicit_test_target_does_not_expose() -> Result<(), String> {
    // #19189: cargo gives tests/gate.rs the name `gate`, finds the explicit
    // `[[test]] name = "gate"` (path checks/gate.rs) already holding it and
    // never builds the file (measured with cargo 1.100.0). The same helper
    // source exposes in the unshadowed controls below, so the fixture does
    // reach the owner; here no built test does.
    for (label, extra, file) in [
        ("tests/gate.rs", SHADOWING_ENTRY, "tests/gate.rs"),
        ("tests/gate/main.rs", SHADOWING_ENTRY, "tests/gate/main.rs"),
    ] {
        let finding = shadow_case(extra, file)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label} is shadowed by an explicit target of the same name: {finding:?}"
        );
    }
    let explicit_autotests = format!("autotests = true\n{SHADOWING_ENTRY}");
    let finding = shadow_case(&explicit_autotests, "tests/gate.rs")?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "an explicit autotests = true does not unshadow the file: {finding:?}"
    );
    // The explicit target owns the name from another layout of tests/.
    // The target file exists, as cargo requires, and holds no test of `gate`.
    let finding = shadow_case_with(
        "\n[[test]]\nname = \"gate\"\npath = \"tests/gate/main.rs\"\n",
        "tests/gate.rs",
        &[("tests/gate/main.rs", "#[test]\nfn z() {}\n")],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "an explicit tests/gate/main.rs target shadows tests/gate.rs: {finding:?}"
    );
    Ok(())
}

#[test]
fn integration_file_that_no_explicit_test_target_shadows_still_exposes() -> Result<(), String> {
    // Controls for #19189, each measured as built by cargo 1.100.0.
    let controls = [
        (
            "the same name without a path resolves to the file itself",
            "\n[[test]]\nname = \"gate\"\n".to_string(),
            "tests/gate.rs",
        ),
        (
            "an explicit path that is this file",
            "\n[[test]]\nname = \"gate\"\npath = \"tests/gate.rs\"\n".to_string(),
            "tests/gate.rs",
        ),
        (
            "an explicit path spelled ./tests/gate.rs",
            "\n[[test]]\nname = \"gate\"\npath = \"./tests/gate.rs\"\n".to_string(),
            "tests/gate.rs",
        ),
        (
            "a different explicit name",
            "\n[[test]]\nname = \"other\"\npath = \"checks/gate.rs\"\n".to_string(),
            "tests/gate.rs",
        ),
        (
            "a hyphenated explicit name is not the underscored file name",
            "\n[[test]]\nname = \"my-gate\"\npath = \"checks/gate.rs\"\n".to_string(),
            "tests/my_gate.rs",
        ),
        (
            "an underscored explicit name is not the hyphenated file name",
            "\n[[test]]\nname = \"my_gate\"\npath = \"checks/gate.rs\"\n".to_string(),
            "tests/my-gate.rs",
        ),
    ];
    for (label, extra, file) in controls {
        let finding = shadow_case(&extra, file)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label} keeps {file} built (#19189 control): {finding:?}"
        );
    }
    Ok(())
}

/// The predicate finding for a package whose asserting test lives in
/// `tests/gate/helpers.rs`, declared by `tests/gate/main.rs`, with
/// `checks/gate.rs` holding `checks` and `extra` in the manifest.
fn shadowed_submodule_case(extra: &str, checks: &str) -> Result<Finding, String> {
    TempRepo::create_files(&[
        ("Cargo.toml", package_manifest(extra)),
        ("src/lib.rs", GATE.to_string()),
        ("tests/gate/main.rs", "mod helpers;\n".to_string()),
        (
            "tests/gate/helpers.rs",
            "use assertion_helper_credit::gate;\n\n#[test]\nfn boundary() {\n    assert_eq!(gate(10), true);\n    assert_eq!(gate(9), false);\n}\n"
                .to_string(),
        ),
        ("checks/gate.rs", checks.to_string()),
    ])?
    .predicate()
}

#[test]
fn submodule_of_a_shadowed_integration_root_does_not_expose() -> Result<(), String> {
    // #19212: cargo builds only checks/gate.rs, so tests/gate/main.rs and
    // the tests/gate/helpers.rs it declares are never compiled (measured
    // with cargo 1.100.0). The unshadowed control below exposes from the
    // same files.
    let finding = shadowed_submodule_case(SHADOWING_ENTRY, "#[test]\nfn z() {}\n")?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "tests/gate/helpers.rs is reached only through a shadowed root: {finding:?}"
    );
    Ok(())
}

#[test]
fn submodule_of_a_built_integration_root_still_exposes() -> Result<(), String> {
    // Controls for #19212. Without the shadowing entry cargo builds
    // tests/gate/main.rs and its submodule.
    let finding = shadowed_submodule_case("", "#[test]\nfn z() {}\n")?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an unshadowed tests/gate/main.rs keeps its submodule built: {finding:?}"
    );
    // A different explicit name leaves the root autodiscovered.
    let finding = shadowed_submodule_case(
        "\n[[test]]\nname = \"other\"\npath = \"checks/gate.rs\"\n",
        "#[test]\nfn z() {}\n",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "an explicit target of another name shadows nothing: {finding:?}"
    );
    // The built explicit target loads the submodule itself: the walk reaches
    // the file, so it stays related (#19210 is the reading of a
    // `#[path]`-loaded test file, not this rule).
    let shadowed = shadowed_submodule_case(SHADOWING_ENTRY, SUBMODULE_LOADER)?;
    assert_ne!(
        shadowed.class,
        ExposureClass::NoStaticPath,
        "a built target that loads the submodule keeps it related: {shadowed:?}"
    );
    Ok(())
}

const SUBMODULE_LOADER: &str = "#[path = \"../tests/gate/helpers.rs\"]\nmod helpers;\n";
const DIRECT_GATE_TEST: &str = "use assertion_helper_credit::gate;\n\n#[test]\nfn boundary() {\n    assert_eq!(gate(10), true);\n    assert_eq!(gate(9), false);\n}\n";

#[test]
fn shadowed_root_is_not_a_second_parent_of_a_submodule_a_built_target_loads() -> Result<(), String>
{
    // #19642: cargo builds checks/gate.rs, which loads tests/gate/helpers.rs,
    // and never builds the shadowed tests/gate/main.rs (measured with cargo
    // 1.100.0). The unbuilt root's `mod helpers;` must not make the file a
    // two-parent module: it reads as it does when that root does not exist.
    let shadowed = shadowed_submodule_case(SHADOWING_ENTRY, SUBMODULE_LOADER)?;
    let without_root = TempRepo::create_files(&[
        ("Cargo.toml", package_manifest(SHADOWING_ENTRY)),
        ("src/lib.rs", GATE.to_string()),
        ("tests/gate/helpers.rs", DIRECT_GATE_TEST.to_string()),
        ("checks/gate.rs", SUBMODULE_LOADER.to_string()),
    ])?
    .predicate()?;
    assert!(
        !shadowed.related_tests.is_empty()
            && shadowed
                .related_tests
                .iter()
                .all(|test| test.miss.is_none() && test.oracle.is_some()),
        "the loaded submodule's assertions are placed and read: {shadowed:?}"
    );
    assert_eq!(
        (shadowed.class.clone(), shadowed.related_tests.clone()),
        (
            without_root.class.clone(),
            without_root.related_tests.clone()
        ),
        "the shadowed root changes nothing about the loaded submodule"
    );
    // Control: an unshadowed root is built, so the file really has two
    // parents and stays unplaced.
    let two_parents = shadowed_submodule_case(
        "\n[[test]]\nname = \"other\"\npath = \"checks/gate.rs\"\n",
        SUBMODULE_LOADER,
    )?;
    assert!(
        two_parents
            .related_tests
            .iter()
            .any(|test| test.miss.is_some()),
        "a built root and a built loader both claim the file: {two_parents:?}"
    );
    Ok(())
}

/// The predicate finding when `tests/gate/main.rs` loads `tests/gate/data/h.rs`
/// through `#[path]`, with `checks` in `checks/gate.rs` and `extra` in the
/// manifest.
fn shadowed_path_target_case(extra: &str, checks: &str) -> Result<Finding, String> {
    TempRepo::create_files(&[
        ("Cargo.toml", package_manifest(extra)),
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/gate/main.rs",
            "#[path = \"data/h.rs\"]\nmod h;\n".to_string(),
        ),
        ("tests/gate/data/h.rs", DIRECT_GATE_TEST.to_string()),
        ("checks/gate.rs", checks.to_string()),
    ])?
    .predicate()
}

#[test]
fn path_target_of_a_shadowed_integration_root_does_not_expose() -> Result<(), String> {
    // #19642: the only loader of tests/gate/data/h.rs is the shadowed
    // tests/gate/main.rs, so cargo compiles neither (measured with cargo
    // 1.100.0).
    let finding = shadowed_path_target_case(SHADOWING_ENTRY, "#[test]\nfn z() {}\n")?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "a file only a shadowed root loads is not evidence: {finding:?}"
    );
    Ok(())
}

#[test]
fn load_edge_the_walk_cannot_follow_in_a_shadowed_root_does_not_raise_its_target()
-> Result<(), String> {
    // #19642 review: cargo builds neither tests/gate/main.rs nor other/x.rs
    // in any of these (measured with cargo 1.100.0; the only test run is
    // `z`). Dropping the unbuilt root while a file it names stays indexed
    // without a parent read `exposed`, so a root whose tree does not fully
    // resolve is left alone, and what a resolved tree spells spares no file.
    let roots = [
        (
            "cfg_attr path",
            "#[cfg_attr(all(), path = \"../../other/x.rs\")]\nmod x;\n",
        ),
        (
            "macro-generated path",
            "macro_rules! m {\n    ($n:ident) => {\n        #[path = \"../../other/x.rs\"]\n        mod $n;\n    };\n}\nm!(real);\n",
        ),
        (
            "disabled path",
            "#[path = \"../../other/x.rs\"]\n#[cfg(any())]\nmod x;\n",
        ),
        (
            "path to a missing file",
            "#[path = \"../../other/missing.rs\"]\nmod x;\n",
        ),
        (
            "non-literal include",
            "include!(concat!(\"../../other/\", \"x.rs\"));\n",
        ),
    ];
    for (label, root) in roots {
        let finding = TempRepo::create_files(&[
            ("Cargo.toml", package_manifest(SHADOWING_ENTRY)),
            ("src/lib.rs", GATE.to_string()),
            ("tests/gate/main.rs", root.to_string()),
            ("other/x.rs", DIRECT_GATE_TEST.to_string()),
            ("checks/gate.rs", "#[test]\nfn z() {}\n".to_string()),
        ])?
        .predicate()?;
        assert!(
            !matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{label}: a file no built target loads is not evidence: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn shadowed_root_loading_a_target_cargo_test_skips_does_not_raise_it() -> Result<(), String> {
    // #19642 review: other/x.rs is a target root of its own that `cargo
    // test` does not run (measured with cargo 1.100.0; the only test run is
    // `z`), and the shadowed root also loads it. A tree that holds another
    // target root is left as it was: dropping the unbuilt root would leave
    // the file reading as a plain single-parent test file.
    let targets = [
        (
            "test = false",
            "\n[[test]]\nname = \"xx\"\npath = \"other/x.rs\"\ntest = false\n",
        ),
        (
            "unmet required-features",
            "\n[[test]]\nname = \"xx\"\npath = \"other/x.rs\"\nrequired-features = [\"f\"]\n\n[features]\nf = []\n",
        ),
        (
            "bench",
            "\n[[bench]]\nname = \"b\"\npath = \"other/x.rs\"\n",
        ),
        (
            "example",
            "\n[[example]]\nname = \"e\"\npath = \"other/x.rs\"\n",
        ),
    ];
    for (label, target) in targets {
        let finding = TempRepo::create_files(&[
            (
                "Cargo.toml",
                package_manifest(&format!("{SHADOWING_ENTRY}{target}")),
            ),
            ("src/lib.rs", GATE.to_string()),
            (
                "tests/gate/main.rs",
                "#[path = \"../../other/x.rs\"]\nmod x;\n".to_string(),
            ),
            ("other/x.rs", DIRECT_GATE_TEST.to_string()),
            ("checks/gate.rs", "#[test]\nfn z() {}\n".to_string()),
        ])?
        .predicate()?;
        assert!(
            !matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{label}: a target `cargo test` skips is not evidence: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn second_loader_cargo_test_skips_does_not_settle_a_shadowed_tree() -> Result<(), String> {
    // #19642 review: tests/common/mod.rs is loaded by the shadowed
    // tests/gate/main.rs and by tests/real.rs. Only a loader `cargo test`
    // runs makes the file evidence once the unbuilt root is set aside
    // (measured with cargo 1.100.0: with `test = false` or an unmet
    // `required-features` on `real`, the only test run is `z`).
    let layout = |real: &str| {
        TempRepo::create_files(&[
            (
                "Cargo.toml",
                package_manifest(&format!("{SHADOWING_ENTRY}{real}")),
            ),
            ("src/lib.rs", GATE.to_string()),
            (
                "tests/gate/main.rs",
                "#[path = \"../common/mod.rs\"]\nmod common;\n".to_string(),
            ),
            ("tests/real.rs", "mod common;\n".to_string()),
            ("tests/common/mod.rs", DIRECT_GATE_TEST.to_string()),
            ("checks/gate.rs", "#[test]\nfn z() {}\n".to_string()),
        ])?
        .predicate()
    };
    for (label, real) in [
        (
            "test = false",
            "\n[[test]]\nname = \"real\"\npath = \"tests/real.rs\"\ntest = false\n",
        ),
        (
            "unmet required-features",
            "\n[[test]]\nname = \"real\"\npath = \"tests/real.rs\"\nrequired-features = [\"f\"]\n\n[features]\nf = []\n",
        ),
    ] {
        let finding = layout(real)?;
        assert!(
            !matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{label}: a loader `cargo test` skips builds nothing: {finding:?}"
        );
    }
    // Control: the discovered `real` target runs, so the file is its module.
    let running = layout("")?;
    assert_eq!(
        running.class,
        ExposureClass::Exposed,
        "a running loader keeps the file as evidence: {running:?}"
    );
    Ok(())
}

#[test]
fn second_loader_behind_an_unmet_cfg_gives_a_shadowed_tree_file_no_credit() -> Result<(), String> {
    // #19642 review (merged-head round): the running tests/real.rs names
    // tests/common/mod.rs only under a `cfg` this build does not meet, so
    // `cargo test` runs `z` alone (measured with cargo 1.100.0). Setting the
    // shadowed root aside must give the file's tests no credit: the reading
    // is the one the same workspace has with tests/gate/main.rs deleted.
    let layout = |shadowed_root: bool, gate: &str| {
        let mut files = vec![
            ("Cargo.toml", package_manifest(SHADOWING_ENTRY)),
            ("src/lib.rs", GATE.to_string()),
            ("tests/real.rs", format!("{gate}\nmod common;\n")),
            ("tests/common/mod.rs", DIRECT_GATE_TEST.to_string()),
            ("checks/gate.rs", "#[test]\nfn z() {}\n".to_string()),
        ];
        if shadowed_root {
            files.push((
                "tests/gate/main.rs",
                "#[path = \"../common/mod.rs\"]\nmod common;\n".to_string(),
            ));
        }
        TempRepo::create_files(&files)?.predicate()
    };
    for gate in [
        "#[cfg(windows)]",
        "#[cfg(feature = \"absent\")]",
        "#[cfg(not(test))]",
    ] {
        let finding = layout(true, gate)?;
        assert!(
            !matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{gate}: a loader the build leaves out runs nothing: {finding:?}"
        );
        let without_root = layout(false, gate)?;
        assert_eq!(
            finding.class, without_root.class,
            "{gate}: the shadowed root reads as absent: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn second_loader_in_a_nested_package_does_not_settle_a_shadowed_tree() -> Result<(), String> {
    // #19642 review: tests/common/ is a package of its own whose test loads
    // tests/common/mod.rs. `cargo test` in the outer package builds neither
    // that package nor the shadowed root (measured with cargo 1.100.0; the
    // only test run is `z`), so only the shadowed root's own package can
    // supply the running loader.
    let finding = TempRepo::create_files(&[
        ("Cargo.toml", package_manifest(SHADOWING_ENTRY)),
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/gate/main.rs",
            "#[path = \"../common/mod.rs\"]\nmod common;\n".to_string(),
        ),
        ("tests/common/mod.rs", DIRECT_GATE_TEST.to_string()),
        (
            "tests/common/Cargo.toml",
            "[package]\nname = \"cm\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("tests/common/src/lib.rs", String::new()),
        (
            "tests/common/tests/t.rs",
            "#[path = \"../mod.rs\"]\nmod common;\n".to_string(),
        ),
        ("checks/gate.rs", "#[test]\nfn z() {}\n".to_string()),
    ])?
    .predicate()?;
    assert!(
        !matches!(
            finding.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ),
        "a nested package's test is not this package's loader: {finding:?}"
    );
    Ok(())
}

#[test]
fn second_loader_discovery_off_by_inherited_edition_does_not_settle_a_shadowed_tree()
-> Result<(), String> {
    // #19642 review: the package inherits edition 2015, and with an explicit
    // `[[test]]` that turns test discovery off, so tests/real.rs is never
    // built (measured with cargo 1.100.0; the only test run is `z`). The
    // repository root here is an absolute path, where the inherited edition
    // once read as unknown and tests/real.rs passed for a running loader.
    let finding = TempRepo::create_files(&[
        (
            "Cargo.toml",
            format!(
                "[package]\nname = \"assertion-helper-credit\"\nversion = \"0.0.0\"\nedition.workspace = true\n{SHADOWING_ENTRY}\n[workspace]\n\n[workspace.package]\nedition = \"2015\"\n"
            ),
        ),
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/gate/main.rs",
            "#[path = \"../common/mod.rs\"]\nmod common;\n".to_string(),
        ),
        ("tests/real.rs", "mod common;\n".to_string()),
        ("tests/common/mod.rs", DIRECT_GATE_TEST.to_string()),
        ("checks/gate.rs", "#[test]\nfn z() {}\n".to_string()),
    ])?
    .predicate()?;
    assert!(
        !matches!(
            finding.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ),
        "a root discovery never builds is no loader: {finding:?}"
    );
    Ok(())
}

#[test]
fn file_outside_tests_that_only_a_shadowed_root_loads_does_not_expose() -> Result<(), String> {
    // #19642 review: the shadowed root's `#[path]` target sits outside
    // `tests/gate/`, and cargo compiles neither (measured with cargo
    // 1.100.0). Dropping the unbuilt root alone would leave this file
    // indexed without a parent and read `exposed`; the root's whole module
    // tree is asked together instead.
    let layout = |extra: &str, checks: &str| {
        TempRepo::create_files(&[
            ("Cargo.toml", package_manifest(extra)),
            ("src/lib.rs", GATE.to_string()),
            (
                "tests/gate/main.rs",
                "#[path = \"../../other/h.rs\"]\nmod h;\n".to_string(),
            ),
            ("other/h.rs", DIRECT_GATE_TEST.to_string()),
            ("checks/gate.rs", checks.to_string()),
        ])?
        .predicate()
    };
    let finding = layout(SHADOWING_ENTRY, "#[test]\nfn z() {}\n")?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "a file only a shadowed root loads is not evidence: {finding:?}"
    );
    // Control: the built explicit target loads the same file.
    let also_loaded = layout(SHADOWING_ENTRY, "#[path = \"../other/h.rs\"]\nmod h;\n")?;
    assert!(
        !also_loaded.related_tests.is_empty()
            && also_loaded
                .related_tests
                .iter()
                .all(|test| test.miss.is_none()),
        "a built loader keeps the file related and placed: {also_loaded:?}"
    );
    Ok(())
}

#[test]
fn path_target_that_a_built_target_loads_stays_related() -> Result<(), String> {
    // Controls for #19642. Without the shadowing entry the root is built and
    // loads the file.
    let built_root = shadowed_path_target_case("", "#[test]\nfn z() {}\n")?;
    assert_ne!(
        built_root.class,
        ExposureClass::NoStaticPath,
        "an unshadowed root keeps its #[path] target related: {built_root:?}"
    );
    assert!(
        !built_root.related_tests.is_empty(),
        "the #[path] target's test is related: {built_root:?}"
    );
    // The built explicit target loads the file as well as the shadowed root.
    let also_loaded = shadowed_path_target_case(
        SHADOWING_ENTRY,
        "#[path = \"../tests/gate/data/h.rs\"]\nmod h;\n",
    )?;
    assert!(
        !also_loaded.related_tests.is_empty(),
        "a built loader keeps the file related: {also_loaded:?}"
    );
    Ok(())
}

/// The predicate finding for a package that builds `checks/gate.rs` as its
/// only test target, plus `files` (#19651).
fn unbuilt_declarer_case(files: &[(&str, &str)]) -> Result<Finding, String> {
    let mut all = vec![
        (
            "Cargo.toml",
            package_manifest("\n[[test]]\nname = \"gate\"\npath = \"checks/gate.rs\"\n"),
        ),
        ("src/lib.rs", GATE.to_string()),
        ("checks/gate.rs", "#[test]\nfn z() {}\n".to_string()),
    ];
    all.extend(
        files
            .iter()
            .map(|(path, text)| (*path, (*text).to_string())),
    );
    TempRepo::create_files(&all)?.predicate()
}

const COMMON_INNER_TESTS: &str = "use assertion_helper_credit::gate;\n\n#[test]\nfn boundary4() {\n    assert_eq!(gate(10), true);\n    assert_eq!(gate(9), false);\n}\n";

#[test]
fn a_test_file_declared_only_by_an_unbuilt_module_does_not_expose() -> Result<(), String> {
    // #19651: cargo 1.100.0 builds the lib and checks/gate.rs only. Nothing
    // declares tests/common/mod.rs, so its `mod inner;` loads nothing and
    // boundary4 never runs. A stray `mod common;` in a file no target
    // builds spares nothing either.
    let cases: [&[(&str, &str)]; 3] = [
        &[
            ("tests/common/mod.rs", "mod inner;\n"),
            ("tests/common/inner.rs", COMMON_INNER_TESTS),
        ],
        // An unrelated `mod.rs` literal names no particular declarer.
        &[
            ("tests/common/mod.rs", "mod inner;\n"),
            ("tests/common/inner.rs", COMMON_INNER_TESTS),
            ("notes/paths.rs", "const P: &str = \"other/mod.rs\";\n"),
        ],
        &[
            ("notes/stray.rs", "mod common;\n"),
            ("tests/common/mod.rs", COMMON_INNER_TESTS),
        ],
    ];
    for files in cases {
        let finding = unbuilt_declarer_case(files)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "the only declarer is never built: {files:?} {finding:?}"
        );
        assert!(finding.related_tests.is_empty(), "{finding:?}");
    }
    Ok(())
}

#[test]
fn a_test_file_declared_through_a_built_chain_still_exposes() -> Result<(), String> {
    // Controls for #19651: boundary4 stays related once a built target
    // declares the chain, through a `#[path]` module or nested `mod`s.
    let cases: [&[(&str, &str)]; 3] = [
        &[
            (
                "checks/gate.rs",
                "#[path = \"../tests/common/mod.rs\"]\nmod common;\n",
            ),
            ("tests/common/mod.rs", "mod inner;\n"),
            ("tests/common/inner.rs", COMMON_INNER_TESTS),
        ],
        &[
            ("src/lib.rs", &format!("{GATE}#[cfg(test)]\nmod common;\n")),
            ("src/common/mod.rs", "mod inner;\n"),
            (
                "src/common/inner.rs",
                "use crate::gate;\n\n#[test]\nfn boundary4() {\n    assert_eq!(gate(10), true);\n    assert_eq!(gate(9), false);\n}\n",
            ),
        ],
        &[
            ("src/lib.rs", &format!("{GATE}#[cfg(test)]\nmod outer;\n")),
            ("src/outer.rs", "mod middle;\n"),
            ("src/outer/middle.rs", "mod inner;\n"),
            (
                "src/outer/middle/inner.rs",
                "use crate::gate;\n\n#[test]\nfn boundary4() {\n    assert_eq!(gate(10), true);\n    assert_eq!(gate(9), false);\n}\n",
            ),
        ],
    ];
    for files in cases {
        let finding = unbuilt_declarer_case(files)?;
        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "boundary4"),
            "a built chain declares the test file, so it stays related: {files:?} {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn src_tests_module_check_helper_does_not_expose() -> Result<(), String> {
    let finding = TempRepo::create_files(&[
        ("src/lib.rs", format!("{GATE}mod tests;\n")),
        ("src/tests/mod.rs", "mod gate;\n".to_string()),
        (
            "src/tests/gate.rs",
            format!(
                "use crate::gate;\n\n{}#[test]\nfn boundary() {{\n{}}}",
                check_eq_helper(),
                boundary_calls()
            ),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "src/tests/ is a module directory, not an integration target: {finding:?}"
    );
    Ok(())
}

#[test]
fn integration_helper_that_names_the_owner_twice_does_not_expose() -> Result<(), String> {
    let finding = TempRepo::create_files(&[
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/gate.rs",
            integration_source(
                "fn check(input: u32, want: bool) {\n    let _ = gate(input);\n    assert_eq!(gate(input), want);\n}\n",
            ),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "#6482 single-owner-mention gate must still refuse: {finding:?}"
    );
    Ok(())
}

#[test]
fn integration_helper_path_qualified_owner_does_not_expose() -> Result<(), String> {
    // #6482 borrows only a bare owner call. `mylib::gate` in the issue
    // write-up is the crate-path spelling; the cfg(test) equivalent is
    // `use super::*; gate(..)`, which the positive test uses.
    let finding = TempRepo::create_files(&[
        ("src/lib.rs", GATE.to_string()),
        (
            "tests/gate.rs",
            format!(
                "fn check(input: u32, want: bool) {{\n    assert_eq!(assertion_helper_credit::gate(input), want);\n}}\n#[test]\nfn boundary() {{\n{}}}",
                boundary_calls()
            ),
        ),
    ])?
    .predicate()?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a path-qualified owner call is not the #6482 bare-call loan: {finding:?}"
    );
    Ok(())
}

fn callback_findings(helper: &str, calls: &str) -> Result<Vec<Finding>, String> {
    let repo = TempRepo::create(&tests_module(helper, calls))?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    assert_eq!(
        output.findings.len(),
        2,
        "premise: both changed gate probes"
    );
    for family in [ProbeFamily::Predicate, ProbeFamily::ReturnValue] {
        assert_eq!(
            output
                .findings
                .iter()
                .filter(|finding| finding.probe.family == family)
                .count(),
            1,
            "premise: exactly one {family:?} finding"
        );
    }
    for finding in &output.findings {
        assert_eq!(finding.probe.location.line, 2, "{finding:?}");
        assert_eq!(finding.source_currentness.as_str(), "candidate_current");
        assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
        assert_eq!(finding.related_tests[0].name, "boundary", "{finding:?}");
    }
    Ok(output.findings)
}

#[test]
fn cloned_unused_callbacks_have_no_public_observation_or_oracle() -> Result<(), String> {
    let helper = "    fn run_test(want: bool, _f: impl FnOnce() -> bool) {\n        assert_eq!(want, true);\n    }\n";
    for calls in [
        "        run_test(true, || gate(10));\n",
        "        let c = || gate(10);\n        run_test(true, c.clone());\n",
        "        let c = || gate(10);\n        let d = c.clone();\n        run_test(true, d);\n",
    ] {
        for finding in callback_findings(helper, calls)? {
            assert_eq!(
                finding.class,
                ExposureClass::ReachableUnrevealed,
                "{calls}: {finding:?}"
            );
            assert_eq!(
                state(&finding.ripr.reveal.observe.state),
                "No",
                "{finding:?}"
            );
            let test = &finding.related_tests[0];
            assert_eq!(test.oracle.as_deref(), None, "{finding:?}");
            assert_eq!(state(&test.oracle_strength), "None", "{finding:?}");
            assert_eq!(state(&test.oracle_kind), "Unknown", "{finding:?}");
        }
    }
    Ok(())
}

#[test]
fn invoked_literal_and_ordinary_value_clones_keep_public_oracles() -> Result<(), String> {
    let callback = "    fn run_test(want: bool, f: impl FnOnce() -> bool) {\n        let got = f();\n        assert_eq!(got, want);\n    }\n";
    let value = "    fn run_test(want: bool, got: bool) {\n        assert_eq!(got, want);\n    }\n";
    for (helper, calls) in [
        (callback, "        run_test(true, || gate(10));\n"),
        (value, "        run_test(true, gate(10).clone());\n"),
        (
            value,
            "        let got = gate(10);\n        run_test(true, got.clone());\n",
        ),
        (
            value,
            "        let got = gate(10);\n        let cloned = got.clone();\n        run_test(true, cloned);\n",
        ),
    ] {
        for finding in callback_findings(helper, calls)? {
            assert_eq!(
                state(&finding.ripr.reveal.observe.state),
                "Yes",
                "{finding:?}"
            );
            let test = &finding.related_tests[0];
            assert_eq!(test.oracle.as_deref(), Some("assert_eq!(got, want);"));
            assert_eq!(state(&test.oracle_strength), "Strong", "{finding:?}");
            assert_eq!(state(&test.oracle_kind), "ExactValue", "{finding:?}");
        }
    }
    Ok(())
}

#[test]
fn cloned_callbacks_keep_repo_audit_oracles_on_repeated_analysis() -> Result<(), String> {
    let unused = "    fn run_test(want: bool, _f: impl FnOnce() -> bool) {\n        assert_eq!(want, true);\n    }\n";
    let eager = "    fn run_test(want: bool, f: impl FnOnce() -> bool) {\n        let got = f();\n        assert_eq!(got, want);\n    }\n";
    let value = "    fn run_test(want: bool, got: bool) {\n        assert_eq!(got, want);\n    }\n";
    for (helper, calls, credited) in [
        (unused, "        run_test(true, || gate(10));\n", false),
        (
            unused,
            "        let c = || gate(10);\n        run_test(true, c.clone());\n",
            false,
        ),
        (
            unused,
            "        let c = || gate(10);\n        let d = c.clone();\n        run_test(true, d);\n",
            false,
        ),
        (eager, "        run_test(true, || gate(10));\n", true),
        (value, "        run_test(true, gate(10).clone());\n", true),
    ] {
        let repo = TempRepo::create(&tests_module(helper, calls))?;
        // The same workspace is analyzed twice, allowing the normal cache path
        // to reuse its first result. Both passes must obey the oracle contract.
        for pass in ["first", "repeat"] {
            let output = check_workspace(CheckInput {
                root: repo.root.clone(),
                mode: Mode::Draft,
                format: OutputFormat::RepoExposureJson,
                ..CheckInput::default()
            })?;
            let rendered = ripr::render_check(&output, &OutputFormat::RepoExposureJson)?;
            let report: serde_json::Value =
                serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
            let seams = report["seams"].as_array().ok_or("premise: seam array")?;
            assert_eq!(seams.len(), 2, "{pass}: {calls}: {report}");
            for kind in ["predicate_boundary", "return_value"] {
                assert_eq!(
                    seams.iter().filter(|seam| seam["kind"] == kind).count(),
                    1,
                    "premise: exactly one {kind} seam: {report}"
                );
            }
            for seam in seams {
                assert_eq!(seam["owner"], "src/lib.rs::gate", "{report}");
                assert_eq!(seam["expression"], "input >= 10", "{report}");
                assert_eq!(
                    seam["grip_class"],
                    if credited {
                        "strongly_gripped"
                    } else {
                        "reachable_unrevealed"
                    },
                    "{pass}: {calls}: {report}"
                );
                assert_eq!(
                    seam["evidence"]["observe"],
                    if credited { "yes" } else { "no" }
                );
                let tests = seam["related_tests"]
                    .as_array()
                    .ok_or("premise: related tests")?;
                assert_eq!(tests.len(), 1, "{report}");
                assert_eq!(tests[0]["name"], "boundary", "{report}");
                assert_eq!(tests[0]["file"], "src/lib.rs", "{report}");
                assert_eq!(
                    tests[0]["oracle_strength"],
                    if credited { "strong" } else { "none" }
                );
                assert_eq!(
                    tests[0]["oracle_kind"],
                    if credited { "exact_value" } else { "unknown" }
                );
            }
        }
    }
    Ok(())
}

/// The changed predicate read under a helper whose body is `body`.
fn under_helper(body: &str) -> Result<Finding, String> {
    let helper = format!("    fn check(input: u32, want: bool) {{\n{body}    }}\n");
    TempRepo::create(&tests_module(&helper, "        check(10, true);\n"))?.predicate()
}

#[test]
fn a_fn_the_helper_declares_for_its_message_does_not_hide_the_owner_call() -> Result<(), String> {
    // #20607: `shown` is called only for the failure message, and nothing in
    // it calls or asserts, so the helper's call and assertion are lent.
    for body in [
        "        fn shown(seen: bool) -> u8 {\n            if seen { 1 } else { 0 }\n        }\n        assert_eq!(gate(input), want, \"{}\", shown(want));\n",
        "        assert_eq!(gate(input), want, \"{}\", shown(want));\n        fn shown(seen: bool) -> u8 {\n            if seen { 1 } else { 0 }\n        }\n",
    ] {
        let finding = under_helper(body)?;
        assert!(
            state(&finding.ripr.reach.state).contains("Yes"),
            "{body}: {finding:?}"
        );
        assert!(
            finding.related_tests.iter().any(|test| {
                test.name == "boundary"
                    && test
                        .oracle
                        .as_deref()
                        .is_some_and(|oracle| oracle.starts_with("assert_eq!(gate(input), want"))
            }),
            "{body}: the helper's assertion is lent: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_fn_the_helper_declares_lends_nothing_of_its_own() -> Result<(), String> {
    // Controls: the owner call or the assertion sits in a nested `fn` nobody
    // calls, the nested `fn` is what the name `gate` means, or it stands
    // between the owner's result and the assertion.
    for body in [
        "        fn never(input: u32) {\n            assert_eq!(gate(input), true);\n        }\n        assert_eq!(input, 10, \"{want}\");\n",
        "        fn never(input: u32) -> bool {\n            gate(input)\n        }\n        assert_eq!(input, 10, \"{want}\");\n",
        "        fn gate(_: u32) -> bool {\n            true\n        }\n        assert_eq!(gate(input), want);\n",
        "        fn same(_: bool) -> bool {\n            true\n        }\n        assert_eq!(same(gate(input)), want);\n",
    ] {
        let finding = under_helper(body)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.oracle.is_none()),
            "{body}: no assertion is lent: {finding:?}"
        );
    }
    Ok(())
}
