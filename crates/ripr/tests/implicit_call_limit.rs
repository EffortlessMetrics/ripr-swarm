//! Public-API controls for trait-impl methods the language calls implicitly
//! (RIPR-SPEC-0240, #9441).
//!
//! A test that reaches an operator impl, a `Drop` impl, an `Iterator` impl or
//! a `dyn Trait` method without spelling the method name reads as
//! `static_unknown` under `rust_implicit_call_unresolved`. Each control below
//! changes one thing about the shape and keeps the gap.

use ripr::domain::{ProbeFamily, RelationReason};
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
            "ripr-implicit-call-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"implicit-call\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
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

const LIMIT: &str = "rust_implicit_call_unresolved";

fn is_gap(finding: &Finding) -> bool {
    matches!(
        finding.class,
        ExposureClass::WeaklyExposed | ExposureClass::ReachableUnrevealed
    )
}

fn limited(finding: &Finding) -> bool {
    finding.static_limit_kind.map(|kind| kind.as_str()) == Some(LIMIT)
}

/// Some finding on the line carries the limit and none is still a gap.
fn withheld(lib: &str, diff: &str, line: usize, label: &str) -> Result<(), String> {
    let findings = findings_on(lib, diff, line)?;
    if findings.iter().any(is_gap) || !findings.iter().any(limited) {
        return Err(format!(
            "{label}: expected the implicit-call limit, got {:?}",
            findings
                .iter()
                .map(|f| (
                    f.probe.family.as_str(),
                    f.class.as_str(),
                    f.static_limit_kind
                ))
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// No finding carries the limit and some finding is still a gap.
fn kept(lib: &str, diff: &str, line: usize, label: &str) -> Result<(), String> {
    let findings = findings_on(lib, diff, line)?;
    if findings.iter().any(limited) || !findings.iter().any(is_gap) {
        return Err(format!(
            "{label}: expected the gap kept, got {:?}",
            findings
                .iter()
                .map(|f| (f.class.as_str(), f.static_limit_kind))
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// A test is related to the owner by a direct call, and no finding carries the
/// limit: the operator was credited to the impl instead of abstained on.
fn credited(lib: &str, diff: &str, line: usize, label: &str) -> Result<(), String> {
    let findings = findings_on(lib, diff, line)?;
    let direct = findings
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .any(|test| test.relation_reason == Some(RelationReason::DirectOwnerCall));
    if findings.iter().any(limited) || !direct {
        return Err(format!(
            "{label}: expected the operator credited to the impl, got {:?}",
            findings
                .iter()
                .map(|f| (f.class.as_str(), f.static_limit_kind, f.related_tests.len()))
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// No finding carries the limit and every finding has no static path: the
/// method belongs to a trait this workspace declares and nothing names it, so
/// nothing reaches it unseen (#9169), which is also not an implicit call.
fn unreached(lib: &str, diff: &str, line: usize, label: &str) -> Result<(), String> {
    let findings = findings_on(lib, diff, line)?;
    if findings.iter().any(limited)
        || findings.is_empty()
        || findings
            .iter()
            .any(|f| f.class != ExposureClass::NoStaticPath)
    {
        return Err(format!(
            "{label}: expected no_static_path without the limit, got {:?}",
            findings
                .iter()
                .map(|f| (f.class.as_str(), f.static_limit_kind))
                .collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// 1-based line of the first line of `lib` containing `needle`.
fn line_of(lib: &str, needle: &str) -> Result<usize, String> {
    lib.lines()
        .position(|line| line.contains(needle))
        .map(|at| at + 1)
        .ok_or_else(|| format!("premise: `{needle}` in the source"))
}

fn add_source(test_body: &str) -> String {
    format!(
        "use std::ops::Add;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money(pub i64);

impl Add for Money {{
    type Output = Money;
    fn add(self, other: Money) -> Money {{
        Money(other.0 + self.0)
    }}
}}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile(pub i64);

impl Add for Tile {{
    type Output = Tile;
    fn add(self, other: Tile) -> Tile {{
        Tile(self.0 + other.0)
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn money_adds_through_the_operator() {{
        {test_body}
    }}
}}
"
    )
}

#[test]
fn an_operator_impl_reached_through_the_operator_is_credited() -> Result<(), String> {
    let lib = add_source("assert_eq!(Money(2) + Money(3), Money(5));");
    let line = line_of(&lib, "Money(other.0 + self.0)")?;
    let edit = diff(
        line,
        "        Money(self.0 + other.0)",
        "        Money(other.0 + self.0)",
    );
    credited(&lib, &edit, line, "Add through +")
}

#[test]
fn an_operator_bound_through_lets_is_credited_when_typed() -> Result<(), String> {
    let edit = |lib: &str| -> Result<(usize, String), String> {
        let line = line_of(lib, "Money(other.0 + self.0)")?;
        let edit = diff(
            line,
            "        Money(self.0 + other.0)",
            "        Money(other.0 + self.0)",
        );
        Ok((line, edit))
    };
    // Operands ripr types are credited to the impl; the one it cannot type (a
    // helper's return value) still abstains.
    for (label, body, typed) in [
        (
            "result bound then asserted",
            "let total = Money(2) + Money(3);\n        assert_eq!(total, Money(5));",
            true,
        ),
        (
            "operand from a helper",
            "fn money(v: i64) -> Money {\n            Money(v)\n        }\n        assert_eq!(money(2) + Money(3), Money(5));",
            false,
        ),
        (
            "associated call returning Money",
            "struct Factory;\n        impl Factory {\n            fn new() -> Money {\n                Money(1)\n            }\n        }\n        let value = Factory::new();\n        assert_eq!(value + Money(1), Money(2));",
            false,
        ),
        (
            "closed block shadowing the operand",
            "let m = Money(1);\n        {\n            let m = Tile(1);\n            let _ = m;\n        }\n        assert_eq!(m + Money(2), Money(3));",
            false,
        ),
        // The operator is typed and runs the impl, but `v` shares no token with
        // the changed expression, so no assertion confirms the credit and the
        // gap stays withheld (#9567) instead of reading `weakly_exposed`.
        (
            "destructured result",
            "let Money(v) = Money(2) + Money(3);\n        assert_eq!(v, 5);",
            false,
        ),
        (
            "reassigned accumulator",
            "let mut acc = Money(0);\n        acc = acc + Money(1);\n        assert_eq!(acc, Money(1));",
            true,
        ),
        (
            "operand rebound by a for loop",
            "let t = Tile(1);\n        let _ = t;\n        for t in [Money(1)] {\n            assert_eq!(t + Money(2), Money(3));\n        }",
            false,
        ),
        (
            "operand rebound by a match arm",
            "let t = Tile(1);\n        let _ = t;\n        match Some(Money(1)) {\n            Some(t) if true => assert_eq!(t + Money(2), Money(3)),\n            _ => {}\n        }",
            false,
        ),
        (
            "operands bound",
            "let a = Money(2);\n        let b = Money(3);\n        assert_eq!(a + b, Money(5));",
            true,
        ),
    ] {
        let lib = add_source(body);
        let (line, patch) = edit(&lib)?;
        if typed {
            credited(&lib, &patch, line, label)?;
        } else {
            withheld(&lib, &patch, line, label)?;
        }
    }
    Ok(())
}

#[test]
fn an_operator_impl_controls_keep_the_gap() -> Result<(), String> {
    let edit = |lib: &str| -> Result<(usize, String), String> {
        let line = line_of(lib, "Money(other.0 + self.0)")?;
        let edit = diff(
            line,
            "        Money(self.0 + other.0)",
            "        Money(other.0 + self.0)",
        );
        Ok((line, edit))
    };
    let controls = [
        // No test names `Money`, so nothing suggests the operator runs the impl.
        ("no test names Money", add_source("assert_eq!(1 + 2, 3);")),
        // A smoke test has no exact assertion.
        ("smoke test", add_source("let _ = Money(2) + Money(3);")),
        // The test spells `-`, which is not `Add`'s syntax.
        (
            "wrong operator",
            add_source("assert_eq!(Money(2).0 - Money(3).0, -1);"),
        ),
        // The type is built and a strong assertion exists, but the operator
        // is used on integers, so nothing adds a `Money`.
        (
            "operator on integers beside an unused Money",
            add_source("let _unused = Money(0);\n        assert_eq!(1 + 2, 3);"),
        ),
        // The operands are bindings of another type.
        (
            "operator on a binding of another type",
            add_source(
                "let _unused = Money(0);\n        let other = Tile(1);\n        assert_eq!(other + other, Tile(2));",
            ),
        ),
        // The sum is computed and thrown away; the assertion checks nothing
        // it produced.
        (
            "result discarded",
            add_source("let _ = Money(2) + Money(3);\n        assert_eq!(Money(9).0, 9);"),
        ),
        // An ignored test never runs.
        (
            "ignored test",
            add_source("assert_eq!(Money(2) + Money(3), Money(5));")
                .replace("    #[test]\n", "    #[test]\n    #[ignore]\n"),
        ),
    ];
    let mut failures = Vec::new();
    for (label, lib) in controls {
        let (line, edit) = edit(&lib)?;
        if let Err(message) = kept(&lib, &edit, line, label) {
            failures.push(message);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn a_drop_impl_reached_at_scope_exit_is_withheld() -> Result<(), String> {
    let lib = "use std::cell::Cell;
use std::rc::Rc;

pub struct Guard(pub Rc<Cell<u32>>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 2 - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_the_guard_counts_once() {
        let count = Rc::new(Cell::new(0));
        {
            let _guard = Guard(count.clone());
        }
        assert_eq!(count.get(), 1);
    }
}
";
    let line = line_of(lib, "self.0.set(")?;
    let edit = diff(
        line,
        "        self.0.set(self.0.get() + 1);",
        "        self.0.set(self.0.get() + 2 - 1);",
    );
    withheld(lib, &edit, line, "Drop at scope exit")
}

#[test]
fn an_iterator_impl_reached_through_collect_is_withheld() -> Result<(), String> {
    let lib = "pub struct Countdown(pub u32);

impl Iterator for Countdown {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.0 == 0 {
            return None;
        }
        self.0 -= 1;
        Some(self.0 + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_collects_in_order() {
        assert_eq!(Countdown(3).collect::<Vec<_>>(), vec![3, 2, 1]);
    }
}
";
    let line = line_of(lib, "Some(self.0 + 1)")?;
    let edit = diff(line, "        Some(self.0)", "        Some(self.0 + 1)");
    withheld(lib, &edit, line, "Iterator through collect")
}

fn dispatch_source(test_body: &str) -> String {
    format!(
        "pub trait Shape {{
    fn area(&self) -> u32;
}}

pub struct Square(pub u32);

impl Shape for Square {{
    fn area(&self) -> u32 {{
        self.0 * self.0
    }}
}}

pub struct Tile(pub u32);

impl Shape for Tile {{
    fn area(&self) -> u32 {{
        self.0 * self.0
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn square_area_through_dyn() {{
        {test_body}
    }}
}}
"
    )
}

const DYN_SQUARE: &str = "let shapes: Vec<Box<dyn Shape>> = vec![Box::new(Square(3))];
        assert_eq!(shapes[0].area(), 9);";

#[test]
fn a_dyn_trait_method_called_on_an_untyped_receiver_is_withheld() -> Result<(), String> {
    let lib = dispatch_source(DYN_SQUARE);
    let line = line_of(&lib, "self.0 * self.0")?;
    let edit = diff(line, "        self.0 + self.0", "        self.0 * self.0");
    withheld(&lib, &edit, line, "dyn Shape::area")
}

#[test]
fn a_dispatch_shape_that_differs_keeps_its_class() -> Result<(), String> {
    let edit = |lib: &str| -> Result<(usize, String), String> {
        let line = line_of(lib, "self.0 * self.0")?;
        Ok((
            line,
            diff(line, "        self.0 + self.0", "        self.0 * self.0"),
        ))
    };
    // The test names the type but never calls a method named `area`. `Shape` is
    // declared in this workspace, so nothing reaches `area` unseen (#9169): no
    // static path, and certainly not the implicit-call limit.
    let lib = dispatch_source("let _square = Square(3);\n        assert_eq!(9, 9);");
    let (line, patch) = edit(&lib)?;
    unreached(&lib, &patch, line, "never calls area")?;
    // The test calls `area` but never names `Square`.
    let lib = dispatch_source("let tile = Tile(3);\n        assert_eq!(tile.area(), 9);");
    let (line, patch) = edit(&lib)?;
    kept(&lib, &patch, line, "never names Square")?;
    // The test builds a `Square` but calls `area` on a `Tile`.
    let lib = dispatch_source(
        "let _square = Square(3);\n        let tile = Tile(3);\n        assert_eq!(tile.area(), 9);",
    );
    let (line, patch) = edit(&lib)?;
    kept(&lib, &patch, line, "receiver is a Tile")
}

#[test]
fn a_test_local_shadow_trait_keeps_the_gap() -> Result<(), String> {
    // `Sample.render()` runs the test module's own `Render`, so the changed
    // production method never runs: a real gap, not an implicit call.
    let lib = "pub trait Render {
    fn render(&self) -> String;
}

impl Render for Sample {
    fn render(&self) -> String {
        String::from(\"\")
    }
}

pub struct Sample;

#[cfg(test)]
mod tests {
    use super::Sample;

    trait Render {
        fn render(&self) -> String;
    }

    impl Render for Sample {
        fn render(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn render_is_empty() {
        assert_eq!(Sample.render(), String::from(\"\"));
    }
}
";
    let line = line_of(lib, "String::from(\"\")")?;
    let edit = diff(
        line,
        "        String::from(\"wrong\")",
        "        String::from(\"\")",
    );
    kept(lib, &edit, line, "shadow trait")
}

#[test]
fn a_workspace_trait_named_like_an_operator_trait_is_not_the_operator() -> Result<(), String> {
    // A local `trait Add` is not `std::ops::Add`, so `+` cannot call `sum`.
    let lib = "pub trait Add {
    fn sum(&self) -> i64;
}

pub struct Money(pub i64);

impl Add for Money {
    fn sum(&self) -> i64 {
        self.0 + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_and_arithmetic() {
        let _money = Money(2);
        assert_eq!(1 + 2, 3);
    }
}
";
    let line = line_of(lib, "self.0 + 1")?;
    let edit = diff(line, "        self.0 + 2", "        self.0 + 1");
    unreached(lib, &edit, line, "local trait named Add")
}

#[test]
fn an_affinity_linked_implicit_dispatch_row_is_not_an_inspection_only_pointer() -> Result<(), String>
{
    // #10053: `PartialEq` is owned elsewhere, so the gap is not withheld, and the
    // only related test is linked by name (`eq_...`) yet reaches `eq` through `==`.
    // It must not be told it "does not establish a call to the changed owner".
    let lib = "use std::sync::atomic::{AtomicU32, Ordering};

pub static COMPARISONS: AtomicU32 = AtomicU32::new(0);

pub struct Tag(pub u32);

impl PartialEq for Tag {
    fn eq(&self, other: &Tag) -> bool {
        COMPARISONS.fetch_add(2 - 1, Ordering::SeqCst);
        self.0 == other.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_runs_when_two_tags_are_compared() {
        let same = Tag(7) == Tag(7);
        assert!(same || !same);
    }
}
";
    let line = line_of(lib, "COMPARISONS.fetch_add(")?;
    let edit = diff(
        line,
        "        COMPARISONS.fetch_add(1, Ordering::SeqCst);",
        "        COMPARISONS.fetch_add(2 - 1, Ordering::SeqCst);",
    );
    let findings = findings_on(lib, &edit, line)?;
    let gaps: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.class == ExposureClass::WeaklyExposed)
        .collect();
    if gaps.is_empty() {
        return Err(format!(
            "premise: a weakly_exposed finding, got {findings:?}"
        ));
    }
    for finding in gaps {
        let rows: Vec<_> = finding
            .related_tests
            .iter()
            .map(|test| (test.name.as_str(), test.relation_reason))
            .collect();
        if rows
            != [(
                "eq_runs_when_two_tags_are_compared",
                Some(ripr::domain::RelationReason::OwnerNamedTest),
            )]
        {
            return Err(format!("premise: one owner-named row, got {rows:?}"));
        }
        let step = finding.recommended_next_step.as_deref().unwrap_or_default();
        if step.contains("do not establish a call") {
            return Err(format!(
                "implicit-dispatch row told it never calls the owner: {step}"
            ));
        }
    }
    Ok(())
}

/// #22116: a countdown that `Clock::ticks` returns. The changed line is
/// `NEXT_BACK` in its `DoubleEndedIterator`; no test names `Ticks`.
const RETURNED: &str = "\
pub struct Ticks { from: u32, to: u32 }
impl Iterator for Ticks {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        if self.from >= self.to { return None; }
        self.from += 1;
        Some(self.from)
    }
}
impl DoubleEndedIterator for Ticks {
    fn next_back(&mut self) -> Option<u32> {
        if self.from >= self.to { return None; }
        self.to -= 1;
        Some(self.to + 1)
    }
}
impl ExactSizeIterator for Ticks {
    fn len(&self) -> usize { (self.to - self.from) as usize }
}
pub struct Clock { hours: u32 }
impl Clock {
    pub fn new(hours: u32) -> Self { Clock { hours } }
    pub fn ticks(&self) -> Ticks { Ticks { from: 0, to: self.hours } }
    pub fn try_ticks(&self) -> Result<Ticks, String> { Ok(self.ticks()) }
    pub fn day() -> Ticks { Ticks { from: 0, to: 24 } }
}
pub fn last_item(items: Ticks) -> Option<u32> {
    let all: Vec<u32> = items.collect();
    all.into_iter().rev().next()
}
pub fn from_back(mut items: Ticks) -> Option<u32> { items.next_back() }
pub fn once(to: u32) -> Ticks { Ticks { from: 0, to } }
pub trait Pick: Iterator<Item = u32> + Sized {
    fn upto(self, to: u32) -> Ticks { once(to) }
    fn repeat(self, times: u32) -> Ticks { once(times) }
    fn range(self, bounds: std::ops::RangeFrom<u32>) -> Ticks { once(bounds.start) }
}
impl<I: Iterator<Item = u32>> Pick for I {}
pub fn fixed() -> Vec<u32> { vec![1, 2] }
pub mod short { pub use crate::fixed as noon; }
pub fn noon() -> Ticks { once(12) }
pub struct Shelf<T>(pub T);
impl Shelf<u8> { pub fn items(&self) -> std::ops::Range<u32> { 0..2 } }
impl Shelf<u16> { pub fn items(&self) -> Ticks { once(2) } }
pub fn late<T>(_run: T) {}
pub struct Other;
impl Other {
    pub fn ticks(&self) -> std::ops::Range<u32> { 0..2 }
}
";

fn returned_value_findings(body: &str) -> Result<Vec<Finding>, String> {
    returned_value_findings_under("", body)
}

fn returned_value_findings_under(attribute: &str, body: &str) -> Result<Vec<Finding>, String> {
    let lib = format!(
        "{RETURNED}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    {attribute}\n    #[test]\n    fn uses_it() {{\n        {body}\n    }}\n}}\n"
    );
    findings_on(
        &lib,
        &diff(14, "        Some(self.to)", "        Some(self.to + 1)"),
        14,
    )
}

#[test]
fn a_returned_iterator_used_from_the_back_is_not_a_gap() -> Result<(), String> {
    for body in [
        "assert_eq!(Clock::new(2).ticks().rev().collect::<Vec<_>>(), [2, 1]);",
        "let clock = Clock::new(3);\n        let back: Vec<u32> = clock.ticks().take(2).rev().collect();\n        assert_eq!(back, [2, 1]);",
        "assert_eq!(from_back(once(2)), Some(2));",
        "assert_eq!(Clock::new(2).try_ticks().unwrap().rev().next(), Some(2));",
        "assert_eq!([7_u32].into_iter().upto(2).rev().next(), Some(2));",
        "for to in [1, 2] {\n            assert_eq!(once(to).rev().next(), Some(to));\n        }",
        "assert_eq!(Clock::day().rev().next(), Some(24));",
        "assert_eq!(\n            once(4).take(3).rev().count(),\n            3\n        );",
        "let mut seen = Vec::new();\n        for tick in once(2).rev() {\n            seen.push(tick);\n        }\n        assert_eq!(seen, [2, 1]);",
        "let (odd, even): (Vec<u32>, Vec<u32>) = once(2).rev().partition(|tick| tick % 2 == 1);\n        assert_eq!((odd, even), (vec![1], vec![2]));",
        "let table = [1, 2];\n        let rows = &table;\n        for to in rows.iter() {\n            assert_eq!(once(*to).rev().next(), Some(*to));\n        }",
        "let all: Vec<u32> = [7].into_iter().chain(once(2).rev()).collect();\n        assert_eq!(all, [7, 2, 1]);",
        "fn assert_tick(_name: &str, want: u32, got: Option<u32>) {\n            assert_eq!(got, Some(want));\n        }\n        assert_tick(\"two\", 2, once(2).rev().next());\n        assert_eq!(1 + 1, 2);",
        "let mut seen = vec![0];\n        seen.extend(once(2).rev());\n        assert_eq!(seen, [0, 2, 1]);",
    ] {
        let findings = returned_value_findings(body)?;
        assert!(!findings.is_empty(), "{body}");
        for finding in findings {
            assert_eq!(finding.class, ExposureClass::StaticUnknown, "{body}");
            assert_eq!(
                finding.static_limit_kind.map(|kind| kind.as_str()),
                Some(LIMIT),
                "{body}: {finding:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_returned_iterator_not_used_that_way_stays_a_gap() -> Result<(), String> {
    for body in [
        // Only `next` runs.
        "assert_eq!(Clock::new(2).ticks().collect::<Vec<_>>(), [1, 2]);",
        // The reversed iterator is another one.
        "assert_eq!(Clock::new(2).ticks().count(), 2);\n        assert_eq!((0..2).rev().next(), Some(1));",
        // `rev` is called on a collected item, not on the iterator.
        "let all: Vec<u32> = Clock::new(2).ticks().collect();\n        assert_eq!(all.iter().rev().next(), Some(&2));",
        // Another type's method of the same name.
        "assert_eq!(Other.ticks().rev().next(), Some(1));",
        // No exact assertion follows.
        "assert_eq!(1 + 1, 2);\n        let _ = Clock::new(2).ticks().rev().next();",
        // Reversed twice, and reversed but never drawn.
        "assert_eq!(Clock::new(2).ticks().rev().rev().next(), Some(1));",
        "let _back = Clock::new(2).ticks().rev();\n        assert_eq!(1 + 1, 2);",
        "assert_eq!(Clock::new(2).ticks().take(0_usize).rev().next(), None);",
        // Nothing is taken, or another iterator answers first.
        "assert_eq!(Clock::new(2).ticks().take(0).rev().next(), None);",
        "assert_eq!(Clock::new(2).ticks().chain([9]).rev().next(), Some(9));",
        "assert_eq!([9].into_iter().chain(Clock::new(2).ticks()).next(), Some(9));",
        // The code around the call may keep it from running.
        "if std::env::var(\"SLOW\").is_err() { return; }\n        assert_eq!(once(2).rev().next(), Some(2));",
        "let table: Vec<u32> = Vec::new();\n        for to in table {\n            assert_eq!(once(to).rev().next(), None);\n        }\n        assert_eq!(1 + 1, 2);",
        "let Some(_one) = Some(1) else {\n            assert_eq!(once(2).rev().next(), None);\n            return;\n        };\n        assert_eq!(1 + 1, 2);",
        "macro_rules! skipped { ($($all:tt)*) => {} }\n        skipped!(once(2).rev().next());\n        assert_eq!(1 + 1, 2);",
        "let on = std::env::var(\"SLOW\").is_ok();\n        assert_eq!(on && once(2).rev().count() == 2, false);",
        "let mut table = vec![1];\n        table.clear();\n        for to in table {\n            assert_eq!(once(to).rev().next(), None);\n        }\n        assert_eq!(1 + 1, 2);",
        "if cfg!(windows) { assert_eq!(once(2).rev().next(), Some(2)); }\n        assert_eq!(1 + 1, 2);",
        "assert_eq!(None::<u32>.map(|to| once(to).rev().count()), None);",
        "late(|| once(2).rev().count());\n        assert_eq!(1 + 1, 2);",
        "let _future = async { once(2).rev().next() };\n        assert_eq!(1 + 1, 2);",
        "assert_eq!(vec![1_u32].repeat(2).into_iter().rev().next(), Some(1));",
        // The helper reverses something else.
        "fn unused() {}\n        assert_eq!(last_item(Clock::new(2).ticks()), Some(2));",
        // A macro that only spells its argument, a type of another crate, and a
        // name that holds another value by then.
        "macro_rules! assert_tokens { ($e:expr) => { assert_eq!(stringify!($e).is_empty(), false) } }\n        assert_tokens!(once(2).rev().next());\n        assert_eq!(1 + 1, 2);",
        "assert_eq!(std::clock::Clock::day().rev().next(), Some(24));",
        "assert_eq!(std::clock::Clock::new(2).ticks().rev().next(), Some(2));",
        "let mut iter = once(2).rev().take(2);\n        iter = once(2).rev().take(0);\n        assert_eq!(iter.next(), None);",
        "let mut iter = once(2);\n        iter.from += 2;\n        assert_eq!(iter.rev().next(), None);",
        "use std::clock as other;\n        assert_eq!(other::Clock::day().rev().next(), Some(24));",
        // `once` is the standard one.
        "assert_eq!(std::iter::once(7).rev().next(), Some(7));",
        // A closure nobody calls.
        "assert_eq!(Some(3).unwrap_or_else(|| Clock::new(2).ticks().rev().count()), 3);",
        "fn unused() -> usize { Clock::new(2).ticks().rev().count() }\n        assert_eq!(1 + 1, 2);",
        "#[cfg(any())]\n        let _off = Clock::new(2).ticks().rev().count();\n        assert_eq!(1 + 1, 2);",
        // The standard `range`, a renamed function, and the other `items`.
        "let set = std::collections::BTreeSet::from([1, 2]);\n        assert_eq!(set.range(2..).rev().next(), Some(&2));",
        "use super::short::noon;\n        assert_eq!(noon().into_iter().rev().next(), Some(2));",
        "let shelf = Shelf(1_u8);\n        assert_eq!(shelf.items().rev().next(), Some(1));",
        // An outer `table` that is not a plain `let`: the name finds itself.
        "let (table, _one) = (vec![1, 2], 1);\n        let table = &table;\n        for to in table {\n            assert_eq!(once(*to).rev().next(), Some(*to));\n        }",
        "let (table, _one) = (vec![1, 2], 1);\n        let table = table.iter();\n        for to in table {\n            assert_eq!(once(*to).rev().next(), Some(*to));\n        }",
        // A list emptied through `&mut`, and one that holds only a comment.
        "let table = &mut vec![1];\n        table.clear();\n        for to in table.iter() {\n            assert_eq!(once(*to).rev().next(), None);\n        }\n        assert_eq!(1 + 1, 2);",
        "let table: Vec<u32> = vec![/* none yet */];\n        for to in table {\n            assert_eq!(once(to).rev().next(), None);\n        }\n        assert_eq!(1 + 1, 2);",
        "for to in 0..=-1_i32 {\n            assert_eq!(once(to as u32).rev().next(), None);\n        }\n        assert_eq!(1 + 1, 2);",
        // The draw ends before the far end of the chain.
        "assert_eq!([7, 8].into_iter().chain(once(2).rev()).take(2).collect::<Vec<_>>(), [7, 8]);",
        "assert_eq!([7, 8].into_iter().chain(once(2).rev()).zip([1]).count(), 1);",
        "let mut last = 0;\n        for tick in once(2).chain([7]).rev() {\n            last = tick;\n            break;\n        }\n        assert_eq!(last, 7);",
        "for tick in [9].into_iter().chain(once(2).rev()) {\n            assert_eq!(tick, 9);\n            return;\n        }",
        "'all: for _ in 0..1 {\n            for tick in [9].into_iter().chain(once(2).rev()) {\n                assert_eq!(tick, 9);\n                continue 'all;\n            }\n        }",
        "std::assert_matches!(1 + 1, 2, \"{:?}\", once(2).rev().next());\n        assert_eq!(1 + 1, 2);",
        "for table in [&[1_u32][..], #[cfg(any())] &[2]] {\n            assert_eq!(once(table[0]).rev().next(), Some(1));\n        }",
        // The message of an assertion that holds is never made.
        "std::assert_eq!(1 + 1, 2, \"{:?}\", once(2).rev().next());",
        "assert_eq!(1 + 1, 2, \"{:?}\", once(2).rev().next());",
        "assert_eq!(1 + 1, 2);\n        assert!(true, \"{:?}\", once(2).rev().next());\n        assert_eq!(2 + 2, 4);",
        "assert_eq!(true || once(2).rev().count() == 2, true);",
        "let _late = || Clock::new(2).ticks().rev().next();\n        assert_eq!(1 + 1, 2);",
    ] {
        let findings = returned_value_findings(body)?;
        assert!(findings.iter().any(is_gap), "{body}: {findings:?}");
    }
    Ok(())
}

/// A test that the ordinary run may leave out, or that is meant to panic.
#[test]
fn a_returned_iterator_in_a_test_that_may_not_run_stays_a_gap() -> Result<(), String> {
    let body = "assert_eq!(once(2).rev().next(), Some(2));";
    let withheld = |findings: &[Finding]| {
        findings
            .iter()
            .any(|finding| finding.static_limit_kind.map(|kind| kind.as_str()) == Some(LIMIT))
    };
    for attribute in ["", "#[cfg_attr(miri, ignore)]", "#[cfg(not(miri))]"] {
        let findings = returned_value_findings_under(attribute, body)?;
        assert!(withheld(&findings), "{attribute}: {findings:?}");
    }
    for attribute in [
        "#[cfg(feature = \"slow\")]",
        "#[cfg_attr(not(feature = \"slow\"), ignore)]",
        "#[cfg_attr(windows, ignore = \"slow\")]",
        "#[should_panic]",
    ] {
        let findings = returned_value_findings_under(attribute, body)?;
        assert!(
            !findings.is_empty() && !withheld(&findings),
            "{attribute}: {findings:?}"
        );
    }
    // A module that only some builds have.
    for (gate, inner, expected) in [
        ("#[cfg(all(test, not(miri)))]", "", true),
        ("#[cfg(all(test, feature = \"slow\"))]", "", false),
        // A test of the same name in a module that is left out.
        (
            "#[cfg(all(test, feature = \"slow\"))]\nmod slow {\n    #[test]\n    fn uses_it() { assert_eq!(1 + 1, 2); }\n}\n#[cfg(test)]",
            "",
            true,
        ),
        ("#[cfg(test)]", "#![cfg(feature = \"slow\")]", false),
    ] {
        let lib = format!(
            "{RETURNED}\n{gate}\nmod tests {{\n    {inner}\n    use super::*;\n    #[test]\n    fn uses_it() {{\n        {body}\n    }}\n}}\n"
        );
        let findings = findings_on(
            &lib,
            &diff(14, "        Some(self.to)", "        Some(self.to + 1)"),
            14,
        )?;
        assert_eq!(
            withheld(&findings),
            expected,
            "{gate} {inner}: {findings:?}"
        );
    }
    // The same for the whole file, however the attribute is laid out.
    for (attribute, expected) in [
        ("#![deny(unsafe_code)]", true),
        ("#![cfg(feature = \"slow\")]", false),
        (
            "#![deny(unsafe_code)] #![cfg(\n    feature = \"slow\"\n)] // not cfg(test)",
            false,
        ),
    ] {
        let lib = format!(
            "{attribute} {RETURNED}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn uses_it() {{\n        {body}\n    }}\n}}\n"
        );
        let line = 14 + attribute.matches('\n').count();
        let findings = findings_on(
            &lib,
            &diff(line, "        Some(self.to)", "        Some(self.to + 1)"),
            line,
        )?;
        assert_eq!(withheld(&findings), expected, "{attribute}: {findings:?}");
    }
    Ok(())
}

/// A guard `Pool::lock` returns; the changed line is in its `drop`.
fn guard_findings(body: &str) -> Result<Vec<Finding>, String> {
    let lib = format!(
        "use std::cell::Cell;\npub struct Held<'a> {{ count: &'a Cell<u32> }}\nimpl Drop for Held<'_> {{\n    fn drop(&mut self) {{\n        self.count.set(self.count.get() - 1);\n    }}\n}}\npub fn give_away(held: Held<'_>) {{ std::mem::forget(held) }}\nimpl Held<'_> {{ pub fn defuse(self) {{ std::mem::forget(self) }} pub fn after<F: Fn()>(self, run: F) {{ run(); std::mem::forget(self) }} }}\nimpl From<Held<'_>> for u32 {{ fn from(held: Held<'_>) -> u32 {{ give_away(held); 1 }} }}\npub struct Shelved<'a> {{ held: Held<'a> }}\nimpl Shelved<'_> {{ pub fn keep(self) {{ std::mem::forget(self.held) }} }}\npub struct Pool {{ pub count: Cell<u32> }}\nimpl Pool {{\n    pub fn new() -> Self {{ Pool {{ count: Cell::new(0) }} }}\n    pub fn lock(&self) -> Held<'_> {{ self.count.set(self.count.get() + 1); Held {{ count: &self.count }} }}\n}}\npub fn close(held: Held<'_>) {{ drop(held) }}\npub struct Run;\nimpl Run {{ pub fn go(pool: &Pool) {{ close(pool.lock()) }} }}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn holds() {{\n        let pool = Pool::new();\n        {body}\n    }}\n}}\n"
    );
    findings_on(
        &lib,
        &diff(
            5,
            "        self.count.set(self.count.get());",
            "        self.count.set(self.count.get() - 1);",
        ),
        5,
    )
}

#[test]
fn a_returned_guard_is_dropped_unless_the_test_keeps_it() -> Result<(), String> {
    for body in [
        "{ let _held = pool.lock(); }\n        assert_eq!(pool.count.get(), 0);",
        "let held = pool.lock();\n        drop(held);\n        assert_eq!(pool.count.get(), 0);",
        "let _ = pool.lock();\n        assert_eq!(pool.count.get(), 0);",
        // The field is copied, and the guard ends with the statement.
        "let _count = pool.lock().count;\n        assert_eq!(pool.count.get(), 0);",
        // A second test is seen reaching the prelude's `drop`, not this one.
        "{ let _held = pool.lock(); }\n        assert_eq!(pool.count.get(), 0);\n    }\n    #[test]\n    fn runs() {\n        Run::go(&Pool::new());",
    ] {
        let findings = guard_findings(body)?;
        assert!(!findings.is_empty(), "{body}");
        for finding in findings {
            assert_eq!(
                finding.class,
                ExposureClass::StaticUnknown,
                "{body}: {finding:?}"
            );
        }
    }
    for body in [
        // Nothing is checked after the drop.
        "let _held = pool.lock();\n        assert_eq!(pool.count.get(), 1);",
        "pool.lock().defuse();\n        assert_eq!(pool.count.get(), 1);",
        "pool.lock().after(|| {});\n        assert_eq!(pool.count.get(), 1);",
        "let one: u32 = pool.lock().into();\n        assert_eq!(one, 1);",
        "let held = pool.lock();\n        held.defuse();\n        let held = pool.lock();\n        held.defuse();\n        assert_eq!(pool.count.get(), 2);",
        "Shelved { held: pool.lock() }.keep();\n        assert_eq!(pool.count.get(), 1);",
        "let (held, one) = (pool.lock(), 1);\n        held.defuse();\n        assert_eq!(pool.count.get(), one);",
        "match pool.lock() { held => held.defuse() }\n        assert_eq!(pool.count.get(), 1);",
        "give_away(pool.lock());\n        assert_eq!(pool.count.get(), 1);",
        // A borrowed value lives as long as the name.
        "let _held = &pool.lock();\n        assert_eq!(pool.count.get(), 1);",
        "let _ = &pool.lock();\n        assert_eq!(pool.count.get(), 1);",
        "let _held = (pool.lock());\n        assert_eq!(pool.count.get(), 1);",
        "let _count = &pool.lock().count;\n        assert_eq!(pool.count.get(), 1);",
        "std::mem::forget(Some(pool.lock()));\n        assert_eq!(pool.count.get(), 1);",
    ] {
        let findings = guard_findings(body)?;
        assert!(findings.iter().any(is_gap), "{body}: {findings:?}");
    }
    // `drop` of a reference ends nothing. The word itself keeps `drop` from
    // reading as a gap (#10553), but not because the guard is seen to end.
    let findings = guard_findings(
        "let held = &pool.lock();\n        drop(held);\n        assert_eq!(pool.count.get(), 1);",
    )?;
    assert!(!findings.is_empty());
    for finding in findings {
        assert!(
            !finding
                .recommended_next_step
                .as_deref()
                .unwrap_or_default()
                .contains("gets a value of type"),
            "{finding:?}"
        );
    }
    Ok(())
}

/// #22116: what the impl itself says keeps the gap: a second impl for other
/// type arguments, an own `fold` that runs instead of `next`, a feature that
/// may be off, a type declared twice, and a changed comparison.
#[test]
fn a_returned_iterator_whose_impl_may_not_run_stays_a_gap() -> Result<(), String> {
    const SUM: &str = ".sum::<u32>(), 3";
    const EXTENDS: &str =
        ".map(|left| (left, ())).collect::<std::collections::HashMap<_, _>>().len(), 2";
    const SKIP: &str = ".skip(1).find(|left| *left == 1), Some(1)";
    let source = |attribute: &str, extra: &str, line: &str, uses: &str| {
        format!(
            "pub struct Steps {{ left: u32 }}\n{attribute}\nimpl Iterator for Steps {{\n    type Item = u32;\n    fn next(&mut self) -> Option<u32> {{\n        {line}\n    }}\n{extra}\npub fn steps() -> Steps {{ Steps {{ left: 2 }} }}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn sums() {{ assert_eq!(steps(){uses}); }}\n}}\n"
        )
    };
    let value = "self.left = self.left.checked_sub(1)?; Some(self.left + 1)";
    let old_value = "        self.left = self.left.checked_sub(1)?; Some(self.left)";
    let compared = "if self.left > 0 { self.left -= 1; Some(self.left + 1) } else { None }";
    let old_compared =
        "        if self.left > 1 { self.left -= 1; Some(self.left + 1) } else { None }";
    let withheld = |findings: &[Finding]| {
        findings
            .iter()
            .any(|finding| finding.static_limit_kind.map(|kind| kind.as_str()) == Some(LIMIT))
    };
    let read = |attribute: &str, extra: &str, line: &str, old: &str, uses: &str| {
        findings_on(
            &source(attribute, extra, line, uses),
            &diff(6, old, &format!("        {line}")),
            6,
        )
    };
    for uses in [SUM, SKIP, EXTENDS] {
        let plain = read("", "}", value, old_value, uses)?;
        assert!(withheld(&plain), "premise: {uses} is withheld: {plain:?}");
    }
    for (attribute, extra, uses) in [
        ("#[cfg(feature = \"extra\")]", "}", SUM),
        ("#[cfg(feature = \"test-util\")]", "}", SUM),
        (
            "",
            "    fn fold<B, F: FnMut(B, u32) -> B>(self, init: B, _f: F) -> B { init }\n}",
            SUM,
        ),
        (
            "",
            "    fn nth(&mut self, _n: usize) -> Option<u32> { Some(1) }\n}",
            SKIP,
        ),
        (
            "",
            "    fn fold<B, F: FnMut(B, u32) -> B>(self, init: B, _f: F) -> B { init }\n}",
            EXTENDS,
        ),
        (
            "",
            "    fn take(self, _n: usize) -> std::ops::Range<u32> { 0..3 }\n}",
            ".take(3).sum::<u32>(), 3",
        ),
        ("", "}\nmod other { pub struct Steps; }", SUM),
        (
            "",
            "}\nmod other { impl Iterator for super::Steps { fn next(&mut self) -> Option<u32> { None } } }",
            SUM,
        ),
    ] {
        let findings = read(attribute, extra, value, old_value, uses)?;
        assert!(!withheld(&findings), "{attribute}{extra}: {findings:?}");
    }
    // Part of the method's body is left out of some builds.
    let first = "self.left = self.left.checked_sub(1)?;";
    for (partly, expected) in [("", true), ("#[cfg(windows)]\n        return None;", false)] {
        let body = format!("{first}\n        {partly}\n        Some(self.left + 1)");
        let findings = findings_on(
            &source("", "}", &body, SUM),
            &diff(
                6,
                "        self.left = self.left.checked_sub(2)?;",
                &format!("        {first}"),
            ),
            6,
        )?;
        assert_eq!(withheld(&findings), expected, "{partly}: {findings:?}");
    }
    let findings = read("", "}", compared, old_compared, SUM)?;
    assert!(
        findings
            .iter()
            .any(|finding| finding.probe.family == ProbeFamily::Predicate),
        "{findings:?}"
    );
    assert!(
        findings
            .iter()
            .filter(|finding| finding.probe.family == ProbeFamily::Predicate)
            .all(is_gap),
        "{findings:?}"
    );
    Ok(())
}

/// #22116: an own `rfold` runs instead of `next_back` when a set is built from
/// the back, and an own `len` instead of `size_hint`.
#[test]
fn an_own_method_that_runs_instead_keeps_the_gap() -> Result<(), String> {
    let read = |own: &str, uses: &str| {
        let lib = format!(
            "pub struct Steps {{ left: u32 }}\nimpl DoubleEndedIterator for Steps {{\n    fn next_back(&mut self) -> Option<u32> {{\n        self.left = self.left.checked_sub(1)?; Some(self.left + 1)\n    }}\n    {own}\n}}\nimpl Iterator for Steps {{\n    type Item = u32;\n    fn next(&mut self) -> Option<u32> {{ None }}\n}}\npub fn steps() -> Steps {{ Steps {{ left: 2 }} }}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn uses_it() {{\n        {uses}\n    }}\n}}\n"
        );
        findings_on(
            &lib,
            &diff(
                4,
                "        self.left = self.left.checked_sub(1)?; Some(self.left)",
                "        self.left = self.left.checked_sub(1)?; Some(self.left + 1)",
            ),
            4,
        )
    };
    let withheld = |findings: &[Finding]| {
        findings
            .iter()
            .any(|finding| finding.static_limit_kind.map(|kind| kind.as_str()) == Some(LIMIT))
    };
    let own = "fn rfold<B, F: FnMut(B, u32) -> B>(self, init: B, _f: F) -> B { init }";
    for uses in [
        "let (odd, even): (Vec<u32>, Vec<u32>) = steps().rev().partition(|left| left % 2 == 1);\n        assert_eq!((odd.len(), even.len()), (1, 1));",
        "let seen: std::collections::BTreeSet<u32> = steps().rev().collect();\n        assert_eq!(seen.len(), 2);",
        "let mut seen = std::collections::HashSet::new();\n        seen.extend(steps().rev());\n        assert_eq!(seen.len(), 2);",
    ] {
        let plain = read("", uses)?;
        assert!(withheld(&plain), "premise: {uses}: {plain:?}");
        let findings = read(own, uses)?;
        assert!(
            !findings.is_empty() && !withheld(&findings),
            "{uses}: {findings:?}"
        );
    }
    // `Take` folds the iterator inside from the back, and a `StepBy` asks
    // for its first item with `nth(0)`. `Map` has no `nth` of its own.
    let folded = "assert_eq!(steps().take(3).rev().count(), 2);";
    let stepped = "assert_eq!(steps().rev().step_by(2).next(), Some(2));";
    let jump = "fn nth_back(&mut self, _n: usize) -> Option<u32> { Some(9) }";
    for (own, uses, expected) in [
        ("", folded, true),
        (own, folded, false),
        ("", stepped, true),
        (jump, stepped, false),
        (
            jump,
            "assert_eq!(steps().map(|left| left).rev().skip(1).next(), Some(1));",
            true,
        ),
        (own, "assert_eq!(steps().skip(1).rev().count(), 1);", true),
        (
            jump,
            "assert_eq!(steps().step_by(2).rev().next(), Some(9));",
            false,
        ),
    ] {
        let findings = read(own, uses)?;
        assert!(!findings.is_empty(), "{own} {uses}");
        assert_eq!(withheld(&findings), expected, "{own} {uses}: {findings:?}");
    }
    let sized = |own: &str| {
        let lib = format!(
            "pub struct Steps {{ left: usize }}\nimpl Iterator for Steps {{\n    type Item = usize;\n    fn next(&mut self) -> Option<usize> {{ None }}\n    fn size_hint(&self) -> (usize, Option<usize>) {{\n        (self.left, Some(self.left))\n    }}\n}}\nimpl ExactSizeIterator for Steps {{ {own} }}\npub fn steps() -> Steps {{ Steps {{ left: 2 }} }}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn uses_it() {{ assert_eq!(steps().len(), 2); }}\n}}\n"
        );
        findings_on(
            &lib,
            &diff(
                6,
                "        (self.left, None)",
                "        (self.left, Some(self.left))",
            ),
            6,
        )
    };
    let plain = sized("")?;
    assert!(withheld(&plain), "premise: len asks size_hint: {plain:?}");
    let findings = sized("fn len(&self) -> usize { self.left }")?;
    assert!(!findings.is_empty() && !withheld(&findings), "{findings:?}");
    Ok(())
}
