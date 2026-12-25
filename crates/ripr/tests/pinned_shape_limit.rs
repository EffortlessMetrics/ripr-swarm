//! Public-API controls for an exact pin on a shape the owner pin does not read
//! (#9440, RIPR-SPEC-0240).
//!
//! A test that calls the owner directly and pins its whole result with an
//! exact `assert_eq!` leaves a gap that reads "no assertion references the
//! change" when the changed code sits in a closure the call runs, a statement
//! acting on the returned value, or the `else` exit of a `let ... else`. The
//! owner pin cannot read those, so the finding reads `static_unknown` with
//! `rust_pinned_shape_unresolved`. Tails whose closure may not run, other
//! exits, pins that are not exact or not isolated, and RIPR-SPEC-0265's
//! slice-parameter adaptor keep their gap. After #16006 item 1, a predicate
//! changed inside a `let`-bound closure the owner never calls no longer credits
//! the constant outer tail (`propagation_unknown`), even when the test pins
//! that constant.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-pinned-shape-limit-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"pinned-shape\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The one finding of `family` on `line` after `old` becomes `new` there.
/// `lib` holds the new text.
fn finding(
    lib: &str,
    line: usize,
    old: &str,
    new: &str,
    family: ProbeFamily,
) -> Result<Finding, String> {
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{old}
+{new}
"
    );
    let repo = TempRepo::create(lib, &diff)?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut on_line = output
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == line && finding.probe.family == family);
    match (on_line.next(), on_line.next()) {
        (Some(finding), None) => Ok(finding.clone()),
        other => Err(format!(
            "premise: exactly one {family:?} finding on line {line}, got {other:?} in {:?}",
            output.findings
        )),
    }
}

fn limit(finding: &Finding) -> Option<&'static str> {
    finding.static_limit_kind.map(|kind| kind.as_str())
}

/// An owner on lines 1-3 and a test with `body`.
fn owner_with_test(owner: &str, test_attrs: &str, body: &str) -> String {
    format!(
        "{owner}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    {test_attrs}
    fn pinned() {{
        {body}
    }}
}}
"
    )
}

const SPAWNED: &str = "pub fn doubled(x: u32) -> u32 {
    std::thread::spawn(move || 2 * x).join().unwrap()
}";

fn spawned(test_attrs: &str, body: &str) -> Result<Finding, String> {
    finding(
        &owner_with_test(SPAWNED, test_attrs, body),
        2,
        "    std::thread::spawn(move || x * 2).join().unwrap()",
        "    std::thread::spawn(move || 2 * x).join().unwrap()",
        ProbeFamily::ReturnValue,
    )
}

#[test]
fn an_exact_pin_through_a_spawned_closure_is_credited() -> Result<(), String> {
    // RIPR-SPEC-0265 rule 4: the spawned closure runs once on every call and
    // the join returns its value, so the pin observes the change.
    for body in [
        "assert_eq!(doubled(5), 10);",
        "assert_eq!(10, doubled(5));",
        "assert_eq!(doubled(5), 10, \"ten\");",
    ] {
        let finding = spawned("", body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}");
        assert_eq!(limit(&finding), None, "{body}");
    }
    Ok(())
}

/// An owner whose tail is `tail`, pinned by `assert_eq!(f(5), 10)`, with the
/// tail's text changed from a transposed form.
fn thread_tail(tail: &str, old: &str) -> Result<Finding, String> {
    let owner = format!("pub fn doubled(x: u32) -> u32 {{\n{tail}\n}}");
    finding(
        &owner_with_test(&owner, "", "assert_eq!(doubled(5), 10);"),
        2,
        old,
        tail,
        ProbeFamily::ReturnValue,
    )
}

#[test]
fn a_spawned_closure_that_may_not_run_its_whole_body_keeps_the_withhold() -> Result<(), String> {
    for (tail, old) in [
        // A branch inside the closure: the pinned input decides which arm runs.
        (
            "    std::thread::spawn(move || if x > 0 { 2 * x } else { 0 }).join().unwrap()",
            "    std::thread::spawn(move || if x > 0 { x * 2 } else { 0 }).join().unwrap()",
        ),
        // A short circuit inside the closure.
        (
            "    std::thread::spawn(move || x > 3 && x < 9).join().unwrap() as u32 * 2",
            "    std::thread::spawn(move || x > 3 && x < 8).join().unwrap() as u32 * 2",
        ),
    ] {
        let finding = thread_tail(tail, old)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{tail}");
    }
    Ok(())
}

#[test]
fn a_thread_path_the_file_could_rebind_is_not_read() -> Result<(), String> {
    let finding = thread_tail(
        "    thread::spawn(move || 2 * x).join().unwrap()",
        "    thread::spawn(move || x * 2).join().unwrap()",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_join_that_does_not_return_the_value_is_not_read() -> Result<(), String> {
    for (tail, old) in [
        (
            "    std::thread::spawn(move || 2 * x).join().unwrap_or(0)",
            "    std::thread::spawn(move || x * 2).join().unwrap_or(0)",
        ),
        (
            "    std::thread::spawn(move || 2 * x).join().unwrap() + 0",
            "    std::thread::spawn(move || x * 2).join().unwrap() + 0",
        ),
    ] {
        let finding = thread_tail(tail, old)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{tail}");
    }
    Ok(())
}

#[test]
fn a_pin_that_is_not_exact_or_not_isolated_keeps_the_gap() -> Result<(), String> {
    for (attrs, body) in [
        // Not an equality pin.
        ("", "assert!(doubled(5) > 0);"),
        // The expected value is computed through the owner.
        ("", "assert_eq!(doubled(5), doubled(5));"),
        // No assertion calls the owner.
        ("", "assert_eq!(2 + 2, 4); doubled(5);"),
        // A test that never runs, or passes when the values differ.
        ("#[ignore]", "assert_eq!(doubled(5), 10);"),
        ("#[should_panic]", "assert_eq!(doubled(5), 10);"),
    ] {
        let finding = spawned(attrs, body)?;
        // A test that never runs leaves no live oracle, so those rows are a
        // different class; the rest are the weak gap this rule must not hide.
        // #14968: the literal-only `assert_eq!(2 + 2, 4)` supplies no oracle,
        // so that row is the unrevealed gap rather than the weak one.
        if attrs.is_empty() {
            assert_eq!(
                finding.class,
                if body.starts_with("assert_eq!(2 + 2, 4);") {
                    ExposureClass::ReachableUnrevealed
                } else {
                    ExposureClass::WeaklyExposed
                },
                "{attrs} {body}"
            );
        } else {
            assert_ne!(
                finding.class,
                ExposureClass::StaticUnknown,
                "{attrs} {body}"
            );
        }
        assert_eq!(limit(&finding), None, "{attrs} {body}");
    }
    Ok(())
}

#[test]
fn an_applied_returned_closure_pin_is_no_longer_withheld() -> Result<(), String> {
    // RIPR-SPEC-0265 rule 5 (#9490): the test applies the returned closure on
    // distinct nonzero literals, so the owner pin reads it and the shape-limit
    // rule must not withhold this shape. The shapes the credit still refuses
    // (zero or repeated inputs, a closure that is never applied) stay
    // controlled by `returned_closure_pin.rs`.
    let lib = owner_with_test(
        "pub fn make_adder(n: i32) -> impl Fn(i32) -> i32 {
    move |x| n + x
}",
        "",
        "assert_eq!(make_adder(2)(3), 5);",
    );
    let finding = finding(
        &lib,
        2,
        "    move |x| x + n",
        "    move |x| n + x",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(limit(&finding), None);
    Ok(())
}

#[test]
fn a_collected_iterator_chain_reads_as_a_shape_limit() -> Result<(), String> {
    // `Result` collection: RIPR-SPEC-0265 reads this adaptor tail (#9490), so
    // the exact pin of a non-empty literal input credits it instead of
    // reaching this rule.
    let results = owner_with_test(
        "pub fn parse_all(xs: &[&str]) -> Result<Vec<u32>, std::num::ParseIntError> {
    xs.iter().map(|s| s.parse::<u32>()).collect::<Result<Vec<_>, _>>()
}",
        "",
        "assert_eq!(parse_all(&[\"1\", \"2\"]), Ok(vec![1, 2]));",
    );
    let finding_a = finding(
        &results,
        2,
        "    xs.iter().map(|s| s.parse::<u32>()).collect()",
        "    xs.iter().map(|s| s.parse::<u32>()).collect::<Result<Vec<_>, _>>()",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(finding_a.class, ExposureClass::Exposed);
    assert_eq!(limit(&finding_a), None);
    // An opaque iterator return the test collects.
    let opaque = owner_with_test(
        "pub fn evens(limit: u32) -> impl Iterator<Item = u32> {
    (0..limit).filter(|n| n & 1 == 0)
}",
        "",
        "assert_eq!(evens(7).collect::<Vec<_>>(), vec![0, 2, 4, 6]);",
    );
    let finding_b = finding(
        &opaque,
        2,
        "    (0..limit).filter(|n| n % 2 == 0)",
        "    (0..limit).filter(|n| n & 1 == 0)",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(finding_b.class, ExposureClass::StaticUnknown);
    assert_eq!(limit(&finding_b), Some("rust_pinned_shape_unresolved"));
    Ok(())
}

#[test]
fn a_closure_that_may_not_run_keeps_the_gap() -> Result<(), String> {
    // `Option::map` applies its closure only to `Some`; the pinned `None`
    // never runs the changed closure, so the gap is real.
    let lib = owner_with_test(
        "pub fn bump(v: Option<u32>) -> Option<u32> {
    v.map(|x| 1 + x)
}",
        "",
        "assert_eq!(bump(None), None);",
    );
    let finding = finding(
        &lib,
        2,
        "    v.map(|x| x + 1)",
        "    v.map(|x| 1 + x)",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(limit(&finding), None);
    Ok(())
}

#[test]
fn another_exit_before_the_closure_tail_keeps_the_gap() -> Result<(), String> {
    let lib = owner_with_test(
        "pub fn doubled(x: u32) -> u32 {
    if x == 0 { return 0; }
    std::thread::spawn(move || 2 * x).join().unwrap()
}",
        "",
        "assert_eq!(doubled(0), 0);",
    );
    let finding = finding(
        &lib,
        3,
        "    std::thread::spawn(move || x * 2).join().unwrap()",
        "    std::thread::spawn(move || 2 * x).join().unwrap()",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(limit(&finding), None);
    Ok(())
}

#[test]
fn a_slice_adaptor_stays_with_the_closure_adaptor_rule() -> Result<(), String> {
    // RIPR-SPEC-0265 example 5: the pin refuses an empty slice, so the gap is
    // kept rather than withheld.
    let lib = owner_with_test(
        "pub fn count_large(xs: &[u32]) -> usize {
    xs.iter().filter(|&&x| x > 100).count()
}",
        "",
        "assert_eq!(count_large(&[]), 0);",
    );
    let finding = finding(
        &lib,
        2,
        "    xs.iter().filter(|x| **x > 100).count()",
        "    xs.iter().filter(|&&x| x > 100).count()",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(limit(&finding), None);
    Ok(())
}

#[test]
fn a_statement_acting_on_the_returned_value_reads_as_a_shape_limit() -> Result<(), String> {
    let lib = owner_with_test(
        "pub fn top_two(mut v: Vec<u32>) -> Vec<u32> {
    v.sort_by_key(|x| std::cmp::Reverse(*x));
    v.truncate(2);
    v
}",
        "",
        "assert_eq!(top_two(vec![3, 9, 5]), vec![9, 5]);",
    );
    let finding = finding(
        &lib,
        2,
        "    v.sort_by(|a, b| b.cmp(a));",
        "    v.sort_by_key(|x| std::cmp::Reverse(*x));",
        ProbeFamily::CallDeletion,
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(limit(&finding), Some("rust_pinned_shape_unresolved"));
    Ok(())
}

#[test]
fn an_effect_on_a_value_the_owner_does_not_return_keeps_the_gap() -> Result<(), String> {
    let lib = owner_with_test(
        "pub fn tidy(mut v: Vec<u32>) -> usize {
    v.sort_by_key(|x| std::cmp::Reverse(*x));
    v.len()
}",
        "",
        "assert_eq!(tidy(vec![3, 9, 5]), 3);",
    );
    let finding = finding(
        &lib,
        2,
        "    v.sort_by(|a, b| b.cmp(a));",
        "    v.sort_by_key(|x| std::cmp::Reverse(*x));",
        ProbeFamily::CallDeletion,
    )?;
    assert_eq!(limit(&finding), None);
    Ok(())
}

#[test]
fn a_let_else_exit_reads_as_a_shape_limit() -> Result<(), String> {
    let lib = owner_with_test(
        "pub fn word_len(s: &str) -> usize {
    let Some(w) = s.split_whitespace().next() else {
        return 0usize;
    };
    w.len()
}",
        "",
        "assert_eq!(word_len(\"   \"), 0);",
    );
    let finding = finding(
        &lib,
        3,
        "        return 0;",
        "        return 0usize;",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(limit(&finding), Some("rust_pinned_shape_unresolved"));
    Ok(())
}

#[test]
fn a_plain_branch_exit_keeps_the_gap() -> Result<(), String> {
    // An `if` guard's exit is not a `let ... else`.
    let lib = owner_with_test(
        "pub fn word_len(s: &str) -> usize {
    if s.is_empty() {
        return 0usize;
    }
    s.len()
}",
        "",
        "assert_eq!(word_len(\"\"), 0);",
    );
    let finding = finding(
        &lib,
        3,
        "        return 0;",
        "        return 0usize;",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(limit(&finding), None);
    Ok(())
}

/// A gap the rule must leave alone: `lib` with the change on `line`.
fn keeps_gap(
    lib: &str,
    line: usize,
    old: &str,
    new: &str,
    family: ProbeFamily,
) -> Result<(), String> {
    let finding = finding(lib, line, old, new, family)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{lib}");
    assert_eq!(limit(&finding), None, "{lib}");
    Ok(())
}

#[test]
fn a_pin_of_less_than_the_whole_result_keeps_the_gap() -> Result<(), String> {
    for body in [
        "assert_eq!(doubled(5).wrapping_add(0), 10);",
        "assert_eq!(f(doubled(5)), 10);",
        "assert_eq!(doubled(5) + 1, 11);",
    ] {
        let lib = format!(
            "fn f(x: u32) -> u32 {{ x }}\n\n{}",
            owner_with_test(SPAWNED, "", body)
        );
        keeps_gap(
            &lib,
            4,
            "    std::thread::spawn(move || x * 2).join().unwrap()",
            "    std::thread::spawn(move || 2 * x).join().unwrap()",
            ProbeFamily::ReturnValue,
        )?;
    }
    Ok(())
}

#[test]
fn an_empty_or_zero_input_keeps_the_gap() -> Result<(), String> {
    // The closure never runs for an empty collection, and a zero argument
    // makes an arithmetic edit invisible.
    let lib = owner_with_test(
        "pub fn bump_all(v: Vec<u32>) -> Vec<u32> {
    v.into_iter().map(|x| 1 + x).collect()
}",
        "",
        "assert_eq!(bump_all(vec![]), vec![]);",
    );
    keeps_gap(
        &lib,
        2,
        "    v.into_iter().map(|x| x + 1).collect()",
        "    v.into_iter().map(|x| 1 + x).collect()",
        ProbeFamily::ReturnValue,
    )?;
    let lib = owner_with_test(
        "pub fn make_offset(n: i32) -> impl Fn(i32) -> i32 {
    move |x| n + x
}",
        "",
        "assert_eq!(make_offset(0)(7), 7);",
    );
    keeps_gap(
        &lib,
        2,
        "    move |x| x + n",
        "    move |x| n + x",
        ProbeFamily::ReturnValue,
    )
}

#[test]
fn an_option_combinator_after_an_iterator_keeps_the_gap() -> Result<(), String> {
    let lib = owner_with_test(
        "pub fn first_doubled(v: Vec<u32>) -> Option<u32> {
    v.iter().next().map(|x| 2 * x)
}",
        "",
        "assert_eq!(first_doubled(vec![]), None);",
    );
    keeps_gap(
        &lib,
        2,
        "    v.iter().next().map(|x| x * 2)",
        "    v.iter().next().map(|x| 2 * x)",
        ProbeFamily::ReturnValue,
    )
}

#[test]
fn a_let_else_initializer_or_a_second_exit_keeps_the_gap() -> Result<(), String> {
    // The change is in the initializer, which runs on every input.
    let lib = owner_with_test(
        "pub fn first_len(s: &str) -> usize {
    let Some(w) = s.split_whitespace().nth(0 + 0) else {
        return 0;
    };
    w.len()
}",
        "",
        "assert_eq!(first_len(\"ab cd\"), 2);",
    );
    let initializer = finding(
        &lib,
        2,
        "    let Some(w) = s.split_whitespace().nth(0) else {",
        "    let Some(w) = s.split_whitespace().nth(0 + 0) else {",
        ProbeFamily::ReturnValue,
    )?;
    // Not this rule's: the initializer runs on every input.
    assert_eq!(limit(&initializer), None);
    // Another early exit beside the let-else.
    let lib = owner_with_test(
        "pub fn first_len(s: &str, strict: bool) -> usize {
    if strict { return 7; }
    let Some(w) = s.split_whitespace().next() else {
        return 0usize;
    };
    w.len()
}",
        "",
        "assert_eq!(first_len(\"   \", false), 0);",
    );
    keeps_gap(
        &lib,
        4,
        "        return 0;",
        "        return 0usize;",
        ProbeFamily::ReturnValue,
    )
}

#[test]
fn a_shadowed_or_reassigned_receiver_keeps_the_gap() -> Result<(), String> {
    for rebind in ["let v = Vec::new();", "v = Vec::new();"] {
        let lib = owner_with_test(
            &format!(
                "pub fn top(mut v: Vec<u32>) -> Vec<u32> {{
    v.sort_by_key(|x| std::cmp::Reverse(*x));
    {rebind}
    v
}}"
            ),
            "",
            "assert_eq!(top(vec![3, 9, 5]), vec![]);",
        );
        keeps_gap(
            &lib,
            2,
            "    v.sort_by(|a, b| b.cmp(a));",
            "    v.sort_by_key(|x| std::cmp::Reverse(*x));",
            ProbeFamily::CallDeletion,
        )?;
    }
    Ok(())
}

/// #20889: ripr does not follow a `write!` into the returned local, so it
/// neither credits the exact assertion nor reports a gap; a write that may not
/// run, or whose local is replaced, keeps the gap.
#[test]
fn a_write_into_the_returned_local_is_not_a_gap() -> Result<(), String> {
    let render = |write: &str| {
        owner_with_test(
            &format!(
                "use std::fmt::Write;
pub fn render(line: &str) -> String {{
    let mut out = String::new();
    {write}
    out
}}"
            ),
            "",
            "assert_eq!(render(\"b \"), \"b\");",
        )
    };
    let before = "    write!(out, \"{}\", line.trim()).unwrap();";
    let written = finding(
        &render("write!(out, \"{}\", line).unwrap();"),
        4,
        before,
        "    write!(out, \"{}\", line).unwrap();",
        ProbeFamily::CallDeletion,
    )?;
    assert_eq!(written.class, ExposureClass::StaticUnknown);
    assert_eq!(limit(&written), Some("rust_pinned_shape_unresolved"));
    keeps_gap(
        &render("if line.len() > 9 {\n    write!(out, \"{}\", line).unwrap();\n    }"),
        5,
        before,
        "    write!(out, \"{}\", line).unwrap();",
        ProbeFamily::CallDeletion,
    )?;
    keeps_gap(
        &render("write!(out, \"{}\", line).unwrap();\n    out = String::new();"),
        4,
        before,
        "    write!(out, \"{}\", line).unwrap();",
        ProbeFamily::CallDeletion,
    )
}

/// The finding for `2 * i` becoming `i` as the index `val` puts in its error.
fn passed_index(owner_guard: &str, second: &str, body: &str) -> Result<Finding, String> {
    let line = "    let byte = val(d[2 * i], i)?;";
    let lib = owner_with_test(
        &format!(
            "#[derive(Debug, PartialEq)]
pub enum E {{ Bad {{ c: char, index: usize }}, Odd }}
fn val(c: u8, index: usize) -> Result<u8, E> {{
    if c.is_ascii_digit() {{ Ok(c - b'0') }} else {{ Err(E::Bad {{ c: c as char, index }}) }}
}}
fn odd(d: &[u8]) -> Result<u8, E> {{
    if d.len() % 2 == 0 {{ Ok(0) }} else {{ Err(E::Bad {{ c: '#', index: 9 }}) }}
}}
pub fn dec(d: &[u8], i: usize) -> Result<u8, E> {{
    {owner_guard}
{line}
    {second}
    Ok(byte)
}}"
        ),
        "",
        body,
    );
    finding(
        &lib,
        11,
        "    let byte = val(d[2 * i], 2 * i)?;",
        line,
        ProbeFamily::ErrorPath,
    )
}

/// #20932: the test already pins the exact error the changed `val(..)?` call
/// builds, so the gap and its advice are withheld; no form gains credit.
#[test]
fn a_pinned_error_from_the_changed_call_is_not_a_gap() -> Result<(), String> {
    let pin = "assert_eq!(dec(b\"12zz\", 1), Err(E::Bad { c: 'z', index: 2 }));";
    let withheld = passed_index("", "", pin)?;
    assert_eq!(withheld.class, ExposureClass::StaticUnknown);
    assert_eq!(limit(&withheld), Some("rust_pinned_shape_unresolved"));
    // The same call inside the tail.
    let tail = owner_with_test(
        "#[derive(Debug, PartialEq)]
pub enum E { Bad(usize) }
fn val(c: u8, index: usize) -> Result<u8, E> {
    if c == b'z' { Err(E::Bad(index)) } else { Ok(c) }
}
pub fn dec(d: &[u8], i: usize) -> Result<u8, E> {
    Ok(val(d[2 * i], i)?)
}",
        "",
        "assert_eq!(dec(b\"12zz\", 1), Err(E::Bad(2)));",
    );
    let tail = finding(
        &tail,
        7,
        "    Ok(val(d[2 * i], 2 * i)?)",
        "    Ok(val(d[2 * i], i)?)",
        ProbeFamily::ReturnValue,
    )?;
    assert_eq!(tail.class, ExposureClass::StaticUnknown);
    for (guard, second, body) in [
        // The changed call succeeds under this pin.
        ("", "", "assert_eq!(dec(b\"1234\", 1), Ok(3));"),
        // The owner builds the pinned error itself, before the changed call.
        (
            "if d.len() % 2 == 1 { return Err(E::Odd); }",
            "",
            "assert_eq!(dec(b\"123\", 1), Err(E::Odd));",
        ),
        // Another function's `?` can return the pinned error.
        ("odd(d)?;", "", pin),
        // So can an earlier or a later call of the same function.
        ("val(d[0], 2)?;", "", pin),
        ("", "val(d[2 * i + 1], 2 * i + 1)?;", pin),
        // And an earlier call that returns its error without `?`.
        (
            "if let Err(error) = val(d[0], 2) { return Err(error); }",
            "",
            pin,
        ),
        ("if let Err(error) = odd(d) { return Err(error); }", "", pin),
        // Index 0 is the same before and after the change.
        (
            "",
            "",
            "assert_eq!(dec(b\"zz\", 0), Err(E::Bad { c: 'z', index: 0 }));",
        ),
    ] {
        let kept = passed_index(guard, second, body)?;
        assert_eq!(kept.class, ExposureClass::WeaklyExposed, "{guard} {body}");
        assert_eq!(limit(&kept), None, "{guard} {body}");
    }
    Ok(())
}

/// #20971 review: the first, unchanged `parse(a)?` returns the pinned error, so
/// the changed second call never runs and the test passes on both versions.
#[test]
fn a_pinned_error_the_first_of_two_calls_returns_keeps_the_gap() -> Result<(), String> {
    let lib = owner_with_test(
        "#[derive(Debug, PartialEq)]
pub enum E { Bad }
fn parse(s: &str) -> Result<i32, E> {
    s.parse().map_err(|_| E::Bad)
}
pub fn sum(a: &str, b: &str) -> Result<i32, E> {
    let x = parse(a)?;
    let y = parse(b)?;
    Ok(x + y)
}",
        "",
        "assert_eq!(sum(\"bad\", \"1\"), Err(E::Bad));",
    );
    keeps_gap(
        &lib,
        8,
        "    let y = parse(b.trim())?;",
        "    let y = parse(b)?;",
        ProbeFamily::ErrorPath,
    )
}

/// The edit is beside the `?` call, not in it: the pinned error leaves before
/// the changed operator runs, so the test passes on both versions.
#[test]
fn a_pinned_error_beside_a_change_after_the_call_keeps_the_gap() -> Result<(), String> {
    let lib = owner_with_test(
        "#[derive(Debug, PartialEq)]
pub enum E { Negative }
fn check(x: i32) -> Result<i32, E> {
    if x < 0 { Err(E::Negative) } else { Ok(x) }
}
pub fn half(x: i32) -> Result<i32, E> {
    Ok(check(x)? >> 1)
}",
        "",
        "assert_eq!(half(-4), Err(E::Negative));",
    );
    keeps_gap(
        &lib,
        7,
        "    Ok(check(x)? / 2)",
        "    Ok(check(x)? >> 1)",
        ProbeFamily::ReturnValue,
    )
}

#[test]
fn a_closure_the_tail_never_calls_keeps_the_gap() -> Result<(), String> {
    let lib = owner_with_test(
        "pub fn seven(x: u32) -> u32 {
    let _unused = || x > 1;
    7
}",
        "",
        "assert_eq!(seven(5), 7);",
    );
    let finding = finding(
        &lib,
        2,
        "    let _unused = || x > 2;",
        "    let _unused = || x > 1;",
        ProbeFamily::Predicate,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::PropagationUnknown,
        "nested uncalled-closure predicates must not credit the constant tail"
    );
    assert_eq!(limit(&finding), None, "{lib}");
    Ok(())
}

#[test]
fn a_single_line_let_else_initializer_keeps_the_gap() -> Result<(), String> {
    let lib = owner_with_test(
        "pub fn first(xs: &[u32]) -> u32 {
    let Some(w) = xs.get(1) else { return 0; };
    *w
}",
        "",
        "assert_eq!(first(&[4, 4]), 4);",
    );
    keeps_gap(
        &lib,
        2,
        "    let Some(w) = xs.get(0) else { return 0; };",
        "    let Some(w) = xs.get(1) else { return 0; };",
        ProbeFamily::ReturnValue,
    )
}

#[test]
fn an_equality_that_may_not_run_does_not_withhold() -> Result<(), String> {
    let finding = spawned(
        "",
        "doubled(5);
        if false {
            assert_eq!(doubled(5), 10);
        }
        assert_eq!(1, 1);",
    )?;
    assert_eq!(limit(&finding), None);
    Ok(())
}

/// A set whose `nth` binds the result of a call that takes a closure, and a
/// test with `body` on `[5, 1, 4, 2, 3]`.
fn nth_of_a_set(body: &str) -> String {
    format!(
        "pub struct Set(pub Vec<i32>);
impl Set {{
    pub fn nth(&mut self, index: usize) -> (Vec<i32>, i32) {{
        let (before, at) = self
            .split(index, |a, b| a.cmp(b));
        (before, at)
    }}
    pub fn of(items: Vec<i32>) -> Self {{
        Self(items)
    }}
    pub fn other(items: Vec<i32>) -> Other {{
        Other(items)
    }}
    pub fn smallest(&mut self) -> i32 {{
        self.lead(|a, b| a.cmp(b))
    }}
    fn lead(&mut self, order: impl FnMut(&i32, &i32) -> std::cmp::Ordering) -> i32 {{
        self.0.sort_by(order);
        self.0[0]
    }}
    fn split(
        &mut self,
        index: usize,
        order: impl FnMut(&i32, &i32) -> std::cmp::Ordering,
    ) -> (Vec<i32>, i32) {{
        self.0.sort_by(order);
        (self.0[..index].to_vec(), self.0[index])
    }}
}}
pub struct Other(pub Vec<i32>);
impl Other {{
    pub fn nth(&mut self, index: usize) -> (Vec<i32>, i32) {{
        (vec![1], self.0[index])
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn pinned() {{
        {body}
    }}
}}
"
    )
}

fn nth(body: &str) -> Result<Finding, String> {
    finding(
        &nth_of_a_set(body),
        5,
        "            .split(index, |a, b| b.cmp(a));",
        "            .split(index, |a, b| a.cmp(b));",
        ProbeFamily::CallDeletion,
    )
}

fn smallest(body: &str) -> Result<Finding, String> {
    finding(
        &nth_of_a_set(body),
        15,
        "        self.lead(|a, b| b.cmp(a))",
        "        self.lead(|a, b| a.cmp(b))",
        ProbeFamily::ReturnValue,
    )
}

const SET: &str = "let mut set = Set(vec![5, 1, 4, 2, 3]);";

#[test]
fn a_result_taken_apart_with_let_and_checked_part_by_part_is_not_a_gap() -> Result<(), String> {
    for checks in [
        "let (before, at) = set.nth(1); assert_eq!(at, 2); assert_eq!(before, [1]);",
        "let (before, at) = set.nth(1); assert_eq!(2, at); assert_eq!(before.iter().copied().collect::<Vec<_>>(), [1]);",
        "let (before, at) = Set::nth(&mut set, 1); assert_eq!(at, 2); assert_eq!(before, [1]);",
        "let found = set.nth(1); assert_eq!(found, (vec![1], 2));",
        "assert_eq!(set.nth(1), (vec![1], 2));",
    ] {
        let finding = nth(&format!("{SET} {checks}"))?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{checks}");
        assert_eq!(
            limit(&finding),
            Some("rust_pinned_shape_unresolved"),
            "{checks}"
        );
    }
    Ok(())
}

#[test]
fn a_receiver_that_spells_the_owner_type_is_read() -> Result<(), String> {
    let checks = "let (before, at) = set.nth(1); assert_eq!(at, 2); assert_eq!(before, [1]);";
    for (receiver, read) in [
        ("let mut set: Set = Set(vec![5, 1, 4, 2, 3]);", true),
        ("let mut set = Set::of(vec![5, 1, 4, 2, 3]);", true),
        // The function's own name does not say what it returns.
        ("let mut set = Set::other(vec![5, 1, 2]);", false),
        ("let mut set: Other = Other(vec![5, 2]);", false),
    ] {
        let finding = nth(&format!("{receiver} {checks}"))?;
        assert_eq!(
            limit(&finding) == Some("rust_pinned_shape_unresolved"),
            read,
            "{receiver}"
        );
    }
    Ok(())
}

#[test]
fn a_method_call_pin_through_a_closure_argument_is_not_a_gap() -> Result<(), String> {
    for check in [
        "assert_eq!(set.smallest(), 1);",
        "let least = set.smallest(); assert_eq!(least, 1);",
    ] {
        let finding = smallest(&format!("{SET} {check}"))?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{check}");
        assert_eq!(
            limit(&finding),
            Some("rust_pinned_shape_unresolved"),
            "{check}"
        );
    }
    Ok(())
}

#[test]
fn a_result_taken_apart_and_checked_in_part_keeps_the_gap() -> Result<(), String> {
    for body in [
        // One part is dropped, or bound and never checked: the change may show
        // only there.
        "let (_, at) = set.nth(1); assert_eq!(at, 2);",
        "let (before, at) = set.nth(1); assert_eq!(at, 2); drop(before);",
        // No part is checked whole.
        "let (before, at) = set.nth(1); assert_eq!(before.len(), 1); assert_eq!(at.signum(), 1);",
        // One part is checked only through a projection.
        "let (before, at) = set.nth(2); assert_eq!(at, 3); assert_eq!(before.len(), 2);",
        "let (before, at) = set.nth(2); assert_eq!(at, 3); assert_eq!(before.iter().copied().collect::<std::collections::HashSet<_>>().len(), 2);",
        // A part is changed before its check, or compared with itself.
        "let (before, mut at) = set.nth(1); at = 2; assert_eq!(at, 2); assert_eq!(before, [1]);",
        "let (mut before, at) = set.nth(1); before.clear(); assert_eq!(at, 2); assert_eq!(before, []);",
        "let (before, at) = set.nth(1); assert_eq!(at, 2); assert_eq!(before, before);",
        // The pinned call is another type's method of the same name.
        "let _ = set.nth(1); let mut o = Other(vec![5, 2]); let (before, at) = o.nth(1); assert_eq!(at, 2); assert_eq!(before, [1]);",
        "let _ = set.nth(1); let mut o = Other(vec![5, 2]); assert_eq!(o.nth(1), (vec![1], 2));",
        "let _ = set.nth(1); let mut o = Other(vec![5, 2]); assert_eq!(Other::nth(&mut o, 1), (vec![1], 2));",
        // The checked name is no longer the call's result.
        "let (before, at) = set.nth(1); let at = at - at + 2; assert_eq!(at, 2); assert_eq!(before, [1]);",
        // The check may not run.
        "let (before, at) = set.nth(1); if at > 9 { assert_eq!(at, 2); } assert_eq!(before.len(), 1);",
    ] {
        let finding = nth(&format!("{SET} {body}"))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{body}");
        assert_eq!(limit(&finding), None, "{body}");
    }
    // Sorting an empty set never runs the closure.
    let finding = nth("let mut set = Set(vec![]); assert_eq!(set.nth(1), (vec![], 0));")?;
    assert_ne!(limit(&finding), Some("rust_pinned_shape_unresolved"));
    Ok(())
}

#[test]
fn a_returned_tuple_checked_part_by_part_is_not_a_gap() -> Result<(), String> {
    let pair = |checks: &str| {
        finding(
            &owner_with_test(
                "pub fn pair(v: &[i32], n: usize) -> (i32, i32) {\n    (v[0] + 1, v[n])\n}",
                "",
                checks,
            ),
            2,
            "    (v[0] + 1, v[0])",
            "    (v[0] + 1, v[n])",
            ProbeFamily::ReturnValue,
        )
    };
    let split = pair("let (a, b) = pair(&[3, 5], 1); assert_eq!(a, 4); assert_eq!(b, 5);")?;
    assert_eq!(split.class, ExposureClass::StaticUnknown);
    assert_eq!(limit(&split), Some("rust_pinned_shape_unresolved"));
    // Only the unchanged part is checked.
    for checks in [
        "let (a, _) = pair(&[3, 5], 1); assert_eq!(a, 4);",
        "let (a, b) = pair(&[3, 5], 1); assert_eq!(a, 4); drop(b);",
        "let (a, b) = pair(&[3, 5], 1); assert_eq!(a, 4); assert_eq!(b.signum(), 1);",
    ] {
        let partial = pair(checks)?;
        assert_eq!(partial.class, ExposureClass::WeaklyExposed, "{checks}");
        assert_eq!(limit(&partial), None, "{checks}");
    }
    Ok(())
}

#[test]
fn every_probe_of_a_pinned_closure_line_reads_alike() -> Result<(), String> {
    let lib = |body: &str| {
        format!(
            "{}\n\npub fn by(x: u32, f: impl Fn(u32) -> u32) -> u32 {{\n    f(x)\n}}\n",
            owner_with_test(
                "pub fn next(x: u32) -> u32 {\n    by(x, |a| a + 1)\n}",
                "",
                body
            )
        )
    };
    for family in [ProbeFamily::ReturnValue, ProbeFamily::CallDeletion] {
        let read = |body: &str| {
            finding(
                &lib(body),
                2,
                "    by(x, |a| a + 2)",
                "    by(x, |a| a + 1)",
                family.clone(),
            )
        };
        assert_eq!(
            limit(&read("assert_eq!(next(4), 5);")?),
            Some("rust_pinned_shape_unresolved"),
            "{family:?}"
        );
        assert_eq!(limit(&read("assert!(next(4) > 0);")?), None, "{family:?}");
    }
    Ok(())
}
