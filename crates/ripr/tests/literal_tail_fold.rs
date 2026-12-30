//! Public-API controls for an owner that returns a struct or array literal
//! (#20262).
//!
//! `Row { total: a + b }` against `Row { total: a - b }` holds one value at
//! `f(11, 0)`, and `[Row { total: 0 }, Row { total: a + b }]` holds one
//! element 0 at every input. A test that reads only such a part passes on
//! both versions and must not read `exposed`; a test that reads a part which
//! does differ keeps `exposed`. The pass or fail of each test on the two
//! versions was checked with `cargo test`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-literal-tail-fold-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"literal_tail_fold\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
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

const ROW: &str = "#[derive(Debug, PartialEq)]\npub struct Row { pub total: i32, pub id: i32 }\n\
#[derive(Debug, PartialEq)]\npub enum E { Debit { total: i32 }, Credit { total: i32 } }\n\
#[derive(Debug, PartialEq)]\npub struct W { pub e: E }\n\
pub fn rev(t: [Row; 2]) -> [Row; 2] { let [x, y] = t; [y, x] }\n\
pub struct Guarded { pub total: i32, pub id: i32 }\n\
impl Drop for Guarded { fn drop(&mut self) { if self.total < 0 { std::process::abort(); } } }\n\
pub struct \u{c4}rger { pub total: i32, pub id: i32 }\n\
impl Drop for \u{c4}rger { fn drop(&mut self) { if self.total < 0 { std::process::abort(); } } }\n\
pub struct Narrow { pub t: u8, pub id: i32 }\n";

#[derive(Clone, Copy)]
struct Owner<'a> {
    returns: &'a str,
    /// The tail literal, holding `a + b` once; the baseline spells `a - b`.
    tail: &'a str,
}

const STRUCT: Owner<'static> = Owner {
    returns: "Row",
    tail: "Row { total: a + b, id: 7 }",
};
const ARRAY: Owner<'static> = Owner {
    returns: "[Row; 2]",
    tail: "[Row { total: 0, id: 1 }, Row { total: a + b, id: 2 }]",
};
const OPTION: Owner<'static> = Owner {
    returns: "Option<Row>",
    tail: "Some(Row { total: a + b, id: 7 })",
};

/// The class of every `return_value` and `field_construction` finding on the
/// edited line.
fn classes(owner: Owner, test: &str) -> Result<Vec<(String, ExposureClass)>, String> {
    let baseline = owner.tail.replace("a + b", "a - b");
    classes_against(owner, &baseline, test)
}

/// [`classes`] against a baseline tail that may differ in more than the
/// operator.
fn classes_against(
    owner: Owner,
    baseline: &str,
    test: &str,
) -> Result<Vec<(String, ExposureClass)>, String> {
    let lib = format!(
        "{ROW}pub fn f(a: i32, b: i32) -> {} {{
    {}
}}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn t() {{
        {test}
    }}
}}
",
        owner.returns, owner.tail
    );
    let line = lib
        .lines()
        .position(|text| text.contains("a + b"))
        .map(|at| at + 1)
        .ok_or("premise: the edited line exists")?;
    let current = format!("    {}", owner.tail);
    let baseline = format!("    {baseline}");
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{baseline}
+{current}
"
    );
    let repo = TempRepo::create(&lib, &diff)?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let found: Vec<(String, ExposureClass)> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .map(|finding| (finding.probe.family.as_str().to_string(), finding.class))
        .filter(|(family, _)| family == "return_value" || family == "field_construction")
        .collect();
    // Both families must be present, so a class check never passes on none.
    if ["return_value", "field_construction"]
        .iter()
        .all(|wanted| found.iter().any(|(family, _)| family == wanted))
    {
        Ok(found)
    } else {
        Err(format!(
            "premise: a return_value and a field_construction finding: {found:?}"
        ))
    }
}

#[test]
fn a_test_that_tells_the_returned_literals_apart_stays_exposed() -> Result<(), String> {
    for (owner, test) in [
        (STRUCT, "let v = f(11, 22); assert_eq!(v.total, 33);"),
        (STRUCT, "assert_eq!(f(11, 22).total, 33);"),
        (STRUCT, "assert_eq!(f(11, 22), Row { total: 33, id: 7 });"),
        (
            STRUCT,
            "assert_eq!(f(11, 0).total, 11); assert_eq!(f(11, 22).total, 33);",
        ),
        (ARRAY, "let v = f(11, 22); assert_eq!(v[1].total, 33);"),
        (ARRAY, "assert_eq!(f(11, 22)[1].total, 33);"),
        (
            OPTION,
            "assert_eq!(f(11, 22), Some(Row { total: 33, id: 7 }));",
        ),
        // A wrapper may move the parts, so a part read off its value is not
        // that part of the owner's literal.
        (ARRAY, "assert_eq!(rev(f(11, 22))[0].total, 33);"),
        (ARRAY, "let v = rev(f(11, 22)); assert_eq!(v[0].total, 33);"),
        // An inline format capture reads the whole binding.
        (
            ARRAY,
            "let v = f(11, 22); assert_eq!(v[0].total, 0); if format!(\"{v:?}\").contains(\"-11\") { panic!(); }",
        ),
        // The asserted element is unchanged, but the binding is read again.
        (
            ARRAY,
            "let v = f(11, 22); assert_eq!(v[0].total, 0); if v[1].total != 33 { panic!(); }",
        ),
        (
            ARRAY,
            "let v = f(11, 22); assert_eq!(v[0].total, 0); let t = v[1].total; assert_eq!(t, 33);",
        ),
    ] {
        let found = classes(owner, test)?;
        // `field_construction` already reads weakly when an assertion reads
        // another element, so the array rows are pinned on the returned value.
        if found.iter().any(|(family, class)| {
            (owner.returns != ARRAY.returns || family == "return_value")
                && *class != ExposureClass::Exposed
        }) {
            return Err(format!("{test}: expected exposed, found {found:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_test_that_reads_only_parts_equal_on_both_versions_is_not_exposed() -> Result<(), String> {
    for (owner, test) in [
        (STRUCT, "let v = f(11, 0); assert_eq!(v.total, 11);"),
        (STRUCT, "assert_eq!(f(11, 0).total, 11);"),
        (STRUCT, "assert_eq!(f(11, 0), Row { total: 11, id: 7 });"),
        (STRUCT, "let t = f(11, 0).total; assert_eq!(t, 11);"),
        (ARRAY, "let v = f(11, 0); assert_eq!(v[1].total, 11);"),
        (ARRAY, "let v = f(11, 22); assert_eq!(v[0].total, 0);"),
        (ARRAY, "assert_eq!(f(11, 22)[0].total, 0);"),
        (
            OPTION,
            "assert_eq!(f(11, 0), Some(Row { total: 11, id: 7 }));",
        ),
    ] {
        let found = classes(owner, test)?;
        if found
            .iter()
            .any(|(_, class)| *class == ExposureClass::Exposed)
        {
            return Err(format!("{test}: expected no exposed, found {found:?}"));
        }
    }
    Ok(())
}

/// Readings the leaf fold cannot stand behind keep the earlier class. Each
/// test fails on the baseline owner and passes on the changed one.
#[test]
fn a_leaf_reading_the_fold_cannot_stand_behind_stays_exposed() -> Result<(), String> {
    for (returns, tail, baseline, test, family) in [
        // A wrapper in the owner's own tail may move the parts.
        (
            "[Row; 2]",
            "rev([Row { total: 0, id: 1 }, Row { total: a + b, id: 2 }])",
            "rev([Row { total: 0, id: 1 }, Row { total: a - b, id: 2 }])",
            "assert_eq!(f(11, 22)[0].total, 33);",
            "return_value",
        ),
        // The destructor reads the field the first assertion does not: the
        // baseline aborts when the first value is dropped.
        (
            "Guarded",
            "Guarded { total: a + b, id: 7 }",
            "Guarded { total: a - b, id: 7 }",
            "let v = f(11, 22); assert_eq!(v.id, 7); assert_eq!(f(11, 0).total, 11);",
            "field_construction",
        ),
        // The same destructor on a type whose name starts outside ASCII.
        (
            "\u{c4}rger",
            "\u{c4}rger { total: a + b, id: 7 }",
            "\u{c4}rger { total: a - b, id: 7 }",
            "let v = f(11, 22); assert_eq!(v.id, 7); assert_eq!(f(11, 0).total, 11);",
            "field_construction",
        ),
        // The field is a `u8`, so the baseline's `255 + 1` overflows; the
        // parameters' `i32` width says nothing about it.
        (
            "Narrow",
            "Narrow { t: if a + b == 0 { 0 } else { 1 }, id: 7 }",
            "Narrow { t: ((if a + b == 0 { 255 } else { 1 }) + 1) * 0, id: 7 }",
            "assert_eq!(f(0, 0).t, 0);",
            "field_construction",
        ),
    ] {
        let found = classes_against(Owner { returns, tail }, baseline, test)?;
        if !found
            .iter()
            .any(|(name, class)| name == family && *class == ExposureClass::Exposed)
        {
            return Err(format!(
                "{test}: expected an exposed {family}, found {found:?}"
            ));
        }
    }
    Ok(())
}

/// A variant that changed beside the operator makes the values differ at every
/// input, so the leaves agreeing at `f(11, 0)` says nothing.
#[test]
fn a_variant_swap_beside_an_equal_leaf_stays_exposed() -> Result<(), String> {
    for (returns, tail, test) in [
        (
            "E",
            "E::Credit { total: a + b }",
            "assert_eq!(f(11, 0), E::Credit { total: 11 });",
        ),
        (
            "E",
            "E::Credit { total: a + b }",
            "let v = f(11, 0); assert_eq!(v, E::Credit { total: 11 });",
        ),
        (
            "Option<E>",
            "Some(E::Credit { total: a + b })",
            "assert_eq!(f(11, 0), Some(E::Credit { total: 11 }));",
        ),
        (
            "[E; 1]",
            "[E::Credit { total: a + b }]",
            "assert_eq!(f(11, 0), [E::Credit { total: 11 }]);",
        ),
        (
            "W",
            "W { e: E::Credit { total: a + b } }",
            "assert_eq!(f(11, 0), W { e: E::Credit { total: 11 } });",
        ),
    ] {
        let baseline = tail.replace("a + b", "a - b").replace("Credit", "Debit");
        let found = classes_against(Owner { returns, tail }, &baseline, test)?;
        if found.iter().any(|(family, class)| {
            (family == "return_value" || returns == "W") && *class != ExposureClass::Exposed
        }) {
            return Err(format!("{tail}, {test}: expected exposed, found {found:?}"));
        }
    }
    Ok(())
}

/// A tail of up to 32 leaves is read leaf by leaf. A wider one is read by the
/// asserted part alone (#20831), which is 11 on both versions here and 12 and
/// 10 at `f(11, 1)`.
#[test]
fn a_literal_past_the_leaf_cap_is_read_by_its_asserted_part() -> Result<(), String> {
    // Each `Row` holds two leaves.
    for (rows, test, kept) in [
        (16, "let v = f(11, 0); assert_eq!(v[0].total, 11);", false),
        (17, "let v = f(11, 0); assert_eq!(v[0].total, 11);", false),
        (17, "let v = f(11, 1); assert_eq!(v[0].total, 12);", true),
    ] {
        let returns = format!("[Row; {rows}]");
        let tail = format!(
            "[Row {{ total: a + b, id: 0 }}{}]",
            ", Row { total: 0, id: 0 }".repeat(rows - 1)
        );
        let owner = Owner {
            returns: &returns,
            tail: &tail,
        };
        let found = classes(owner, test)?;
        // The field of the wider literal is not read: only the returned value is.
        let exposed = found.iter().any(|(family, class)| {
            (rows == 16 || family == "return_value") && *class == ExposureClass::Exposed
        });
        if exposed != kept {
            return Err(format!("{rows} rows, {test}: found {found:?}"));
        }
    }
    Ok(())
}
