//! Public-API controls for owners reached without a call ripr can place
//! (RIPR-SPEC-0240, #9442, #9443).
//!
//! A test that passes the owner as a function value, a macro that generates
//! the owner, and an executor helper wrapping the owner's call read as
//! `static_unknown` under `rust_indirect_owner_call_unresolved`. A `cfg_attr`
//! that introduces `test` is an ordinary test, and a comment after the tail
//! does not change what the owner returns. Each control below changes one
//! thing about the shape and keeps the gap.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-indirect-owner-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"indirect-owner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        self.findings_with(true)
    }

    /// `include_unchanged_tests: false` narrows the index, so
    /// `workspace_index_complete` is false (#13041 review).
    fn findings_with(&self, include_unchanged_tests: bool) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A one-line edit of `line` in `src/lib.rs`.
fn diff(line: usize, before: &str, after: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{before}
+{after}
"
    )
}

/// Every finding on `line`: one edit can carry several probes.
fn findings_on(lib: &str, diff: &str, line: usize) -> Result<Vec<Finding>, String> {
    let findings = TempRepo::create(lib, diff)?.findings()?;
    let on_line: Vec<Finding> = findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if on_line.is_empty() {
        return Err(format!("premise: a finding on line {line}"));
    }
    Ok(on_line)
}

const LIMIT: &str = "rust_indirect_owner_call_unresolved";

fn is_gap(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
    )
}

fn limited(finding: &Finding) -> bool {
    finding.static_limit_kind.map(|kind| kind.as_str()) == Some(LIMIT)
}

fn summary(findings: &[Finding]) -> Vec<(&'static str, &'static str, Option<&'static str>)> {
    findings
        .iter()
        .map(|f| {
            (
                f.probe.family.as_str(),
                f.class.as_str(),
                f.static_limit_kind.map(|kind| kind.as_str()),
            )
        })
        .collect()
}

/// The 1-based line of the first line of `lib` that is exactly `text`.
fn line_of(lib: &str, text: &str) -> Result<usize, String> {
    lib.lines()
        .position(|line| line == text)
        .map(|at| at + 1)
        .ok_or_else(|| format!("premise: `{text}` is a line of the source"))
}

/// Edit the line `before` of `lib` to `after` and score the finding on it.
fn edited(lib: &str, before: &str, after: &str) -> Result<Vec<Finding>, String> {
    let line = line_of(lib, before)?;
    let lib = lib.replacen(before, after, 1);
    findings_on(&lib, &diff(line, before, after), line)
}

/// Some finding on the line carries the limit and none is still a gap.
fn withheld(lib: &str, before: &str, after: &str, label: &str) -> Result<(), String> {
    let findings = edited(lib, before, after)?;
    if findings.iter().any(is_gap)
        || findings
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed)
        || !findings.iter().any(limited)
    {
        return Err(format!(
            "{label}: expected the indirect-owner limit, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

/// No finding carries the limit and some finding is still a gap.
fn keeps_gap(lib: &str, before: &str, after: &str, label: &str) -> Result<(), String> {
    let findings = edited(lib, before, after)?;
    if findings.iter().any(limited) || !findings.iter().any(is_gap) {
        return Err(format!(
            "{label}: expected the gap to stay, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

/// Every finding on the line is `exposed`.
fn credited(lib: &str, before: &str, after: &str, label: &str) -> Result<(), String> {
    let findings = edited(lib, before, after)?;
    if findings
        .iter()
        .any(|finding| finding.class != ExposureClass::Exposed)
    {
        return Err(format!(
            "{label}: expected exposed, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

/// No finding on the edited line is credited (`exposed`).
fn not_credited(lib: &str, before: &str, after: &str, label: &str) -> Result<(), String> {
    let findings = edited(lib, before, after)?;
    if findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed)
    {
        return Err(format!(
            "{label}: expected no exposure credit, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

const BEFORE: &str = "    x + 1";
const AFTER: &str = "    1 + x";

fn values(test: &str) -> String {
    format!(
        "pub fn inc(x: u32) -> u32 {{
    x + 1
}}

#[cfg(test)]
mod tests {{
    use super::*;

{test}}}
"
    )
}

#[test]
fn a_path_value_in_an_argument_is_credited_by_the_path_value_pin() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn mapped() {
        assert_eq!(vec![1, 2].into_iter().map(inc).collect::<Vec<_>>(), vec![2, 3]);
    }
",
    );
    credited(&lib, BEFORE, AFTER, "path value")
}

#[test]
fn an_unresolved_path_value_in_map_keeps_the_gap() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn mapped() {
        assert_eq!(vec![1, 2].into_iter().map(not_inc).collect::<Vec<_>>(), vec![2, 3]);
    }
",
    );
    not_credited(&lib, BEFORE, AFTER, "unresolved path in map")
}

#[test]
fn a_shadowed_owner_name_in_map_keeps_the_gap() -> Result<(), String> {
    let lib = values(
        "    fn other(x: u32) -> u32 { x + 9 }
    #[test]
    fn mapped() {
        let inc = other;
        assert_eq!(vec![1, 2].into_iter().map(inc).collect::<Vec<_>>(), vec![2, 3]);
    }
",
    );
    keeps_gap(&lib, BEFORE, AFTER, "shadowed owner in map")
}

#[test]
fn a_foreign_same_name_module_in_map_keeps_the_gap() -> Result<(), String> {
    let lib = with_other_module(&values(
        "    #[test]
    fn mapped() {
        assert_eq!(vec![1, 2].into_iter().map(other::inc).collect::<Vec<_>>(), vec![10, 11]);
    }
",
    ));
    keeps_gap(&lib, BEFORE, AFTER, "foreign same-name module in map")
}

#[test]
fn a_typed_function_pointer_binding_is_credited_by_the_pointer_pin() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn through_pointer() {
        let f: fn(u32) -> u32 = inc;
        assert_eq!(f(2), 3);
    }
",
    );
    // #9478 reads a safe typed function-pointer call as a pin on the owner's
    // return, so the limit never needs to apply.
    credited(&lib, BEFORE, AFTER, "typed pointer binding")
}

#[test]
fn an_untyped_function_value_binding_is_a_limit_not_a_gap() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn through_value() {
        let f = inc;
        assert!([2].map(f)[0] > 0);
    }
",
    );
    withheld(&lib, BEFORE, AFTER, "untyped value binding")
}

/// #21498: a local that only stands for a function is that function.
#[test]
fn a_function_bound_to_a_local_and_only_called_reads_as_the_direct_call() -> Result<(), String> {
    let test = |body: &str| {
        values(&format!(
            "    fn other(x: u32) -> u32 {{ x + 9 }}
    #[test]
    fn through_local() {{
{body}
    }}
"
        ))
    };
    for exact in [
        "        let f = inc;\n        assert_eq!(f(2), 3);",
        "        let f = super::inc;\n        let got = f(2);\n        assert_eq!(got, 3);",
        "        let f = inc;\n        assert_eq!(f(0), 1);\n        assert_eq!(f(2), 3);",
    ] {
        credited(&test(exact), BEFORE, AFTER, exact)?;
    }
    // The assertion is what it would be on a direct call: too loose here.
    let loose = "        let f = inc;\n        assert!(f(2) > 0);";
    keeps_gap(&test(loose), BEFORE, AFTER, loose)?;
    for another in [
        "        let f = other;\n        assert_eq!(f(2), 11);\n        let _ = inc(1);",
        "        let f = inc;\n        let f = other;\n        assert_eq!(f(2), 11);",
        "        let inc = other;\n        let f = inc;\n        assert_eq!(f(2), 11);",
    ] {
        not_credited(&test(another), BEFORE, AFTER, another)?;
    }
    Ok(())
}

#[test]
fn a_function_value_outside_any_test_keeps_the_gap() -> Result<(), String> {
    let lib = "pub const STEP: fn(u32) -> u32 = inc;

pub fn inc(x: u32) -> u32 {
    x + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive() {
        assert!(inc(1) > 0);
    }
}
";
    keeps_gap(lib, BEFORE, AFTER, "value only in production code")
}

#[test]
fn a_local_named_like_the_owner_keeps_the_gap() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        let inc = 5;
        assert!(inc > 0);
        assert!(super::inc(1) > 0);
    }
",
    );
    keeps_gap(&lib, BEFORE, AFTER, "local shadows the owner name")
}

#[test]
fn a_direct_weak_assertion_keeps_the_gap() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        assert!(inc(1) > 0);
    }
",
    );
    keeps_gap(&lib, BEFORE, AFTER, "direct weak assertion")
}

/// A `use super::inc;` inside a `macro_rules!` body is token text. A macro that
/// is defined but never invoked is inert, so it must not read as the owner
/// passed as a value and withhold the direct weak test's gap (#12231).
#[test]
fn an_unused_macro_definition_naming_the_owner_keeps_the_gap() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        macro_rules! unused {
            () => {
                use super::inc;
            };
        }
        assert!(inc(1) > 0);
    }
",
    );
    keeps_gap(&lib, BEFORE, AFTER, "unused macro definition")
}

/// The same definition, invoked, may expand into the test: the limit stays.
#[test]
fn an_invoked_macro_definition_naming_the_owner_keeps_the_limit() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        macro_rules! used {
            () => {
                use super::inc;
            };
        }
        used!();
        assert!(inc(1) > 0);
    }
",
    );
    withheld(&lib, BEFORE, AFTER, "invoked macro definition")
}

/// A forwarded invocation never spells `unused!`: the name is a bare token
/// argument that `$m!()` expands, so the definition is not inert (#12231).
#[test]
fn a_forwarded_macro_invocation_keeps_the_limit() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        macro_rules! unused {
            () => {
                use super::inc;
            };
        }
        macro_rules! forward {
            ($m:ident) => {
                $m!();
            };
        }
        forward!(unused);
        assert!(inc(1) > 0);
    }
",
    );
    withheld(&lib, BEFORE, AFTER, "forwarded macro invocation")
}

/// A comment between the name and `!` is still an invocation (#12231).
#[test]
fn a_comment_separated_macro_invocation_keeps_the_limit() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        macro_rules! used {
            () => {
                use super::inc;
            };
        }
        used/*note*/!();
        assert!(inc(1) > 0);
    }
",
    );
    withheld(&lib, BEFORE, AFTER, "comment-separated macro invocation")
}

/// `include!` can expand an invocation this scan never sees (#12231 review).
#[test]
fn an_include_expansion_keeps_a_local_macro_live() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        macro_rules! unused {
            () => {
                use super::inc;
            };
        }
        include!(\"invocation.rs\");
        assert!(inc(1) > 0);
    }
",
    );
    withheld(&lib, BEFORE, AFTER, "include expansion")
}

/// An out-of-line `#[path]` module can invoke a local macro (#12231 review).
#[test]
fn a_path_module_keeps_a_local_macro_live() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        macro_rules! unused {
            () => {
                use super::inc;
            };
        }
        #[path = \"child.rs\"]
        mod child;
        assert!(inc(1) > 0);
    }
",
    );
    withheld(&lib, BEFORE, AFTER, "path module")
}

/// A body the shared parser refuses cannot prove a declaration range, so the
/// bare-name fold and the mention scan must stay silent there. A parse
/// artifact must never withdraw a real gap under the indirect-owner limit's
/// no-gap reading; the composed analysis answers with a typed unknown instead
/// (RIPR-SPEC-0240, #10162 review).
#[test]
fn a_parse_refused_test_body_never_reads_as_the_indirect_owner_limit() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        use super::inc;
        assert_eq!(inc(1), 2);
        let x = ;
    }
",
    );
    let findings = edited(&lib, BEFORE, AFTER)?;
    if findings.iter().any(limited) || findings.iter().any(is_gap) {
        return Err(format!(
            "parse-refused body: expected a typed unknown without the indirect-owner limit or a claimed gap, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

fn with_other_module(lib: &str) -> String {
    lib.replacen(
        "#[cfg(test)]",
        "pub mod other {
    pub fn inc(x: u32) -> u32 {
        x + 9
    }
}

#[cfg(test)]",
        1,
    )
}

#[test]
fn an_unrelated_qualified_value_beside_a_direct_call_keeps_the_gap() -> Result<(), String> {
    let lib = with_other_module(&values(
        "    #[test]
    fn positive() {
        assert!(inc(1) > 0);
        assert_eq!([1, 2].map(other::inc), [10, 11]);
    }
",
    ));
    keeps_gap(
        &lib,
        BEFORE,
        AFTER,
        "value of a different same-leaf function",
    )
}

#[test]
fn the_owners_own_qualified_value_beside_a_direct_call_is_a_limit() -> Result<(), String> {
    let lib = with_other_module(&values(
        "    #[test]
    fn positive() {
        assert!(inc(1) > 0);
        assert_eq!([1, 2].map(super::inc), [2, 3]);
    }
",
    ));
    withheld(&lib, BEFORE, AFTER, "value of the owner through super::")
}

#[test]
fn an_ignored_test_naming_the_owner_as_a_value_keeps_the_gap() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        assert!(inc(1) > 0);
    }

    #[test]
    #[ignore]
    fn mapped() {
        assert_eq!(vec![1, 2].into_iter().map(inc).collect::<Vec<_>>(), vec![2, 3]);
    }
",
    );
    keeps_gap(&lib, BEFORE, AFTER, "ignored value use")
}

#[test]
fn an_unrelated_pattern_binding_of_the_owner_name_keeps_the_gap() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        assert!(inc(1) > 0);
    }

    #[test]
    fn unrelated() {
        for (inc, _) in [(1, 2)] {
            assert!(inc > 0);
        }
        if let Some(inc) = Some(3) {
            assert!(inc > 0);
        }
    }
",
    );
    keeps_gap(&lib, BEFORE, AFTER, "pattern bindings named like the owner")
}

const ASYNC_OWNER: &str = "pub async fn add_tax(p: u32) -> u32 {
    p + p / 10
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    fn block_on<F: Future>(fut: F) -> F::Output {
        let mut fut = pin!(fut);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
        }
    }

    #[test]
    fn tax_is_added() {
        assert_eq!(block_on(add_tax(100)), 110);
    }
}
";
const TAX_BEFORE: &str = "    p + p / 10";
const TAX_AFTER: &str = "    p / 10 + p";

/// RIPR-SPEC-0197 rule 1: `block_on` here only polls its argument to
/// completion and returns the output, so the assertion pins the owner's
/// return exactly as `add_tax(100).await` would. Runtime truth: `p + p / 5`
/// gives 120, `p - p / 10` gives 90, and either fails `== 110`.
#[test]
fn an_owner_called_inside_a_polling_helper_is_credited() -> Result<(), String> {
    credited(ASYNC_OWNER, TAX_BEFORE, TAX_AFTER, "polling helper")
}

#[test]
fn a_polling_helper_with_a_bound_expected_value_is_credited() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let expected = 110;\n        assert_eq!(block_on(add_tax(100)), expected);",
    );
    credited(
        &lib,
        TAX_BEFORE,
        TAX_AFTER,
        "bound expected through a helper",
    )
}

/// A helper with any statement beyond the poll loop is not read as one: it
/// may count polls, time out or rewrite the output.
#[test]
fn a_helper_with_an_extra_statement_is_a_limit_not_a_gap() -> Result<(), String> {
    let lib = ASYNC_OWNER
        .replace(
            "        loop {\n            if let Poll::Ready",
            "        let _polls = 0;\n        loop {\n            if let Poll::Ready",
        )
        .replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let expected = 110;\n        assert_eq!(block_on(add_tax(100)), expected);",
        );
    withheld(
        &lib,
        TAX_BEFORE,
        TAX_AFTER,
        "helper with an extra statement",
    )
}

#[test]
fn a_helper_that_rewrites_the_output_is_a_limit_not_a_gap() -> Result<(), String> {
    let lib = ASYNC_OWNER
        .replace("<F: Future>", "<F: Future<Output = u32>>")
        .replace("return v;", "return v * 2;")
        .replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let expected = 110;\n        assert_eq!(block_on(add_tax(100)), expected);",
        );
    withheld(
        &lib,
        TAX_BEFORE,
        TAX_AFTER,
        "helper that rewrites the output",
    )
}

/// The helper is verified, but the assertion does not pin the changed value.
#[test]
fn a_polling_helper_with_a_weak_assertion_is_a_limit_not_a_gap() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "assert!(block_on(add_tax(100)) > 0);",
    );
    withheld(
        &lib,
        TAX_BEFORE,
        TAX_AFTER,
        "weak assertion through a helper",
    )
}

#[test]
fn a_polling_helper_result_used_after_a_method_call_is_a_limit_not_a_gap() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "assert_eq!(block_on(add_tax(100)).count_ones(), 6);",
    );
    withheld(&lib, TAX_BEFORE, TAX_AFTER, "method on the helper result")
}

#[test]
fn an_owner_called_inside_a_known_executor_path_is_a_limit_not_a_gap() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "assert_eq!(futures::executor::block_on(add_tax(100)), 110);",
    );
    withheld(&lib, TAX_BEFORE, TAX_AFTER, "executor path")
}

#[test]
fn a_helper_that_is_not_an_executor_keeps_the_gap() -> Result<(), String> {
    let lib = ASYNC_OWNER
        .replace(
            "fn block_on<F: Future>(fut: F) -> F::Output {",
            "fn block_on<F>(fut: F) -> F {",
        )
        .replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "assert!(passthrough(add_tax(100)).is_some());",
        )
        .replace(
            "fn block_on<F>(fut: F) -> F {",
            "fn passthrough<F>(fut: F) -> Option<F> {",
        )
        .replace(
            "let mut fut = pin!(fut);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
        }",
            "Some(fut)",
        )
        .replace(
            "use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};
",
            "",
        );
    keeps_gap(&lib, TAX_BEFORE, TAX_AFTER, "non-executor helper")
}

#[test]
fn an_owner_among_several_executor_arguments_keeps_the_gap() -> Result<(), String> {
    let lib = ASYNC_OWNER
        .replace(
            "fn block_on<F: Future>(fut: F) -> F::Output {",
            "fn block_on<F: Future>(fut: F, _extra: u32) -> F::Output {",
        )
        .replace("block_on(add_tax(100))", "block_on(add_tax(100), 1)");
    keeps_gap(&lib, TAX_BEFORE, TAX_AFTER, "second argument")
}

const MACRO_OWNER: &str = "macro_rules! def_add {
    ($name:ident, $n:expr) => {
        pub fn $name(x: u32) -> u32 {
            x + $n
        }
    };
}

def_add!(add_five, 5);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_is_added() {
        assert_eq!(add_five(1), 6);
    }
}
";

/// [`MACRO_OWNER`] with an assertion that does not pin the generated
/// function's return.
fn weak_macro_owner() -> Result<String, String> {
    let lib = MACRO_OWNER.replace("assert_eq!(add_five(1), 6);", "assert!(add_five(1) > 0);");
    if lib == MACRO_OWNER {
        return Err("premise: the weak control changes the assertion".to_string());
    }
    Ok(lib)
}

#[test]
fn an_owner_generated_by_an_item_macro_is_a_limit_not_a_gap() -> Result<(), String> {
    withheld(
        &weak_macro_owner()?,
        "def_add!(add_five, 5);",
        "def_add!(add_five, 2 + 3);",
        "item macro",
    )
}

const EXPANDED_ADVICE: &str = "ripr reads the generated function";

/// The withheld finding on the edited invocation line, and its advice.
fn generated_owner_advice(lib: &str, before: &str, after: &str) -> Result<String, String> {
    let findings = edited(lib, before, after)?;
    let withheld: Vec<&Finding> = findings.iter().filter(|f| limited(f)).collect();
    let [finding] = withheld.as_slice() else {
        return Err(format!(
            "premise: one withheld finding, got {:?}",
            summary(&findings)
        ));
    };
    if findings.iter().any(is_gap)
        || findings
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed)
    {
        return Err(format!(
            "no gap or credit expected, got {:?}",
            summary(&findings)
        ));
    }
    finding
        .recommended_next_step
        .clone()
        .ok_or_else(|| "premise: a withheld finding carries advice".to_string())
}

/// #9478 (RIPR-SPEC-0197 generated owners): a one-line edit of an
/// invocation whose same-file definition fits the bounded expansion is read
/// as the edit of the generated function's tail, and the exact assertion on
/// its return credits it through the owner-return pin.
#[test]
fn an_expandable_owner_macro_edit_pinned_exactly_is_credited() -> Result<(), String> {
    let findings = edited(
        MACRO_OWNER,
        "def_add!(add_five, 5);",
        "def_add!(add_five, 2 + 3);",
    )?;
    if findings.is_empty()
        || findings
            .iter()
            .any(|finding| finding.class != ExposureClass::Exposed)
    {
        return Err(format!(
            "expected the invocation edit credited, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

/// #19550: a qualified `super::` call of the generated owner credits the edit.
#[test]
fn a_generated_owner_called_through_super_is_credited() -> Result<(), String> {
    let lib = "macro_rules! def_add {
    ($name:ident, $n:expr) => {
        pub fn $name(x: u32) -> u32 {
            x + $n
        }
    };
}

def_add!(add_five, 5);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn five_is_added() {
        assert_eq!(super::add_five(1), 6);
    }
}
";
    credited(
        lib,
        "def_add!(add_five, 5);",
        "def_add!(add_five, 2 + 3);",
        "super:: call",
    )
}

/// #19550: when the macro template spells the owner's name, the transcriber
/// is not a rival definition.
#[test]
fn a_generated_owner_whose_template_spells_the_name_is_credited() -> Result<(), String> {
    let lib = "macro_rules! def_add {
    ($n:expr) => {
        pub fn add_five(x: u32) -> u32 {
            x + $n
        }
    };
}

def_add!(5);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_is_added() {
        assert_eq!(add_five(1), 6);
    }
}
";
    credited(lib, "def_add!(5);", "def_add!(2 + 3);", "name in template")
}

/// #19550: bare calls from an `r#` module match the owner's nesting.
#[test]
fn a_generated_owner_inside_an_r_module_is_credited() -> Result<(), String> {
    let lib = "mod r#type {
    macro_rules! def_add {
        ($name:ident, $n:expr) => {
            pub fn $name(x: u32) -> u32 {
                x + $n
            }
        };
    }

    def_add!(add_five, 5);
}

#[cfg(test)]
mod tests {
    use super::r#type::*;

    #[test]
    fn five_is_added() {
        assert_eq!(add_five(1), 6);
    }
}
";
    credited(
        lib,
        "    def_add!(add_five, 5);",
        "    def_add!(add_five, 2 + 3);",
        "r# module",
    )
}

/// #19550: a rival macro that may bind the owner name still withholds credit.
#[test]
fn a_generated_owner_beside_a_rival_macro_stays_withheld() -> Result<(), String> {
    let lib = MACRO_OWNER.replace(
        "def_add!(add_five, 5);",
        "macro_rules! twin { ($n:expr) => { pub fn add_five(x: u32) -> u32 { x } } }\n\
         twin!(1);\n\
         def_add!(add_five, 5);",
    );
    not_credited(
        &lib,
        "def_add!(add_five, 5);",
        "def_add!(add_five, 2 + 3);",
        "rival macro",
    )
}

/// #19550: skipping the owner's own template and `r#` prefix never lends an
/// assertion on another generated or same-named function to the changed one.
/// Each row's test passes with and without the edit.
#[test]
fn an_assertion_on_another_function_of_the_generated_name_stays_withheld() -> Result<(), String> {
    let template = "macro_rules! def_add {
    ($n:expr) => {
        pub fn add_five(x: u32) -> u32 {
            x + $n
        }
    };
}
";
    let named = "macro_rules! def_add {
    ($name:ident, $n:expr) => {
        pub fn $name(x: u32) -> u32 {
            x + $n
        }
    };
}
";
    let row = |setup: &str, local: &str| {
        format!(
            "{setup}
#[cfg(test)]
mod tests {{
    {local}

    #[test]
    fn five_is_added() {{
        assert_eq!(add_five(1), 6);
    }}
}}
"
        )
    };
    let rows = [
        (
            "the template invoked again in the test module",
            row(&format!("{template}\ndef_add!(7);\n"), "def_add!(5);"),
            "def_add!(7);",
            "def_add!(9);",
        ),
        (
            "the template invoked again in a module the test imports",
            row(
                &format!("{template}\ndef_add!(7);\npub mod other {{\n    def_add!(5);\n}}\n"),
                "use super::other::*;",
            ),
            "def_add!(7);",
            "def_add!(9);",
        ),
        (
            "a hand-written namesake in another raw module",
            row(
                &format!(
                    "pub mod r#type {{\n{named}\ndef_add!(add_five, 7);\n}}\npub mod r#match {{\n    pub fn add_five(x: u32) -> u32 {{ x + 5 }}\n}}\n"
                ),
                "use super::r#match::*;",
            ),
            "def_add!(add_five, 7);",
            "def_add!(add_five, 9);",
        ),
    ];
    for (label, lib, line, new_line) in &rows {
        not_credited(lib, line, new_line, label)?;
    }
    Ok(())
}

/// #9478: without an assertion that pins the generated function's return,
/// the expanded owner stays withheld and its advice says ripr read it.
#[test]
fn an_expandable_item_macro_owner_stays_withheld_and_says_it_was_read() -> Result<(), String> {
    let advice = generated_owner_advice(
        &weak_macro_owner()?,
        "def_add!(add_five, 5);",
        "def_add!(add_five, 2 + 3);",
    )?;
    if !advice.contains(EXPANDED_ADVICE) {
        return Err(format!("expected the expanded-owner advice, got {advice}"));
    }
    Ok(())
}

/// Each shape outside the bounded expansion keeps the unexpanded advice and
/// the same limit.
#[test]
fn an_item_macro_outside_the_bounded_expansion_keeps_the_unexpanded_advice() -> Result<(), String> {
    let second_arm = MACRO_OWNER.replace(
        "    };\n}\n\ndef_add!",
        "    };\n    ($name:ident) => {\n        pub fn $name(x: u32) -> u32 {\n            x\n        }\n    };\n}\n\ndef_add!",
    );
    let repetition = MACRO_OWNER
        .replace("($name:ident, $n:expr)", "($name:ident, $($n:expr),+)")
        .replace("x + $n", "x $(+ $n)+");
    let exported = format!("#[macro_export]\n{MACRO_OWNER}");
    let cases = [
        ("second arm", second_arm),
        ("repetition", repetition),
        ("macro_export", exported),
    ];
    for (label, lib) in cases {
        if lib == MACRO_OWNER {
            return Err(format!("premise: the {label} control changes the source"));
        }
        let advice =
            generated_owner_advice(&lib, "def_add!(add_five, 5);", "def_add!(add_five, 2 + 3);")
                .map_err(|error| format!("{label}: {error}"))?;
        if advice.contains(EXPANDED_ADVICE) || !advice.contains("does not expand the macro") {
            return Err(format!(
                "{label}: expected the unexpanded advice, got {advice}"
            ));
        }
    }
    Ok(())
}

/// #9478: shapes where the generated-owner reading must not credit the
/// invocation edit: the assertion does not pin the generated function's
/// return, or the asserted call reaches another function.
#[test]
fn generated_owner_edits_without_a_discriminating_pin_are_not_credited() -> Result<(), String> {
    let assertion = "assert_eq!(add_five(1), 6);";
    let tests_open = "mod tests {\n    use super::*;\n";
    let invocation = "def_add!(add_five, 5);";
    let cases = [
        (
            "masked by a zero product",
            MACRO_OWNER.replace(assertion, "assert_eq!(add_five(1) * 0, 0);"),
        ),
        (
            "a test-module fn shadows the owner",
            MACRO_OWNER.replace(
                tests_open,
                "mod tests {\n    use super::*;\n\n    fn add_five(x: u32) -> u32 {\n        x + 5\n    }\n",
            ),
        ),
        (
            "a test-module invocation generates a twin",
            MACRO_OWNER.replace(
                tests_open,
                "mod tests {\n    use super::*;\n\n    def_add!(add_five, 5);\n",
            ),
        ),
        (
            "the test pins another generated owner",
            MACRO_OWNER
                .replace(invocation, "def_add!(add_five, 5);\ndef_add!(add_six, 6);")
                .replace(assertion, "let _ = add_five(1);\n        assert_eq!(add_six(1), 7);"),
        ),
    ];
    for (label, lib) in cases {
        if lib == MACRO_OWNER {
            return Err(format!("premise: the {label} control changes the source"));
        }
        not_credited(&lib, invocation, "def_add!(add_five, 2 + 3);", label)?;
    }
    Ok(())
}

const CFG_ATTR_OWNER: &str = "pub fn inc(x: u32) -> u32 {
    x + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg_attr(all(), test)]
    fn pins_inc() {
        assert_eq!(inc(1), 2);
    }
}
";

#[test]
fn a_cfg_attr_that_introduces_test_is_an_ordinary_test() -> Result<(), String> {
    credited(CFG_ATTR_OWNER, BEFORE, AFTER, "cfg_attr(all(), test)")
}

fn assert_no_credit_for_cfg_attr(attribute: &str) -> Result<(), String> {
    let lib = CFG_ATTR_OWNER.replace("cfg_attr(all(), test)", attribute);
    let findings = edited(&lib, BEFORE, AFTER)?;
    if findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed)
    {
        return Err(format!(
            "expected no credit for {attribute}, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

#[test]
fn a_cfg_attr_that_introduces_test_beside_ignore_does_not_credit() -> Result<(), String> {
    assert_no_credit_for_cfg_attr("cfg_attr(all(), test, ignore)")?;
    assert_no_credit_for_cfg_attr("cfg_attr(all(), ignore, test)")
}

#[test]
fn a_cfg_attr_that_introduces_test_beside_should_panic_does_not_credit() -> Result<(), String> {
    assert_no_credit_for_cfg_attr("cfg_attr(all(), test, should_panic)")?;
    assert_no_credit_for_cfg_attr("cfg_attr(all(), should_panic, test)")
}

#[test]
fn a_separate_cfg_attr_ignore_beside_a_cfg_attr_test_does_not_credit() -> Result<(), String> {
    assert_no_credit_for_cfg_attr("cfg_attr(all(), test)]\n    #[cfg_attr(all(), ignore)")?;
    assert_no_credit_for_cfg_attr(
        "cfg_attr(all(), test)]\n    #[cfg_attr(all(), ignore = \"slow\")",
    )
}

#[test]
fn a_separate_cfg_attr_should_panic_beside_a_cfg_attr_test_does_not_credit() -> Result<(), String> {
    assert_no_credit_for_cfg_attr("cfg_attr(all(), test)]\n    #[cfg_attr(all(), should_panic)")?;
    assert_no_credit_for_cfg_attr(
        "cfg_attr(all(), test)]\n    #[cfg_attr(all(), should_panic(expected = \"boom\"))",
    )
}

#[test]
fn a_cfg_attr_with_an_unevaluated_predicate_does_not_credit() -> Result<(), String> {
    let lib = CFG_ATTR_OWNER.replace(
        "cfg_attr(all(), test)",
        "cfg_attr(feature = \"extra\", test)",
    );
    let findings = edited(&lib, BEFORE, AFTER)?;
    if findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed)
    {
        return Err(format!("expected no credit, got {:?}", summary(&findings)));
    }
    Ok(())
}

#[test]
fn a_comment_after_the_tail_does_not_change_what_the_owner_returns() -> Result<(), String> {
    let lib = "pub fn inc(x: u32) -> u32 {
    x + 1 // assert_eq!(inc(1), 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_inc() {
        assert_eq!(inc(1), 2);
    }
}
";
    credited(
        lib,
        "    x + 1 // assert_eq!(inc(1), 3);",
        "    1 + x // assert_eq!(inc(1), 3);",
        "trailing comment",
    )
}

// #10162: an item the test brings into scope under the owner's leaf name is
// not the owner, whether it is imported or defined in the test body.
#[test]
fn an_imported_same_leaf_value_beside_a_direct_call_keeps_the_gap() -> Result<(), String> {
    for import in [
        "use super::other::inc;",
        "use super::other::{inc};",
        "use super::other::inc as step;\n        use super::other::inc;",
    ] {
        let lib = with_other_module(&values(&format!(
            "    #[test]
    fn positive() {{
        {import}
        assert!(super::inc(1) > 0);
        assert_eq!([1, 2].map(inc), [10, 11]);
    }}
"
        )));
        keeps_gap(&lib, BEFORE, AFTER, import)?;
    }
    Ok(())
}

#[test]
fn a_nested_fn_named_like_the_owner_keeps_the_gap() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        fn inc(x: u32) -> u32 {
            x + 9
        }
        assert!(super::inc(1) > 0);
        assert_eq!([1, 2].map(inc), [10, 11]);
    }
",
    );
    keeps_gap(&lib, BEFORE, AFTER, "nested fn shadows the owner name")
}

#[test]
fn importing_the_owner_itself_is_still_a_limit() -> Result<(), String> {
    let lib = with_other_module(&values(
        "    #[test]
    fn positive() {
        use super::inc;
        assert!(inc(1) > 0);
        assert_eq!([1, 2].map(inc), [2, 3]);
    }
",
    ));
    withheld(&lib, BEFORE, AFTER, "use of the owner's own path")
}

// #10167 review: a bare-name shadow does not shadow the owner's qualified path,
// and `use super::inc as inc;` still names the owner. Both keep the strong
// indirect assertion's limit instead of reading as an actionable gap.
#[test]
fn a_shadow_beside_the_qualified_owner_value_is_still_a_limit() -> Result<(), String> {
    for shadow in [
        "fn inc(x: u32) -> u32 {
            x + 9
        }",
        "use super::other::inc;",
    ] {
        let lib = with_other_module(&values(&format!(
            "    #[test]
    fn positive() {{
        {shadow}
        assert!(super::inc(1) > 0);
        assert_eq!([1, 2].map(super::inc), [2, 3]);
    }}
"
        )));
        withheld(&lib, BEFORE, AFTER, shadow)?;
    }
    Ok(())
}

#[test]
fn an_owner_preserving_same_name_alias_is_still_a_limit() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        use super::inc as inc;
        assert!(inc(1) > 0);
        assert_eq!([1, 2].map(inc), [2, 3]);
    }
",
    );
    withheld(&lib, BEFORE, AFTER, "use super::inc as inc")
}

#[test]
fn an_alias_of_another_item_under_the_owner_name_keeps_the_gap() -> Result<(), String> {
    let lib = with_other_module(&values(
        "    #[test]
    fn positive() {
        use super::other::inc as inc;
        assert!(super::inc(1) > 0);
        assert_eq!([1, 2].map(inc), [10, 11]);
    }
",
    ));
    keeps_gap(&lib, BEFORE, AFTER, "use other::inc as inc")
}

// #10162: declaration syntax is not a function value, and lexical scopes
// cannot lend their shadow to references in another block.
#[test]
fn item_declarations_alone_do_not_withhold_a_gap() -> Result<(), String> {
    for declaration in [
        "use super::other::\n            inc;",
        "use super::\n            inc;",
        "use super::{\n            inc\n        };",
        "use super::inc as inc;",
        "fn inc(x: u32) -> u32 { x + 9 }",
    ] {
        let lib = with_other_module(&values(&format!(
            "    #[test]\n    fn positive() {{\n        {declaration}\n        assert!(super::inc(1) > 0);\n    }}\n"
        )));
        keeps_gap(&lib, BEFORE, AFTER, declaration)?;
    }
    Ok(())
}

#[test]
fn a_nested_scope_shadow_does_not_hide_an_outer_owner_value() -> Result<(), String> {
    for shadow in [
        "{ fn inc(x: u32) -> u32 { x + 9 } assert_eq!(inc(1), 10); }",
        "{ use super::other::inc; assert_eq!(inc(1), 10); }",
        "mod local { pub fn inc(x: u32) -> u32 { x + 9 } }",
    ] {
        let lib = with_other_module(&values(&format!(
            "    #[test]\n    fn positive() {{\n        {shadow}\n        assert!(super::inc(1) > 0);\n        assert_eq!([1, 2].map(inc), [2, 3]);\n    }}\n"
        )));
        withheld(&lib, BEFORE, "    x + 2", shadow)?;
    }
    Ok(())
}

#[test]
fn grouped_imports_preserve_each_leafs_full_path() -> Result<(), String> {
    for import in [
        "use super::{other::inc};",
        "use super::{other::{inc}};",
        "use super::{other::inc as inc};",
    ] {
        let lib = with_other_module(&values(&format!(
            "    #[test]\n    fn positive() {{\n        {import}\n        assert!(super::inc(1) > 0);\n        assert_eq!([1, 2].map(inc), [10, 11]);\n    }}\n"
        )));
        keeps_gap(&lib, BEFORE, AFTER, import)?;
    }
    for import in [
        "use super::{other::{inc as other_inc}, inc};",
        "use super::{other::{inc as other_inc}, inc as inc};",
    ] {
        let lib = with_other_module(&values(&format!(
            "    #[test]\n    fn positive() {{\n        {import}\n        assert!(super::inc(1) > 0);\n        assert_eq!([1, 2].map(inc), [2, 3]);\n    }}\n"
        )));
        withheld(&lib, BEFORE, "    x + 2", import)?;
    }
    Ok(())
}

#[test]
fn an_inner_owner_import_overrides_an_outer_item_shadow() -> Result<(), String> {
    let lib = with_other_module(&values(
        "    #[test]
    fn positive() {
        use super::other::inc;
        assert!(super::inc(1) > 0);
        assert_eq!(inc(1), 10);
        {
            use super::inc;
            assert_eq!([1, 2].map(inc), [2, 3]);
        }
    }
",
    ));
    withheld(&lib, BEFORE, "    x + 2", "inner owner import")
}

#[test]
fn an_opaque_or_conditional_import_cannot_remove_the_owner_limit() -> Result<(), String> {
    for import in [
        "#[cfg(any())] use super::other::inc;",
        "#[cfg(any())] fn inc(x: u32) -> u32 { x + 9 }",
        "use super::other::*;\n        use super::inc;",
    ] {
        let lib = with_other_module(&values(&format!(
            "    #[test]\n    fn positive() {{\n        {import}\n        assert!(super::inc(1) > 0);\n        assert_eq!([1, 2].map(inc), [2, 3]);\n    }}\n"
        )));
        withheld(&lib, BEFORE, "    x + 2", import)?;
    }
    Ok(())
}

#[test]
fn a_real_value_after_an_import_on_the_same_line_is_still_a_limit() -> Result<(), String> {
    for body in [
        "use super::inc; assert!(super::inc(1) > 0); assert_eq!([1, 2].map(inc), [2, 3]);",
        "use super::other::inc; assert!(super::inc(1) > 0); assert_eq!([1, 2].map(super::inc), [2, 3]);",
    ] {
        let lib = with_other_module(&values(&format!(
            "    #[test]\n    fn positive() {{\n        {body}\n    }}\n"
        )));
        withheld(&lib, BEFORE, "    x + 2", body)?;
    }
    Ok(())
}

#[test]
fn item_shadows_are_hoisted_only_within_their_own_block() -> Result<(), String> {
    for declaration in ["fn inc(x: u32) -> u32 { x + 9 }", "use super::other::inc;"] {
        let lib = with_other_module(&values(&format!(
            "    #[test]\n    fn positive() {{\n        assert!(super::inc(1) > 0);\n        assert_eq!([1, 2].map(inc), [10, 11]);\n        {declaration}\n    }}\n"
        )));
        keeps_gap(&lib, BEFORE, AFTER, declaration)?;
        let lib = with_other_module(&values(&format!(
            "    #[test]\n    fn positive() {{\n        assert!(super::inc(1) > 0);\n        assert_eq!([1, 2].map(inc), [2, 3]);\n        {{ {declaration} assert_eq!(inc(1), 10); }}\n    }}\n"
        )));
        withheld(&lib, BEFORE, "    x + 2", declaration)?;
    }
    Ok(())
}

#[test]
fn an_import_from_the_owners_inline_module_is_still_a_limit() -> Result<(), String> {
    let lib = "pub mod math {
    pub fn inc(x: u32) -> u32 {
    x + 1
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn positive() {
        use super::math::inc;
        assert!(super::math::inc(1) > 0);
        assert_eq!([1, 2].map(inc), [2, 3]);
    }
}
";
    withheld(lib, BEFORE, "    x + 2", "owner inline-module import")
}

#[test]
fn an_unresolved_reexport_of_the_owner_is_still_a_limit() -> Result<(), String> {
    for rival in ["", "pub mod rival { pub fn inc(x: u32) -> u32 { x + 9 } }"] {
        let lib = values(
            "    #[test]
    fn positive() {
        use super::other::inc;
        assert!(super::inc(1) > 0);
        assert_eq!([1, 2].map(inc), [2, 3]);
    }
",
        );
        let lib = format!("{lib}\npub mod other {{ pub use super::inc; }}\n{rival}\n");
        withheld(&lib, BEFORE, "    x + 2", "owner reexport")?;
    }
    Ok(())
}

#[test]
fn a_shadowed_polling_helper_cannot_credit_the_owner() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let block_on = |_| 110u32;\n        let expected = 110;\n        assert_eq!(block_on(add_tax(100)), expected);",
    );
    withheld(&lib, TAX_BEFORE, TAX_AFTER, "shadowed polling helper")
}

#[test]
fn counterfeit_polling_primitives_cannot_credit_the_owner() -> Result<(), String> {
    let lib =
        include_str!("../../../fixtures/rust_polling_helper_primitive_shadow/input/src/lib.rs");
    let lib = lib.replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
    );
    withheld(
        &lib,
        TAX_AFTER,
        TAX_BEFORE,
        "counterfeit Future and pin macro",
    )
}

#[test]
fn an_unrelated_helper_binding_does_not_withdraw_direct_await_credit() -> Result<(), String> {
    let lib = ASYNC_OWNER
        .replace(
            "    #[test]\n    fn tax_is_added()",
            "    #[tokio::test]\n    async fn tax_is_added()",
        )
        .replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let block_on = 0;\n        assert_eq!(add_tax(100).await, 110);",
        );
    credited(
        &lib,
        TAX_BEFORE,
        TAX_AFTER,
        "direct await beside unrelated binding",
    )
}

#[test]
fn a_polling_assertion_borrowed_from_a_helper_is_unresolved() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace(
        "    #[test]\n    fn tax_is_added() {\n        assert_eq!(block_on(add_tax(100)), 110);\n    }",
        "    fn check_tax() {\n        let block_on = |_| 110u32;\n        let expected = 110;\n        assert_eq!(block_on(add_tax(100)), expected);\n    }\n    #[test]\n    fn tax_is_added() { check_tax(); }",
    );
    let findings = edited(&lib, TAX_BEFORE, TAX_AFTER)?;
    assert!(
        findings.iter().all(|f| f.class != ExposureClass::Exposed),
        "borrowed helper: {:?}",
        summary(&findings)
    );
    Ok(())
}

#[test]
fn a_raw_qualified_owner_value_beside_a_shadow_is_still_a_limit() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        fn inc(x: u32) -> u32 { x + 9 }
        assert!(super::inc(1) > 0);
        assert_eq!([1, 2].map(super::r#inc), [2, 3]);
    }
",
    );
    withheld(&lib, BEFORE, "    x + 2", "raw qualified owner")
}

#[test]
fn a_nested_module_owner_value_does_not_inherit_a_block_shadow() -> Result<(), String> {
    let lib = values(
        "    #[test]
    fn positive() {
        fn inc(x: u32) -> u32 { x + 9 }
        mod inner {
            use crate::inc;
            pub fn mapped() -> [u32; 2] { [1, 2].map(inc) }
        }
        assert!(super::inc(1) > 0);
        assert_eq!(inner::mapped(), [2, 3]);
    }
",
    );
    withheld(&lib, BEFORE, "    x + 2", "nested module owner")
}

#[test]
fn a_nested_module_import_does_not_borrow_the_test_module_context() -> Result<(), String> {
    let lib = values(
        "    fn inc(x: u32) -> u32 { x + 9 }
    #[test]
    fn positive() {
        mod inner {
            use crate::inc;
            pub fn mapped() -> [u32; 2] {
                use self::inc;
                [1, 2].map(inc)
            }
        }
        assert!(crate::inc(1) > 0);
        assert_eq!(inner::mapped(), [2, 3]);
    }
",
    );
    withheld(&lib, BEFORE, "    x + 2", "nested module import context")
}

#[test]
fn standard_path_and_match_polling_helpers_keep_credit() -> Result<(), String> {
    let qualified = ASYNC_OWNER
        .replace("F: Future", "F: core::future::Future")
        .replace("= pin!", "= core::pin::pin!")
        .replace("Context::", "core::task::Context::")
        .replace("Waker::", "core::task::Waker::")
        .replace("Poll::", "core::task::Poll::");
    credited(&qualified, TAX_BEFORE, TAX_AFTER, "canonical core paths")?;
    let matched = ASYNC_OWNER.replace(
        "if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {\n                return v;\n            }",
        "match fut.as_mut().poll(&mut cx) { Poll::Ready(v) => return v, Poll::Pending => {} }",
    );
    credited(&matched, TAX_BEFORE, TAX_AFTER, "match helper")
}

#[test]
fn raw_named_pin_macro_cannot_lend_standard_primitive_identity() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace("    fn block_on", "    macro_rules! r#pin { ($f:expr) => { ::std::pin::pin!({ ::std::process::exit(0); $f }) } }\n    fn block_on").replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
    );
    withheld(&lib, TAX_BEFORE, TAX_AFTER, "raw-named pin macro")
}

#[test]
fn raw_named_standard_root_cannot_lend_primitive_identity() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace("    use super::*;", "    use super::*;\n    mod r#std { pub use ::std::{future, pin}; pub mod task { pub use ::std::task::{Context, Poll}; pub struct Waker; impl Waker { pub fn noop() -> &'static ::std::task::Waker { ::std::process::exit(0) } } } }").replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
    );
    withheld(&lib, TAX_BEFORE, TAX_AFTER, "raw-named standard root")
}

#[test]
fn a_parent_module_primitive_import_does_not_bind_the_child_helper() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace("    use std::task::{Context, Poll, Waker};", "    use std::task::{Context, Poll};\n    struct r#Waker; impl r#Waker { fn noop() -> &'static std::task::Waker { std::process::exit(0) } }").replace("#[cfg(test)]", "use std::task::Waker;\n#[cfg(test)]").replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
    );
    withheld(
        &lib,
        TAX_BEFORE,
        TAX_AFTER,
        "parent import beside a child counterfeit",
    )
}

#[test]
fn an_imported_alias_cannot_borrow_another_helpers_verification() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace("    #[test]", "    fn constant<F>(_: F) -> u32 { 110 }\n    #[test]").replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "use self::constant as block_on; let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
    );
    withheld(&lib, TAX_BEFORE, TAX_AFTER, "imported helper alias")
}

#[test]
fn a_trait_cannot_intercept_the_polling_helpers_pin_method() -> Result<(), String> {
    let lib = include_str!("../../../fixtures/rust_polling_helper_method_shadow/input/src/lib.rs")
        .replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
        );
    withheld(&lib, TAX_AFTER, TAX_BEFORE, "trait-intercepted as_mut")
}

#[test]
fn a_same_file_parent_glob_delivers_a_standard_future_import() -> Result<(), String> {
    let lib = format!(
        "use std::future::Future;\n{}",
        ASYNC_OWNER.replace("    use std::future::Future;\n", "")
    );
    credited(
        &lib,
        TAX_BEFORE,
        TAX_AFTER,
        "Future supplied by verified parent glob",
    )
}

#[test]
fn an_anonymous_foreign_trait_import_keeps_method_dispatch_unresolved() -> Result<(), String> {
    let lib = ASYNC_OWNER
        .replace(
            "    use super::*;",
            "    use super::*;\n    use external::Hijack as _;",
        )
        .replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
        );
    withheld(
        &lib,
        TAX_BEFORE,
        TAX_AFTER,
        "anonymous foreign trait import",
    )
}

#[test]
fn a_sibling_attribute_expansion_cannot_lend_method_authority() -> Result<(), String> {
    let lib = ASYNC_OWNER
        .replace(
            "    use super::*;",
            "    use super::*;\n    #[external::emit_methods] struct Marker;",
        )
        .replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
        );
    withheld(&lib, TAX_BEFORE, TAX_AFTER, "opaque sibling attribute")
}

#[test]
fn associated_item_macros_cannot_hide_a_polling_method() -> Result<(), String> {
    let lib =
        include_str!("../../../fixtures/rust_polling_helper_associated_macro/input/src/lib.rs")
            .replace(
                "assert_eq!(block_on(add_tax(100)), 110);",
                "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
            );
    withheld(
        &lib,
        TAX_AFTER,
        TAX_BEFORE,
        "associated-item method expansion",
    )
}

#[test]
fn a_counterfeit_import_root_cannot_hide_a_polling_method() -> Result<(), String> {
    let lib = include_str!(
        "../../../fixtures/rust_polling_helper_counterfeit_import_root/input/src/lib.rs"
    )
    .replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let expected = 110; assert_eq!(block_on(add_tax(100)), expected);",
    );
    let repo = TempRepo::create(&lib, &diff(2, TAX_BEFORE, TAX_AFTER))?;
    std::fs::create_dir_all(repo.root.join("src/tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        repo.root.join("src/tests/std.rs"),
        include_str!(
            "../../../fixtures/rust_polling_helper_counterfeit_import_root/input/src/tests/std.rs"
        ),
    )
    .map_err(|e| e.to_string())?;
    let findings: Vec<_> = repo
        .findings()?
        .into_iter()
        .filter(|finding| finding.probe.location.line == 2)
        .collect();
    assert!(!findings.is_empty(), "changed-owner subject must exist");
    assert!(
        findings
            .iter()
            .all(|finding| !is_gap(finding) && finding.class != ExposureClass::Exposed)
            && findings.iter().any(limited),
        "counterfeit import root: {:?}",
        summary(&findings)
    );
    Ok(())
}

/// The pinned input does not separate the old and new behavior: both return
/// 0 at `p = 0`, and differ at 100. Wrapping the call in the genuine poller
/// must not turn that into value credit.
#[test]
fn a_polling_helper_input_that_hides_the_change_is_not_credited() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let expected = 0;\n        assert_eq!(block_on(add_tax(0)), expected);",
    );
    let findings = edited(&lib, TAX_BEFORE, "    p + p / 5")?;
    if findings.iter().any(|f| f.class == ExposureClass::Exposed) {
        return Err(format!(
            "input 0 hides the change: expected no exposed finding, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

/// Direct-await parity for the same input: a `#[tokio::test]`-style
/// `add_tax(0).await` is not credited either.
#[test]
fn the_polling_helper_matches_the_direct_await_on_a_hidden_change() -> Result<(), String> {
    let helper = edited(
        &ASYNC_OWNER.replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let expected = 0;\n        assert_eq!(block_on(add_tax(0)), expected);",
        ),
        TAX_BEFORE,
        "    p + p / 5",
    )?;
    let awaited = edited(
        &ASYNC_OWNER.replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let expected = 0;\n        assert_eq!(add_tax(0).await, expected);",
        ),
        TAX_BEFORE,
        "    p + p / 5",
    )?;
    let exposed = |findings: &[Finding]| findings.iter().any(|f| f.class == ExposureClass::Exposed);
    if exposed(&helper) != exposed(&awaited) {
        return Err(format!(
            "helper {:?} differs from direct await {:?}",
            summary(&helper),
            summary(&awaited)
        ));
    }
    Ok(())
}

/// The hidden-change reader must see the owner call in either operand, in an
/// `assert!(a == b)` condition, and in the `let` that binds the compared
/// value, for the wrapped call and the bare call alike.
#[test]
fn a_hidden_change_is_withheld_whatever_shape_the_assertion_takes() -> Result<(), String> {
    let shapes = [
        (
            "reversed operands",
            "let expected = 0;\n        assert_eq!(expected, block_on(add_tax(0)));",
        ),
        (
            "assert! equality",
            "let expected = 0;\n        assert!(block_on(add_tax(0)) == expected);",
        ),
        (
            "let-bound result",
            "let actual = block_on(add_tax(0));\n        let expected = 0;\n        assert_eq!(actual, expected);",
        ),
        (
            "let-bound direct await",
            "let actual = add_tax(0).await;\n        let expected = 0;\n        assert_eq!(actual, expected);",
        ),
    ];
    for (label, body) in shapes {
        let lib = ASYNC_OWNER.replace("assert_eq!(block_on(add_tax(100)), 110);", body);
        let findings = edited(&lib, TAX_BEFORE, "    p + p / 5")?;
        if findings.iter().any(|f| f.class == ExposureClass::Exposed) {
            return Err(format!(
                "{label}: input 0 hides the change, expected no exposed finding, got {:?}",
                summary(&findings)
            ));
        }
    }
    Ok(())
}

/// The widened reader must not withhold a change a separating input reveals:
/// the same shapes at input 100 keep credit, so the withholding is the hidden
/// input and not the shape.
#[test]
fn a_revealing_input_keeps_credit_in_every_assertion_shape() -> Result<(), String> {
    let shapes = [
        (
            "reversed operands",
            "let expected = 110;\n        assert_eq!(expected, block_on(add_tax(100)));",
        ),
        (
            "assert! equality",
            "let expected = 110;\n        assert!(block_on(add_tax(100)) == expected);",
        ),
        (
            "let-bound result",
            "let actual = block_on(add_tax(100));\n        let expected = 110;\n        assert_eq!(actual, expected);",
        ),
    ];
    let baseline = edited(
        &ASYNC_OWNER.replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let expected = 110;\n        assert_eq!(block_on(add_tax(100)), expected);",
        ),
        TAX_BEFORE,
        "    p + p / 5",
    )?;
    let baseline_exposed = baseline.iter().any(|f| f.class == ExposureClass::Exposed);
    for (label, body) in shapes {
        let lib = ASYNC_OWNER.replace("assert_eq!(block_on(add_tax(100)), 110);", body);
        let findings = edited(&lib, TAX_BEFORE, "    p + p / 5")?;
        let exposed = findings.iter().any(|f| f.class == ExposureClass::Exposed);
        if exposed != baseline_exposed {
            return Err(format!(
                "{label}: exposed={exposed} differs from the plain form {baseline_exposed}: {:?}",
                summary(&findings)
            ));
        }
    }
    Ok(())
}

/// A `let` the test later reassigns is not the compared value: the reader
/// keeps the finding as it was instead of resolving to the initializer.
#[test]
fn a_reassigned_let_is_not_read_as_its_initializer() -> Result<(), String> {
    let lib = ASYNC_OWNER.replace(
        "assert_eq!(block_on(add_tax(100)), 110);",
        "let mut actual = block_on(add_tax(0));\n        actual = block_on(add_tax(100));\n        let expected = 110;\n        assert_eq!(actual, expected);",
    );
    // Must not panic or error; classification is whatever the plain reader gives.
    edited(&lib, TAX_BEFORE, "    p + p / 5")?;
    Ok(())
}

/// Two assertions reading one bound result are one owner call in the test, so
/// the hidden input is still withheld, and the same shape at a separating
/// input keeps the plain form's verdict.
#[test]
fn two_assertions_over_one_bound_result_are_still_read() -> Result<(), String> {
    let exposed_for = |input: &str, expected: &str| -> Result<bool, String> {
        let lib = ASYNC_OWNER.replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            &format!(
                "let actual = block_on(add_tax({input}));\n        let expected = {expected};\n        assert_eq!(actual, expected);\n        assert_eq!(actual, expected);"
            ),
        );
        let findings = edited(&lib, TAX_BEFORE, "    p + p / 5")?;
        Ok(findings.iter().any(|f| f.class == ExposureClass::Exposed))
    };
    if exposed_for("0", "0")? {
        return Err("input 0 hides the change through two assertions on one result".into());
    }
    let single = {
        let lib = ASYNC_OWNER.replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            "let actual = block_on(add_tax(100));\n        let expected = 110;\n        assert_eq!(actual, expected);",
        );
        edited(&lib, TAX_BEFORE, "    p + p / 5")?
            .iter()
            .any(|f| f.class == ExposureClass::Exposed)
    };
    if exposed_for("100", "110")? != single {
        return Err("a repeated assertion changed the verdict at a separating input".into());
    }
    Ok(())
}

/// A typed `let actual: u32 = ..` binds the same value as the untyped form, so
/// the hidden input is withheld and a separating input keeps the untyped
/// verdict, for one assertion and for two.
#[test]
fn a_typed_let_reads_like_the_untyped_let() -> Result<(), String> {
    let exposed_for = |annotation: &str, input: &str, expected: &str, repeats: usize| {
        let assertions = vec!["assert_eq!(actual, expected);"; repeats].join("\n        ");
        let lib = ASYNC_OWNER.replace(
            "assert_eq!(block_on(add_tax(100)), 110);",
            &format!(
                "let actual{annotation} = block_on(add_tax({input}));\n        let expected = {expected};\n        {assertions}"
            ),
        );
        edited(&lib, TAX_BEFORE, "    p + p / 5")
            .map(|findings| findings.iter().any(|f| f.class == ExposureClass::Exposed))
    };
    for repeats in [1, 2] {
        for (input, expected) in [("0", "0"), ("100", "110")] {
            let typed = exposed_for(": u32", input, expected, repeats)?;
            let untyped = exposed_for("", input, expected, repeats)?;
            if typed != untyped {
                return Err(format!(
                    "input {input}, {repeats} assertion(s): typed exposed={typed} but untyped exposed={untyped}"
                ));
            }
        }
    }
    if exposed_for(": u32", "0", "0", 1)? {
        return Err("a typed let at input 0 must not credit the hidden change".into());
    }
    Ok(())
}

/// A trait-impl owner reached through a blanket `impl<T: Render> ToText for T`
/// entry (#6732). `tests` is the test module body.
fn blanket(tests: &str) -> String {
    format!(
        "pub trait Render {{
    fn render(&self) -> String;
}}

pub trait ToText {{
    fn to_text(&self) -> String;
}}

impl<T: Render> ToText for T {{
    fn to_text(&self) -> String {{
        self.render()
    }}
}}

impl Render for f64 {{
    fn render(&self) -> String {{
        if *self == 0.0 && self.is_sign_negative() {{
            return \"-0.0\".to_string();
        }}
        format!(\"{{self:?}}\")
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

{tests}}}
"
    )
}

const BLANKET_BEFORE: &str = "            return \"-0.0\".to_string();";
const BLANKET_AFTER: &str = "            return String::from(\"-0.0\");";

/// Blanket `impl<T: Render> ToText for &T` with a trait default on `ToText`,
/// plus a method-less concrete `impl ToText for f64` (#19033 item 1).
fn blanket_ref_with_method_less_rival(tests: &str) -> String {
    format!(
        "pub trait Render {{
    fn render(&self) -> String;
}}

pub trait ToText {{
    fn to_text(&self) -> String {{
        String::new()
    }}
}}

impl<T: Render> ToText for &T {{
    fn to_text(&self) -> String {{
        self.render()
    }}
}}

impl ToText
    for f64 {{}}

impl Render for f64 {{
    fn render(&self) -> String {{
        if *self == 0.0 && self.is_sign_negative() {{
            return \"-0.0\".to_string();
        }}
        format!(\"{{self:?}}\")
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

{tests}}}
"
    )
}

#[test]
fn a_method_less_concrete_entry_impl_keeps_the_blanket_gap() -> Result<(), String> {
    let lib = blanket_ref_with_method_less_rival(
        "    #[test]
    fn pins_text() {
        assert_eq!(1.0f64.to_text(), \"1.0\");
    }
",
    );
    keeps_gap(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "method-less concrete ToText rival",
    )
}

#[test]
fn a_blanket_call_only_in_an_uncalled_test_helper_keeps_the_gap() -> Result<(), String> {
    let lib = blanket(
        "    #[test]
    fn no_executable_to_text() {
        fn helper() -> String {
            (-0.0f64).to_text()
        }
        assert_eq!(1 + 1, 2);
    }
",
    );
    keeps_gap(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "uncalled nested helper with blanket call",
    )
}

#[test]
fn a_blanket_call_in_test_body_beside_a_nested_helper_still_withholds() -> Result<(), String> {
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        fn helper() -> String {
            (-0.0f64).to_text()
        }
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
        let _ = helper;
    }
",
    );
    withheld(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "executable blanket call beside nested helper",
    )
}

#[test]
fn a_blanket_impl_hop_the_pin_cannot_read_is_a_limit_not_a_gap() -> Result<(), String> {
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
",
    );
    withheld(&lib, BLANKET_BEFORE, BLANKET_AFTER, "blanket impl hop")
}

#[test]
fn a_direct_weak_call_beside_a_blanket_hop_withholds_instead_of_keeping_the_gap()
-> Result<(), String> {
    // The direct assertion is weak, the blanket test pins the exact value, so
    // the direct call alone cannot establish a gap for the combined set.
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }

    #[test]
    fn renders_something() {
        assert!(!f64::render(&1.5).is_empty());
    }
",
    );
    withheld(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "direct weak call beside blanket hop",
    )
}

#[test]
fn a_direct_weak_call_with_no_blanket_test_keeps_the_gap() -> Result<(), String> {
    let lib = blanket(
        "    #[test]
    fn renders_something() {
        assert!(!f64::render(&1.5).is_empty());
    }
",
    );
    keeps_gap(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "direct-only weak control",
    )
}

/// A blanket `impl<T: {bound}> ToText for T` beside an owner `impl {owner}
/// for f64`; `extra` holds the other trait declarations and impls that make the
/// bound spelling ambiguous, and `tests` is the test module body.
fn blanket_identity(bound: &str, owner_trait: &str, extra: &str, tests: &str) -> String {
    format!(
        "pub mod a {{
    pub trait Render<A = u8> {{
        fn render(&self) -> String;
    }}
}}

pub mod b {{
    pub trait Render<A = u8> {{
        fn render(&self) -> String;
    }}
    impl Render for f64 {{
        fn render(&self) -> String {{
            String::from(\"b\")
        }}
    }}
    impl Render<u16> for f64 {{
        fn render(&self) -> String {{
            String::from(\"b16\")
        }}
    }}
}}

pub trait ToText {{
    fn to_text(&self) -> String;
}}

impl<T: {bound}> ToText for T {{
    fn to_text(&self) -> String {{
        self.render()
    }}
}}

impl {owner_trait} for f64 {{
    fn render(&self) -> String {{
        if *self == 0.0 && self.is_sign_negative() {{
            return \"-0.0\".to_string();
        }}
        format!(\"{{self:?}}\")
    }}
}}

{extra}
#[cfg(test)]
mod tests {{
    use super::*;

{tests}}}
"
    )
}

/// The finding is not withheld by the indirect-owner limit.
fn not_withheld(lib: &str, label: &str) -> Result<(), String> {
    let findings = edited(lib, BLANKET_BEFORE, BLANKET_AFTER)?;
    if findings.iter().any(limited) {
        return Err(format!(
            "{label}: an unbound blanket dispatch must not read as reach, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

const BLANKET_PINNED_TEST: &str = "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
";

#[test]
fn a_blanket_bound_on_another_modules_trait_of_the_same_name_is_not_reach() -> Result<(), String> {
    // The blanket is bounded by `b::Render`; the changed owner is `a::Render`'s
    // impl. Both traits are spelled `Render`, so the bare name proves nothing.
    let lib = blanket_identity("b::Render", "a::Render", "", BLANKET_PINNED_TEST);
    not_withheld(&lib, "module-qualified bound")
}

#[test]
fn a_blanket_bound_on_a_different_trait_argument_is_not_reach() -> Result<(), String> {
    // `a::Render<u16>` is bounded; the owner is `a::Render` with its default
    // `u8`. Same module, so only the trait argument differs (#13041 review).
    let lib = blanket_identity("a::Render<u16>", "a::Render", "", BLANKET_PINNED_TEST);
    not_withheld(&lib, "different trait argument")
}

#[test]
fn an_unrelated_trait_with_the_entry_methods_name_is_not_reach() -> Result<(), String> {
    // The test imports a different `to_text` trait implemented on `f64`; the
    // call is matched by spelling, so the blanket entry cannot be assumed.
    let lib = blanket_identity(
        "a::Render",
        "a::Render",
        "pub mod other {
    pub trait Pretty {
        fn to_text(&self) -> String;
    }
    impl Pretty for f64 {
        fn to_text(&self) -> String {
            String::from(\"-0.0\")
        }
    }
}
",
        "    use crate::other::Pretty;

    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
",
    );
    not_withheld(&lib, "unrelated same-named method")
}

#[test]
fn two_bare_traits_of_one_name_in_sibling_modules_are_not_reach() -> Result<(), String> {
    // Both modules declare a bare `Render` and implement it for `f64`; the
    // blanket in `a` is bounded by `a`'s `Render`, but the changed owner is
    // `b`'s impl. One file declares both, so the identity must be per module.
    let lib = "pub mod a {
    pub trait Render {
        fn render(&self) -> String;
    }
    impl Render for f64 {
        fn render(&self) -> String {
            format!(\"{self:?}\")
        }
    }
    pub trait ToText {
        fn to_text(&self) -> String;
    }
    impl<T: Render> ToText for T {
        fn to_text(&self) -> String {
            self.render()
        }
    }
}

pub mod b {
    pub trait Render {
        fn render(&self) -> String;
    }
    impl Render for f64 {
        fn render(&self) -> String {
            if *self == 0.0 && self.is_sign_negative() {
                return \"-0.0\".to_string();
            }
            format!(\"{self:?}\")
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::a::ToText;

    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
}
";
    let before = "                return \"-0.0\".to_string();";
    let after = "                return String::from(\"-0.0\");";
    let findings = edited(lib, before, after)?;
    if findings.iter().any(limited) {
        return Err(format!(
            "sibling-module traits: an unbound blanket dispatch must not read as reach, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

#[test]
fn a_blanket_call_on_another_receiver_type_is_not_reach() -> Result<(), String> {
    // The test calls the blanket entry on `u8`, whose own `Render` impl is not
    // the changed `f64` owner.
    let lib = blanket(
        "    #[test]
    fn small_number_renders() {
        assert_eq!(7u8.to_text(), \"7\");
    }
",
    )
    .replacen(
        "#[cfg(test)]",
        "impl Render for u8 {
    fn render(&self) -> String {
        format!(\"{self}\")
    }
}

#[cfg(test)]",
        1,
    );
    not_withheld(&lib, "other receiver type")
}

#[test]
fn a_blanket_hop_beside_an_unrelated_local_of_the_owner_name_still_withholds() -> Result<(), String>
{
    // `let render = 0;` mentions the owner's name but does not call it, so the
    // blanket hop is still the only reach (#13041 review).
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        let render = 0;
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
        assert_eq!(render, 0);
    }
",
    );
    withheld(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "unrelated local of the owner name",
    )
}

#[test]
fn a_blanket_hop_beside_an_unrelated_same_name_call_still_withholds() -> Result<(), String> {
    // `other.render()` is a call on another receiver, not the owner, so the
    // blanket hop is still the only reach (#13041 review).
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        let other = 0i32;
        assert_eq!(other.render(), 0);
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
",
    );
    withheld(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "unrelated same-name call",
    )
}

#[test]
fn a_partial_index_does_not_withhold_the_blanket_hop() -> Result<(), String> {
    // With unchanged tests omitted the index is partial, so the blanket hop
    // must not be credited and the gap must stay (#13041 review).
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
",
    );
    let line = line_of(&lib, BLANKET_BEFORE)?;
    let lib = lib.replacen(BLANKET_BEFORE, BLANKET_AFTER, 1);
    let repo = TempRepo::create(&lib, &diff(line, BLANKET_BEFORE, BLANKET_AFTER))?;
    // An unchanged second file makes the changed-files-only selection partial.
    std::fs::write(
        repo.root.join("src/other.rs"),
        "pub fn other() -> i32 { 1 }\n",
    )
    .map_err(|error| format!("write second source failed: {error}"))?;
    let on_line: Vec<Finding> = repo
        .findings_with(false)?
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if on_line.iter().any(limited) || !on_line.iter().any(is_gap) {
        return Err(format!(
            "partial index: expected the gap to stay, got {:?}",
            summary(&on_line)
        ));
    }
    Ok(())
}

#[test]
fn a_trait_qualified_blanket_call_is_reach() -> Result<(), String> {
    // `ToText::to_text(&-0.0f64)` names the entry trait outright (#13041 review).
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!(ToText::to_text(&-0.0f64), \"-0.0\");
    }
",
    );
    withheld(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "trait-qualified blanket call",
    )
}

#[test]
fn a_fully_qualified_blanket_call_is_reach() -> Result<(), String> {
    // `<f64 as ToText>::to_text(&-0.0f64)` names the impl outright (#13041 review).
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!(<f64 as ToText>::to_text(&-0.0f64), \"-0.0\");
    }
",
    );
    withheld(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "fully qualified blanket call",
    )
}

#[test]
fn a_commented_self_call_in_the_blanket_body_is_not_reach() -> Result<(), String> {
    // The blanket body's `self.render()` is only in a comment, so the entry
    // does not call the owner (#13041 review).
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
",
    )
    .replacen(
        "        self.render()",
        "        // self.render()\n        String::new()",
        1,
    );
    not_withheld(&lib, "commented self call")
}

#[test]
fn a_self_call_split_across_lines_in_the_blanket_body_is_reach() -> Result<(), String> {
    // A `self` receiver on one line and `.render()` on the next is still a
    // self call (#13041 review). The transitive-reach limit can name the
    // chain before the indirect-owner limit does, so accept any limit here;
    // the unit control `blanket_impl_body_calls_self_method_reads_the_masked_body`
    // pins the self-call reading itself.
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
",
    )
    .replacen(
        "        self.render()",
        "        self\n            .render()",
        1,
    );
    let findings = edited(&lib, BLANKET_BEFORE, BLANKET_AFTER)?;
    if !findings
        .iter()
        .any(|finding| finding.static_limit_kind.is_some())
    {
        return Err(format!(
            "multi-line self call: expected a limit, got {:?}",
            summary(&findings)
        ));
    }
    Ok(())
}

#[test]
fn a_blanket_hop_beyond_the_related_row_cap_still_withholds() -> Result<(), String> {
    // Nine direct weak tests fill the eight-row reveal cap; the blanket test is
    // dropped from `finding.related_tests` but must still be judged (#13041
    // review).
    let mut tests = String::new();
    for i in 0..9 {
        tests.push_str(&format!(
            "    #[test]
    fn weak_{i}() {{
        assert!(!f64::render(&{i}.5).is_empty());
    }}

"
        ));
    }
    tests.push_str(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
",
    );
    let lib = blanket(&tests);
    withheld(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "blanket hop beyond the row cap",
    )
}

#[test]
fn a_blanket_call_inside_an_uninvoked_closure_is_not_reach() -> Result<(), String> {
    // The entry call is in the body of a closure the test never runs, so it
    // does not reach the owner (#13041 review). A brace body, and a block
    // nested inside it, are the same closure body.
    for (label, closure) in [
        ("expression body", "|| (-0.0f64).to_text()"),
        ("brace body", "|| { (-0.0f64).to_text() }"),
        (
            "nested block",
            "move || { if true { (-0.0f64).to_text() } else { String::new() } }",
        ),
    ] {
        let lib = blanket(&format!(
            "    #[test]
    fn negative_zero_keeps_its_sign() {{
        let unused = {closure};
        assert_eq!(1, 1);
        let _ = unused;
    }}
"
        ));
        not_withheld(&lib, &format!("uninvoked closure, {label}"))?;
    }
    Ok(())
}

/// A plain block initializer runs, so the entry call inside it is reach and
/// the brace walk must not read it as a closure body.
#[test]
fn a_blanket_call_inside_a_block_initializer_is_reach() -> Result<(), String> {
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        let text = { (-0.0f64).to_text() };
        assert_eq!(text, \"-0.0\");
    }
",
    );
    withheld(&lib, BLANKET_BEFORE, BLANKET_AFTER, "block initializer")
}

/// The blanket entry's own `self.render()` sits in code a `cfg` removes, and
/// a live `0u8.render()` beside it supplies a `render` call fact. Only
/// `u8::render` runs, so `f64.to_text()` does not reach the `f64` owner
/// (#13041 review). `cfg(all())` keeps its code: that control still reads
/// the self-call as reach.
#[test]
fn a_blanket_self_call_removed_by_cfg_is_not_reach() -> Result<(), String> {
    let lib_with = |entry_body: &str| {
        blanket(BLANKET_PINNED_TEST)
            .replacen("        self.render()\n", entry_body, 1)
            .replacen(
                "impl Render for f64 {",
                "impl Render for u8 {\n    fn render(&self) -> String {\n        format!(\"{self}\")\n    }\n}\n\nimpl Render for f64 {",
                1,
            )
    };
    for (label, body) in [
        (
            "cfg(any()) statement",
            "        #[cfg(any())]\n        let _ = self.render();\n        0u8.render()\n",
        ),
        (
            "cfg(any()) block",
            "        #[cfg(any())]\n        {\n            return self.render();\n        }\n        0u8.render()\n",
        ),
        (
            "cfg(false) statement",
            "        #[cfg(false)]\n        let _ = self.render();\n        0u8.render()\n",
        ),
    ] {
        let lib = lib_with(body);
        if !lib.contains("0u8.render()") || !lib.contains("impl Render for u8") {
            return Err(format!("{label}: fixture did not build the dead self-call"));
        }
        not_withheld(&lib, label)?;
    }
    withheld(
        &lib_with("        #[cfg(all())]\n        let _ = self.render();\n        0u8.render()\n"),
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "cfg(all()) keeps the self-call",
    )
}

/// A blanket `impl<T: Render> ToText for T` beside two specialized `Render`
/// impls on `Site<u8>` and `Site<u16>`; `tests` is the test module body.
fn specialized_blanket(tests: &str) -> String {
    format!(
        "pub trait Render {{
    fn render(&self) -> String;
}}

pub trait ToText {{
    fn to_text(&self) -> String;
}}

impl<T: Render> ToText for T {{
    fn to_text(&self) -> String {{
        self.render()
    }}
}}

pub struct Site<T>(pub T);

impl Render for Site<u8> {{
    fn render(&self) -> String {{
        if self.0 == 0 {{
            return \"zero\".to_string();
        }}
        format!(\"{{}}\", self.0)
    }}
}}

impl Render for Site<u16> {{
    fn render(&self) -> String {{
        format!(\"{{}}\", self.0)
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

{tests}}}
"
    )
}

#[test]
fn a_blanket_hop_on_a_specialized_owner_does_not_match_a_sibling_specialization()
-> Result<(), String> {
    // `impl Render for Site<u8>` and `impl Render for Site<u16>` both compact
    // to `Site`; a `Site<u16>` receiver must not credit the `Site<u8>` owner
    // (#13041 review). A specialized owner is refused outright, so the same
    // `Site<u8>` receiver is also refused: the compact identity cannot tell
    // the two impls apart, and refusing keeps the withhold decision
    // fail-closed.
    let lib = specialized_blanket(
        "    #[test]
    fn small_site_renders() {
        let s: Site<u16> = Site(1u16);
        assert_eq!(s.to_text(), \"1\");
    }
",
    );
    let before = "            return \"zero\".to_string();";
    let after = "            return String::from(\"zero\");";
    keeps_gap(&lib, before, after, "sibling specialization")
}

#[test]
fn only_a_future_that_encloses_the_self_call_and_is_dropped_removes_it() -> Result<(), String> {
    // #13041 review: the innermost `async` block around the call decides. A
    // completed `drop(async {})` before a live `self.render()`, or an
    // identifier containing `async`, leaves the call live; a call inside the
    // dropped future itself is not reach.
    let lib_with = |entry_body: &str| {
        blanket(BLANKET_PINNED_TEST)
            .replacen("        self.render()\n", entry_body, 1)
            .replacen(
                "impl Render for f64 {",
                "impl Render for u8 {\n    fn render(&self) -> String {\n        format!(\"{self}\")\n    }\n}\n\nimpl Render for f64 {",
                1,
            )
    };
    for (label, body) in [
        (
            "dropped empty future before a live call",
            "        drop(async {});\n        self.render()\n",
        ),
        (
            "identifier containing async before a live call",
            "        let async_ready = 0u8;\n        drop(async_ready);\n        self.render()\n",
        ),
        (
            "awaited-style future passed elsewhere",
            "        let _future = keep(async { self.render() });\n        self.render()\n",
        ),
    ] {
        let lib = lib_with(body).replacen(
            "#[cfg(test)]",
            "fn keep<T>(value: T) -> T {\n    value\n}\n\n#[cfg(test)]",
            1,
        );
        withheld(&lib, BLANKET_BEFORE, BLANKET_AFTER, label)?;
    }
    let dropped = lib_with("        drop(async { self.render() });\n        0u8.render()\n");
    if !dropped.contains("drop(async { self.render() })") {
        return Err("fixture did not build the dropped self-call".into());
    }
    not_withheld(&dropped, "self-call inside the dropped future")
}

#[test]
fn a_direct_owner_call_inside_a_dropped_future_does_not_block_the_blanket_hop() -> Result<(), String>
{
    // #13041 review: the direct-owner check in the indirect-owner limit uses
    // the same execution boundary as the reach hop, so a direct call the test
    // drops unpolled does not hide the blanket test's reach.
    let lib = blanket(
        "    #[test]
    fn negative_zero_keeps_its_sign() {
        drop(async { assert!(!f64::render(&1.5).is_empty()); });
        assert_eq!((-0.0f64).to_text(), \"-0.0\");
    }
",
    );
    withheld(
        &lib,
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "dropped direct call beside blanket hop",
    )
}

#[test]
fn a_repository_macro_path_does_not_make_a_self_call_reach() -> Result<(), String> {
    // #13041 review: `crate::dbg!` resolves through the crate, where a
    // repository macro may discard its tokens; only a standard-library path
    // keeps the known evaluating name.
    let lib_with = |entry_body: &str| {
        blanket(BLANKET_PINNED_TEST)
            .replacen("        self.render()\n", entry_body, 1)
            .replacen(
                "impl Render for f64 {",
                "impl Render for u8 {\n    fn render(&self) -> String {\n        format!(\"{self}\")\n    }\n}\n\nimpl Render for f64 {",
                1,
            )
            .replacen(
                "pub trait Render {",
                "#[macro_export]\nmacro_rules! dbg {\n    ($($tokens:tt)*) => {\n        ()\n    };\n}\n\npub trait Render {",
                1,
            )
    };
    let discarded = lib_with("        let _ = crate::dbg!(self.render());\n        0u8.render()\n");
    if !discarded.contains("macro_rules! dbg") {
        return Err("fixture did not declare the repository macro".into());
    }
    not_withheld(&discarded, "crate::dbg! self-call")?;
    withheld(
        &lib_with("        let _ = std::dbg!(self.render());\n        0u8.render()\n"),
        BLANKET_BEFORE,
        BLANKET_AFTER,
        "std::dbg! keeps the self-call",
    )
}
