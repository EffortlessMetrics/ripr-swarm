//! Public consumer controls for uncertain owner reach (#7593).
//! Runtime doctest and example contrasts are independently retained with the PR.

use ripr::{CheckInput, ExposureClass, OutputFormat, ProbeFamily, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const INSPECT: &str = "The indexed related tests do not establish a call to the changed owner. Inspect existing tests, doctests and examples before changing assertions; they may already constrain the changed behavior. Add or strengthen a test only if that inspection finds a gap.";
/// #7756: the human render strips the single trailing period from the
/// labelled next-step value; the JSON surface keeps the producer string.
const INSPECT_RENDERED: &str = "The indexed related tests do not establish a call to the changed owner. Inspect existing tests, doctests and examples before changing assertions; they may already constrain the changed behavior. Add or strengthen a test only if that inspection finds a gap";
const EXACT: &str = "Replace broad assertions with exact equality or a property that constrains the changed returned value.";

struct Fixture(PathBuf);

impl Fixture {
    fn new(fence: &str, assertion: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-unindexed-guidance-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let fixture = Self(root);
        std::fs::write(
            fixture.0.join("Cargo.toml"),
            "[package]\nname = \"doc_probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(fixture.0.join("src/lib.rs"), format!(
            "/// Reads a big-endian u16.\n///\n/// ```{fence}\n/// assert_eq!(doc_probe::read_u16(&[0x12, 0x34]), 0x1234);\n/// ```\npub fn read_u16(bytes: &[u8]) -> u16 {{\n    (u16::from(bytes[0]) << 8) | u16::from(bytes[1])\n}}\n\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn current_test() {{ {assertion} }}\n}}\n"
        )).map_err(|error| error.to_string())?;
        std::fs::write(fixture.0.join("change.diff"),
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6,3 +6,3 @@\n pub fn read_u16(bytes: &[u8]) -> u16 {\n-    u16::from_be_bytes([bytes[0], bytes[1]])\n+    (u16::from(bytes[0]) << 8) | u16::from(bytes[1])\n }\n"
        ).map_err(|error| error.to_string())?;
        Ok(fixture)
    }

    fn input(&self) -> CheckInput {
        CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("change.diff")),
            format: OutputFormat::Json,
            ..CheckInput::default()
        }
    }

    fn replace(&self, source: &str, diff: &str) -> Result<(), String> {
        std::fs::write(self.0.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
        std::fs::write(self.0.join("change.diff"), diff).map_err(|error| error.to_string())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn unindexed_doc_assertion_prompts_inspection_without_credit_or_gap_claim() -> Result<(), String> {
    // A plain fence is a runnable doc example, indexed as a test since
    // #6648 (RIPR-SPEC-0279); see `a_runnable_doc_example_is_indexed_and_pins_the_owner`.
    for fence in ["ignore", "no_run", "compile_fail", "text"] {
        let fixture = Fixture::new(fence, "assert_eq!(2 + 2, 4);")?;
        let output = check_workspace(fixture.input())?;
        let finding = output
            .findings
            .iter()
            .find(|finding| finding.probe.family == ProbeFamily::ReturnValue)
            .ok_or("setup: expected a real return-value finding")?;
        // #14968: the smoke test's `assert_eq!(2 + 2, 4)` compares only
        // literals, so it gives no credit; the inspect-first guidance stays.
        assert_eq!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{fence}: {finding:?}"
        );
        assert_eq!(finding.ripr.reach.state.as_str(), "weak", "{fence}");
        assert!(
            !finding.related_tests.is_empty(),
            "setup: indexed smoke test must exist"
        );
        assert!(
            finding
                .related_tests
                .iter()
                .all(|test| test.name == "current_test")
        );
        assert_eq!(
            finding.recommended_next_step.as_deref(),
            Some(INSPECT),
            "{fence}"
        );
        for format in [
            OutputFormat::Json,
            OutputFormat::Human,
            OutputFormat::HumanFull,
        ] {
            let rendered = render_check(&output, &format)?;
            let words = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
            // #7756: human surfaces carry no trailing period on the labelled
            // next-step value; JSON keeps the producer string verbatim.
            let expected = if format == OutputFormat::Json {
                INSPECT
            } else {
                INSPECT_RENDERED
            };
            assert!(words.contains(expected), "{fence}: {rendered}");
        }
        let explanation = ripr::explain_finding_with_input(fixture.input(), &finding.id)?;
        let words = explanation.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.contains(INSPECT_RENDERED), "{fence}: {explanation}");
    }
    Ok(())
}

#[test]
fn a_runnable_doc_example_is_indexed_and_pins_the_owner() -> Result<(), String> {
    // Contrast for the refused fences above: rustdoc runs a plain fence, so
    // its exact assertion is a related test that pins the changed return.
    let fixture = Fixture::new("", "assert_eq!(2 + 2, 4);")?;
    let output = check_workspace(fixture.input())?;
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::ReturnValue)
        .ok_or("setup: expected a real return-value finding")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "src/lib.rs - read_u16 (line 3)"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn weak_direct_owner_assertion_keeps_exact_value_advice() -> Result<(), String> {
    let fixture = Fixture::new("ignore", "assert!(super::read_u16(&[0x12, 0x34]) > 0);")?;
    let output = check_workspace(fixture.input())?;
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::ReturnValue)
        .ok_or("setup: expected a real return-value finding")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert_eq!(finding.ripr.reach.state.as_str(), "yes");
    assert!(finding.related_tests.iter().any(|test| {
        test.relation_reason
            .is_some_and(|reason| reason.as_str() == "direct_owner_call")
    }));
    assert_eq!(finding.recommended_next_step.as_deref(), Some(EXACT));
    Ok(())
}

#[test]
fn wrapper_error_retains_specific_guidance_for_proximity_reach() -> Result<(), String> {
    let fixture = Fixture::new("no_run", "assert_eq!(2 + 2, 4);")?;
    fixture.replace(
        "pub fn raw() -> Result<u16, std::io::Error> { Ok(0x1234) }\n/// ```no_run\n/// assert_eq!(doc_probe::boxed().unwrap(), 0x1234);\n/// ```\npub fn boxed() -> Result<u16, Box<dyn std::error::Error>> {\n    raw().map_err(|error| error.into())\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn current_test() { assert_eq!(2 + 2, 4); }\n}\n",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6,1 +6,1 @@\n-    raw().map_err(|error| Box::new(error) as Box<dyn std::error::Error>)\n+    raw().map_err(|error| error.into())\n",
    )?;
    let output = check_workspace(fixture.input())?;
    assert_eq!(output.findings.len(), 2, "setup: two wrapper probes");
    for finding in &output.findings {
        // #14968: the literal-only smoke test gives no credit, but the typed
        // wrapper limitation and its guidance stay (RIPR-SPEC-0094).
        assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
        assert_eq!(finding.ripr.reach.state.as_str(), "weak");
        assert!(!finding.related_tests.is_empty());
        assert!(finding.related_tests.iter().all(|test| {
            test.relation_reason
                .is_some_and(|reason| reason.as_str() == "same_test_file")
        }));
        assert_eq!(
            finding.recommended_next_step.as_deref(),
            Some(
                "Typed static limitation (wrapper_error_binding_unresolved): ripr cannot statically establish that this boxed wrapper conversion carries the callee's error variant, so an existing exact downcast witness is not statically creditable. Verify via real mutation testing or deeper conversion modeling."
            )
        );
    }
    Ok(())
}

#[test]
fn assertion_helper_retains_oracle_inspection_guidance() -> Result<(), String> {
    let fixture = Fixture::new("no_run", "assert_eq!(2 + 2, 4);")?;
    fixture.replace(
        "/// ```no_run\n/// doc_probe::assert_expected(0x1234);\n/// ```\npub fn assert_expected(value: u16) {\n    if value >= 100 {\n        assert_eq!(value, 0x1234);\n    }\n}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn current_test() { assert_eq!(2 + 2, 4); }\n}\n",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,1 +5,1 @@\n-    if value > 100 {\n+    if value >= 100 {\n",
    )?;
    let output = check_workspace(fixture.input())?;
    assert_eq!(
        output.findings.len(),
        1,
        "setup: one assertion-helper probe"
    );
    let finding = &output.findings[0];
    assert_eq!(finding.class, ExposureClass::PropagationUnknown);
    assert_eq!(finding.ripr.reach.state.as_str(), "weak");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("owner_shape: assertion_shaped"))
    );
    assert_eq!(
        finding.recommended_next_step.as_deref(),
        Some(
            "The changed owner is an assertion helper (its body is dominated by assert*/expect calls and nothing outside tests calls it); inspect the inputs and behavior this helper checks, including any existing boundary or negative-path assertions. Add or tighten a test only if this finds a gap; compare old and new code with the project's configured test runner (`cargo test` for ordinary Cargo tests). The static class may remain unknown."
        )
    );
    Ok(())
}

#[test]
fn owner_named_test_that_never_calls_the_owner_prompts_inspection() -> Result<(), String> {
    // #10053: a test linked only because its name contains the owner's name
    // never runs the owner, so the weak-reach finding must not tell the
    // reader to strengthen that test's assertion. `RUN` hands `run2` on, so
    // ripr cannot say that nothing runs it (#21356).
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-owner-named-guidance-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = Fixture(root.clone());
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"owner_named\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        "src/lib.rs",
        "pub fn compute(n: u32) -> u32 {\n    if n > 5 {\n        return n * 3;\n    }\n    n\n}\n\npub fn run2(n: u32) -> u32 {\n    compute(n)\n}\n\npub const RUN: fn(u32) -> u32 = run2;\n\npub fn ready(flag: bool) -> bool {\n    flag\n}\n",
    )?;
    write(
        "tests/other.rs",
        "use owner_named::ready;\n\n#[test]\nfn compute_flags_are_independent() {\n    assert_eq!(ready(false), false);\n}\n",
    )?;
    write(
        "change.diff",
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,5 +1,5 @@\n pub fn compute(n: u32) -> u32 {\n     if n > 5 {\n-        return n * 2;\n+        return n * 3;\n     }\n     n\n }\n",
    )?;
    let output = check_workspace(guard.input())?;
    let finding = output
        .findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::ReturnValue)
        .ok_or("setup: expected a return-value finding")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert_eq!(finding.ripr.reach.state.as_str(), "weak");
    assert!(
        !finding.related_tests.is_empty()
            && finding.related_tests.iter().all(|test| {
                test.name == "compute_flags_are_independent"
                    && test.relation_reason == Some(ripr::domain::RelationReason::OwnerNamedTest)
            }),
        "setup: the only related test is the owner-named one: {finding:?}"
    );
    assert_eq!(finding.recommended_next_step.as_deref(), Some(INSPECT));
    assert_ne!(finding.recommended_next_step.as_deref(), Some(EXACT));
    Ok(())
}
