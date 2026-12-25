#![cfg(not(ripr_lib_test_skip = "analysis::classify::element_field_pin"))]
use super::*;
use crate::analysis::facts::FunctionSummary;
use crate::domain::{DeltaKind, ProbeFamily, ProbeId, SourceLocation};
use std::path::PathBuf;

const PROBE: &str = "total: a + b + 0";

/// A file whose owner `rows` returns `array` on line 6 and whose one
/// test runs `test`, under `attrs`.
fn source(array: &str, attrs: &str, test: &str) -> String {
    format!(
        "pub struct Row {{\n    pub total: u32,\n}}\n\n\
             pub fn rows(a: u32, b: u32) -> [Row; 2] {{\n    {array}\n}}\n\n\
             #[cfg(test)]\nmod tests {{\n    use super::*;\n\n    {attrs}\n    fn pins() {{\n{test}\n    }}\n}}\n"
    )
}

fn probe() -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:src/lib.rs:6:rows".to_string()),
        location: SourceLocation::new("src/lib.rs", 6, 24),
        owner: None,
        family: ProbeFamily::FieldConstruction,
        delta: DeltaKind::Value,
        before: Some("total: a + b".to_string()),
        after: Some(PROBE.to_string()),
        expression: PROBE.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

/// Answers the shared-authority questions as configured and records the
/// owner-call prefixes and field it was asked about, so the unit tests
/// read the syntax gates alone.
struct Stub<'a> {
    admits: &'a dyn Fn(usize) -> bool,
    reaches: bool,
    integer: bool,
    redefines: bool,
    drop_plain: bool,
    prefixes: std::cell::RefCell<Vec<Option<String>>>,
    fields: std::cell::RefCell<Vec<(String, String)>>,
}

impl<'a> Stub<'a> {
    fn admitting(admits: &'a dyn Fn(usize) -> bool) -> Self {
        Self {
            admits,
            reaches: true,
            integer: true,
            redefines: false,
            drop_plain: true,
            prefixes: std::cell::RefCell::default(),
            fields: std::cell::RefCell::default(),
        }
    }
}

impl PinAuthority for Stub<'_> {
    fn admits_line(&self, line: usize) -> bool {
        (self.admits)(line)
    }
    fn call_reaches_owner(&self, prefix: Option<&str>, _: Option<&Receiver>) -> bool {
        self.prefixes.borrow_mut().push(prefix.map(str::to_string));
        self.reaches
    }
    fn field_integer(&self, type_name: &str, field: &str) -> Option<&'static str> {
        self.fields
            .borrow_mut()
            .push((type_name.to_string(), field.to_string()));
        self.integer.then_some("i32")
    }
    fn may_redefine_iteration(&self) -> bool {
        self.redefines
    }
    fn drop_is_plain(&self, _: &str) -> bool {
        self.drop_plain
    }
}

const ARRAY: &str = "[Row { total: 0 }, Row { total: a + b + 0 }]";
const ANY: &str =
    "        let rows = rows(30, 3);\n        assert!(rows.iter().any(|r| r.total == 33));";

/// `Ok(None)` when the owner's array cannot be read, else whether the
/// test pins the probed element.
fn pinned(array: &str, attrs: &str, test: &str) -> Result<Option<bool>, String> {
    let facts = crate::analysis::rust_index::summarize_file(
        PathBuf::from("src/lib.rs"),
        source(array, attrs, test),
    );
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "rows")
        .ok_or("owner indexed")?;
    let Some(read) = ReturnedArray::read(&probe(), owner) else {
        return Ok(None);
    };
    if read.field != "total" || read.index != 1 {
        return Err(format!("unexpected read {read:?}"));
    }
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("test indexed")?;
    Ok(Some(observes_with(
        &probe(),
        owner,
        test,
        &Stub::admitting(&|_| true),
    )))
}

#[test]
fn a_test_pinning_the_probed_element_observes_its_field() -> Result<(), String> {
    for test in [
        ANY,
        "        let rows = rows(30, 3);\n        assert!(rows.iter().any(|r| 33 == r.total));",
        "        let rows = rows(30, 3);\n        assert!(rows.into_iter().any(|r| r.total == 33u32));",
        "        let rows = rows(30, 3);\n        assert_eq!(rows[1].total, 33);",
        "        let rows = rows(30, 3);\n        assert_eq!(33, rows[1].total);",
        "        assert_eq!(rows(30, 3)[1].total, 33);",
        "        assert!(super::rows(30, 3).iter().any(|r| r.total == 33));",
        "        let rows = crate::rows(30, 3);\n        assert_eq!(rows[1].total, 33)",
        "        let rows = rows(30, 3);\n        let r = &rows[1];\n        assert_eq!(r.total, 33);",
        "        let rows = rows(30, 3);\n        let r = &rows[1];\n        assert_eq!(33, r.total);",
        "        let r = &rows(30, 3)[1];\n        assert_eq!(r.total, 33);",
    ] {
        if pinned(ARRAY, "#[test]", test)? != Some(true) {
            return Err(format!("expected a pin: {test}"));
        }
    }
    Ok(())
}

#[test]
fn a_membership_another_element_may_satisfy_observes_nothing() -> Result<(), String> {
    for array in [
        "[Row { total: 33 }, Row { total: a + b + 0 }]",
        "[Row { total: a }, Row { total: a + b + 0 }]",
        "[Row { total: 33_u32 }, Row { total: a + b + 0 }]",
    ] {
        if pinned(array, "#[test]", ANY)? != Some(false) {
            return Err(format!("expected no pin: {array}"));
        }
    }
    // A negative sibling literal is compared by value: `-33` equal to
    // the expected `-33` refuses, `-33` beside an expected 33 does not.
    let negative = "[Row { total: -33 }, Row { total: a + b + 0 }]";
    let membership = |literal: &str| {
        format!(
            "        let rows = rows(30, 3);\n        assert!(rows.iter().any(|r| r.total == {literal}));"
        )
    };
    if pinned(negative, "#[test]", &membership("-33"))? != Some(false) {
        return Err("a sibling equal to the negative literal still pins".to_string());
    }
    if pinned(negative, "#[test]", &membership("33"))? != Some(true) {
        return Err("a sibling of the opposite sign refused the pin".to_string());
    }
    Ok(())
}

#[test]
fn returned_array_construction_plain_reads_every_field_initializer() -> Result<(), String> {
    let plain = |array: &str| -> Result<bool, String> {
        let owner = summarize_owner(&format!(
            "pub fn rows(a: u32, b: u32) -> [Row; 2] {{\n    {array}\n}}"
        ))?;
        Ok(returned_array_construction_plain(&owner))
    };
    assert!(plain("[Row { total: 0 }, Row { total: a + b }]")?);
    assert!(!plain(
        "[Row { total: { std::process::exit(0) } }, Row { total: a + b }]"
    )?);
    assert!(!plain("[{ std::process::exit(0) }, Row { total: 0 }]")?);
    assert!(plain(
        "std::process::exit(0);\n    [Row { total: 0 }, Row { total: a + b }]"
    )?);
    Ok(())
}

fn summarize_owner(body: &str) -> Result<FunctionSummary, String> {
    let source = format!("pub struct Row {{ pub total: u32, }}\n\n{body}\n");
    crate::analysis::rust_index::summarize_file(PathBuf::from("src/lib.rs"), source)
        .functions
        .into_iter()
        .find(|function| function.name == "rows")
        .ok_or_else(|| "owner indexed".to_string())
}

#[test]
fn a_sibling_field_that_may_exit_before_the_assertion_observes_nothing() -> Result<(), String> {
    // #8084: constructing an earlier element whose pinned field is a
    // block (or any non-literal, non-path expression) may exit the
    // process before the test reaches its assertion, so an indexed
    // pin of the probed element observes nothing.
    for array in [
        "[Row { total: { std::process::exit(0) } }, Row { total: a + b + 0 }]",
        "[Row { total: compute() }, Row { total: a + b + 0 }]",
        "[Row { total: a * b }, Row { total: a + b + 0 }]",
    ] {
        let indexed = "        let rows = rows(30, 3);\n        assert_eq!(rows[1].total, 33);";
        if pinned(array, "#[test]", indexed)? != Some(false) {
            return Err(format!("expected no pin: {array}"));
        }
    }
    // A sibling built from a plain path or literal cannot leave during
    // construction, so the indexed pin still observes the probed field.
    for array in [
        "[Row { total: a }, Row { total: a + b + 0 }]",
        "[Row { total: 7 }, Row { total: a + b + 0 }]",
        "[Row { total }, Row { total: a + b + 0 }]",
        "[Row { total: (-33) }, Row { total: a + b + 0 }]",
    ] {
        let indexed = "        let rows = rows(30, 3);\n        assert_eq!(rows[1].total, 33);";
        if pinned(array, "#[test]", indexed)? != Some(true) {
            return Err(format!("expected a pin: {array}"));
        }
    }
    Ok(())
}

#[test]
fn a_test_that_does_not_pin_the_element_alone_observes_nothing() -> Result<(), String> {
    let refused = [
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert!(rows.iter().all(|r| r.total == 33));",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert!(rows.iter().any(|r| r.total != 33));",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert!(rows.iter().any(|r| r.total >= 33));",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert!(!rows.iter().any(|r| r.total == 33));",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert!(rows.iter().any(|r| r.total == 33), \"{}\", 1);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert!(rows.iter().any(|r: &Row| r.total == 33));",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert_eq!(rows[0].total, 0);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert_ne!(rows[1].total, 34);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let expected = 33;\n        assert_eq!(rows[1].total, expected);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let rows = [Row { total: 33 }];\n        assert!(rows.iter().any(|r| r.total == 33));",
        ),
        (
            "#[test]",
            "        let mut rows = rows(30, 3);\n        rows[1].total = 33;\n        assert_eq!(rows[1].total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        if rows.len() == 2 { return; }\n        assert_eq!(rows[1].total, 33);",
        ),
        (
            "#[test]",
            "        fn rows(_: u32, _: u32) -> [Row; 2] { [Row { total: 33 }, Row { total: 33 }] }\n        assert_eq!(rows(30, 3)[1].total, 33);",
        ),
        (
            "#[test]",
            "        let other = other(30, 3);\n        assert_eq!(other[1].total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert_eq!(rows[1].total, 33, \"sum\");",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        fake!(rows);\n        assert_eq!(rows[1].total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        std::process::exit(0);\n        assert_eq!(rows[1].total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        assert_eq!(rows[1].total, 33);\n        settle!(return);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        lenient::assert_eq!(rows[1].total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows({ std::process::exit(0) }, 3);\n        assert_eq!(rows[1].total, 33);",
        ),
        (
            "#[test]",
            "        assert_eq!(rows(30, { std::process::exit(0) })[1].total, 33);",
        ),
        // The alias must borrow the probed element, immutably, once.
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &rows[0];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &mut rows[1];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let mut r = &rows[1];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = rows[1];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &rows[1];\n        let r = Row { total: 33 };\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &rows[1];\n        assert_eq!(r.total, 33);\n        let r = 1;",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let rows = &rows[1];\n        assert_eq!(rows.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &rows[1];\n        assert_eq!(q.total, 33);",
        ),
        (
            "#[test]",
            "        let other = [Row { total: 33 }, Row { total: 33 }];\n        let r = &other[1];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &rows[1 + 0];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let got = rows(30, 3);\n        let rows = &got[1];\n        assert_eq!(rows.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r: &Row = &rows[1];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let ref r = &rows[1];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &&rows[1];\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &rows[1];\n        settle!();\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let r = &rows[1];\n        let rows = rows(30, 3);\n        assert_eq!(r.total, 33);",
        ),
        (
            "#[test]",
            "        let rows = rows(30, 3);\n        let r = &rows[1];\n        assert!(r.total == 33);",
        ),
        ("#[test]\n    #[should_panic]", ANY),
        ("#[test]\n    #[ignore]", ANY),
    ];
    for (attrs, test) in refused {
        if pinned(ARRAY, attrs, test)? != Some(false) {
            return Err(format!("expected no pin: {attrs} {test}"));
        }
    }
    Ok(())
}

/// The lexical fallback and harness-registered tests carry no
/// attributes, and the shared validator decides for the assertion line.
#[test]
fn an_unattributed_test_or_a_refused_assertion_context_observes_nothing() -> Result<(), String> {
    let facts = crate::analysis::rust_index::summarize_file(
        PathBuf::from("src/lib.rs"),
        source(ARRAY, "#[test]", ANY),
    );
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "rows")
        .ok_or("owner indexed")?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("test indexed")?;
    let asked = std::cell::Cell::new(None);
    let admitted = |line: usize| {
        asked.set(Some(line));
        true
    };
    if !observes_with(&probe(), owner, test, &Stub::admitting(&admitted)) {
        return Err("premise: the attributed test pins the element".to_string());
    }
    // `assert!` sits on file line 16, after `let rows = rows(30, 3);`.
    if asked.get() != Some(16) {
        return Err(format!(
            "validator asked for {:?}, not line 16",
            asked.get()
        ));
    }
    if observes_with(&probe(), owner, test, &Stub::admitting(&|_| false)) {
        return Err("a refused assertion context still pins".to_string());
    }
    let mut bare = test.clone();
    bare.attrs.clear();
    if observes_with(&probe(), owner, &bare, &Stub::admitting(&|_| true)) {
        return Err("a test without attributes still pins".to_string());
    }
    Ok(())
}

/// A method owner: the test's bare `rows(..)` calls the free function
/// of the same name, which is not the owner (#8059 review).
#[test]
fn a_bare_call_never_reaches_a_method_owner() -> Result<(), String> {
    let source = "pub struct Row {\n    pub total: u32,\n}\npub struct Table;\n\
             impl Table {\n    pub fn rows(a: u32, b: u32) -> [Row; 2] {\n        \
             [Row { total: 0 }, Row { total: a + b + 0 }]\n    }\n}\n\
             pub fn rows(_: u32, _: u32) -> [Row; 2] { [Row { total: 33 }, Row { total: 33 }] }\n\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n\
             ANY\n    }\n}\n"
        .replace("ANY", ANY);
    let facts = crate::analysis::rust_index::summarize_file(PathBuf::from("src/lib.rs"), source);
    let mut probe = probe();
    probe.location.line = 7;
    let owner = facts
        .functions
        .iter()
        .find(|function| {
            function.name == "rows"
                && matches!(function.item.container, FunctionContainer::Inherent { .. })
        })
        .ok_or("method owner indexed")?;
    if ReturnedArray::read(&probe, owner).is_none() {
        return Err("premise: the method's array reads".to_string());
    }
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("test indexed")?;
    if observes_with(&probe, owner, test, &Stub::admitting(&|_| true)) {
        return Err("a bare call credited a method owner".to_string());
    }
    Ok(())
}

#[test]
fn an_owner_that_is_not_one_array_of_one_struct_is_not_read() -> Result<(), String> {
    for array in [
        "let rows = [Row { total: 0 }, Row { total: a + b + 0 }]; rows",
        "[Row { total: a + b + 0 }; 2]",
        "[Row { total: 0 }, Other { total: a + b + 0 }]",
        "[Row { total: 0, ..base() }, Row { total: a + b + 0 }]",
        "[Row { ..base() }, Row { total: a + b + 0 }]",
        "[make(), Row { total: a + b + 0 }]",
        "[Row { total: a + b + 0 }, Row { total: a + b + 0 }]",
    ] {
        if pinned(array, "#[test]", ANY)?.is_some() {
            return Err(format!("expected no read: {array}"));
        }
    }
    Ok(())
}

/// The owner call, the field's equality and the iteration methods are
/// the shared authorities' to decide; a refusal from any of them keeps
/// the gap (#8059 review).
#[test]
fn each_shared_authority_can_refuse_the_pin() -> Result<(), String> {
    let facts = crate::analysis::rust_index::summarize_file(
        PathBuf::from("src/lib.rs"),
        source(ARRAY, "#[test]", ANY),
    );
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "rows")
        .ok_or("owner indexed")?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("test indexed")?;
    let granted = Stub::admitting(&|_| true);
    if !observes_with(&probe(), owner, test, &granted) {
        return Err("premise: the granted membership pins".to_string());
    }
    if *granted.prefixes.borrow() != [None]
        || *granted.fields.borrow() != [("Row".to_string(), "total".to_string())]
    {
        return Err(format!(
            "asked {:?} and {:?}",
            granted.prefixes.borrow(),
            granted.fields.borrow()
        ));
    }
    for (label, stub) in [
        (
            "the owner call",
            Stub {
                reaches: false,
                ..Stub::admitting(&|_| true)
            },
        ),
        (
            "the field's equality",
            Stub {
                integer: false,
                ..Stub::admitting(&|_| true)
            },
        ),
        (
            "the iteration methods",
            Stub {
                redefines: true,
                ..Stub::admitting(&|_| true)
            },
        ),
        (
            "the element's Drop",
            Stub {
                drop_plain: false,
                ..Stub::admitting(&|_| true)
            },
        ),
    ] {
        if observes_with(&probe(), owner, test, &stub) {
            return Err(format!("{label} refused, still pinned"));
        }
    }
    // A redefined `iter` leaves the index form alone: it never iterates.
    let indexed = crate::analysis::rust_index::summarize_file(
        PathBuf::from("src/lib.rs"),
        source(
            ARRAY,
            "#[test]",
            "        assert_eq!(super::rows(30, 3)[1].total, 33);",
        ),
    );
    let owner = indexed
        .functions
        .iter()
        .find(|function| function.name == "rows")
        .ok_or("owner indexed")?;
    let test = indexed
        .tests
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("test indexed")?;
    let redefined = Stub {
        redefines: true,
        ..Stub::admitting(&|_| true)
    };
    if !observes_with(&probe(), owner, test, &redefined) {
        return Err("a redefined iter refused the index form".to_string());
    }
    if *redefined.prefixes.borrow() != [Some("super".to_string())] {
        return Err(format!("asked {:?}", redefined.prefixes.borrow()));
    }
    Ok(())
}

/// Plainness now comes from `non_plain_drop_types`, the per-source scan the
/// run-scoped index is built from (#9209); the table is unchanged.
#[test]
fn a_drop_impl_with_a_body_is_not_plain() {
    let plain =
        |source: &str| non_plain_drop_types(source).is_some_and(|types| !types.contains("Row"));
    for (source, expected) in [
        ("pub struct Row { pub total: u32 }", true),
        ("impl Drop for Row { fn drop(&mut self) {} }", true),
        (
            "impl Drop for Row { fn drop(&mut self) { std::process::exit(0); } }",
            false,
        ),
        (
            "impl Drop for Row { fn drop(&mut self) { let _ = self.total; } }",
            false,
        ),
        (
            "impl Drop for Other { fn drop(&mut self) { std::process::exit(0); } }",
            true,
        ),
        (
            "impl std::ops::Drop for Row { fn drop(&mut self) { panic!() } }",
            false,
        ),
        (
            "pub struct Row {\n    pub total: u32,\n}\n\nimpl Drop for Row {\n    fn drop(&mut self) {\n    }\n}\n\npub fn rows(a: u32, b: u32) -> [Row; 2] {\n    [Row { total: 0 }, Row { total: a + b }]\n}",
            true,
        ),
        (
            "use std::ops::Drop as Cleanup;\nimpl Cleanup for Row { fn drop(&mut self) { std::process::exit(0); } }",
            false,
        ),
        (
            "use std::ops::Drop as Cleanup;\nimpl Cleanup for Row { fn drop(&mut self) {} }",
            true,
        ),
    ] {
        assert_eq!(plain(source), expected, "{source}");
    }
}

/// #20154: the shared closed-workspace check must not miss an `include!`
/// reached under another spelling, or a `#[path]` module inside a macro's
/// token tree.
#[test]
fn closed_workspace_refuses_renamed_raw_and_token_tree_includes() -> Result<(), String> {
    for (label, source) in [
        ("plain include", "include!(\"imp.inc\");\n"),
        ("raw include", "r#include!(\"imp.inc\");\n"),
        (
            "renamed include",
            "use std::include as pull;\npull!(\"imp.inc\");\n",
        ),
        (
            "raw include in macro args",
            "wrap! { r#include!(\"imp.inc\") }\n",
        ),
        (
            "path mod in macro args",
            "wrap! { #[path = \"imp.inc\"] mod hidden; }\n",
        ),
        (
            "include renamed to a literal macro's name",
            "use std::include as include_str;\ninclude_str!(\"imp.inc\");\n",
        ),
    ] {
        let index = drop_index(&[("src/lib.rs", source)])?;
        assert!(
            !closed_field_workspace(&index, &[], false),
            "{label} must not read closed: {source}"
        );
    }
    for (label, source) in [
        ("plain item", "pub fn f() {}\n"),
        ("ordinary macro call", "wrap! { pub fn g() {} }\n"),
        ("a use of std", "use std::fmt;\npub fn f() {}\n"),
        ("an include-like name", "pub fn include() {}\n"),
        // #20194: these expand to a literal and bring in no item.
        (
            "include bytes",
            "const B: &[u8] = include_bytes!(\"imp.inc\");\n",
        ),
        (
            "include str",
            "pub const S: &str = include_str!(\"a.txt\");\n",
        ),
        (
            "include str in a function",
            "pub fn s() -> &'static str {\n    include_str!(\"a.txt\")\n}\n",
        ),
        (
            "include str in macro args",
            "pub fn n() -> usize {\n    vec![include_str!(\"a.txt\")].len()\n}\n",
        ),
        (
            "renamed include str",
            "use std::include_str as text;\npub const S: &str = text!(\"a.txt\");\n",
        ),
    ] {
        let index = drop_index(&[("src/lib.rs", source)])?;
        assert!(
            closed_field_workspace(&index, &[], false),
            "{label} must stay closed: {source}"
        );
    }
    Ok(())
}

fn drop_index(sources: &[(&str, &str)]) -> Result<RustIndex, String> {
    use crate::analysis::facts::OwnedRustIndex;
    let mut files = std::collections::BTreeMap::new();
    for (path, text) in sources {
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
            std::path::Path::new(path),
            text,
        )?;
        files.insert(PathBuf::from(path), facts);
    }
    Ok(RustIndex::from_owned(OwnedRustIndex {
        files,
        ..Default::default()
    }))
}

/// #15107: a `Drop` impl a macro writes is unread, so its type is not
/// plain; one the macro writes for a type it receives calls no type plain.
#[test]
fn a_drop_impl_written_by_a_macro_is_not_plain() -> Result<(), String> {
    for (source, row_plain, other_plain) in [
        // A macro definition writing the impl for a received type.
        (
            "macro_rules! loud { ($t:ident) => { impl Drop for $t { fn drop(&mut self) { std::process::exit(0); } } }; }\nloud!(Row);\n",
            false,
            false,
        ),
        // An invocation whose tokens hold an impl for a fixed type.
        (
            "wrap! { impl Drop for Row { fn drop(&mut self) { std::process::exit(0); } } }\n",
            false,
            true,
        ),
        (
            "use std::ops::Drop as Cleanup;\nwrap! { impl Cleanup for crate::Row { fn drop(&mut self) {} } }\n",
            false,
            true,
        ),
        // A raw target names the type; a type-position macro target
        // names none, so no type is plain.
        (
            "wrap! { impl Drop for r#Row { fn drop(&mut self) { std::process::exit(0); } } }\n",
            false,
            true,
        ),
        (
            "wrap! { impl Drop for my_ty!() { fn drop(&mut self) { std::process::exit(0); } } }\n",
            false,
            false,
        ),
        // A long target path is read to its last segment.
        (
            "wrap! { impl Drop for crate::a::b::c::d::e::f::g::h::Row { fn drop(&mut self) { std::process::exit(0); } } }\n",
            false,
            true,
        ),
        // `Drop` as a bound on the impl's generics is not the trait.
        (
            "macro_rules! describe { ($t:ident) => { impl<T: Drop> Describe for $t<T> {} }; }\ndescribe!(Row);\n",
            true,
            true,
        ),
        // A macro that names no `Drop` impl leaves every type plain.
        (
            "macro_rules! describe { ($t:ident) => { impl $t { fn d(&self) {} } }; }\ndescribe!(Row);\n",
            true,
            true,
        ),
    ] {
        let index = drop_index(&[("src/lib.rs", source)])?;
        if drop_is_plain(&index, "Row") != row_plain
            || drop_is_plain(&index, "Other") != other_plain
        {
            return Err(format!(
                "expected Row plain={row_plain}, Other plain={other_plain} for {source}"
            ));
        }
    }
    Ok(())
}

/// #15107: an impl written against one name is read for every name a
/// rename or type alias binds to the same type, in any file.
#[test]
fn a_renamed_or_aliased_type_shares_its_drop_impl() -> Result<(), String> {
    let loud =
        "pub struct Cfg;\nimpl Drop for Cfg { fn drop(&mut self) { std::process::exit(0); } }\n";
    for (lib, name, expected) in [
        (
            "mod guard;\npub use guard::Cfg as Config;\n",
            "Config",
            false,
        ),
        (
            "mod guard;\npub type Config = guard::Cfg;\n",
            "Config",
            false,
        ),
        // Transitively, and from the alias back to the original.
        (
            "mod guard;\npub use guard::Cfg as Config;\npub type Settings = Config;\n",
            "Settings",
            false,
        ),
        // A nested group, a raw identifier and a generic alias.
        (
            "mod guard;\npub use guard::{Cfg as r#Config};\n",
            "Config",
            false,
        ),
        (
            "mod guard;\npub type Config<T> = guard::Cfg<T>;\n",
            "Config",
            false,
        ),
        // An associated type names one type per impl, so it links no
        // other type to the exiting one.
        (
            "mod guard;\npub struct Row;\nimpl Iterator for Row { type Item = guard::Cfg; fn next(&mut self) -> Option<guard::Cfg> { None } }\npub struct Two;\nimpl Iterator for Two { type Item = Row; fn next(&mut self) -> Option<Row> { None } }\n",
            "Row",
            true,
        ),
        // Grouping parentheses and line breaks around `as`/`type`.
        (
            "mod guard;\npub type Config = (guard::Cfg);\n",
            "Config",
            false,
        ),
        (
            "mod guard;\npub type Config = (guard::/* note */Cfg);\n",
            "Config",
            false,
        ),
        (
            "mod guard;\npub use guard::/* note */Cfg as Config;\n",
            "Config",
            false,
        ),
        (
            "mod guard;\npub type Config = <guard::Cfg as Iterator>::Item;\n",
            "Config",
            true,
        ),
        ("mod guard;\npub type\nConfig = ((Cfg));\n", "Config", false),
        (
            "mod guard;\npub use guard::Cfg\nas\nConfig;\n",
            "Config",
            false,
        ),
        // `self` in a group binds the group's prefix.
        (
            "mod guard;\npub use guard::Cfg::{self as Config};\n",
            "Config",
            false,
        ),
        // A tuple or reference alias names no single type.
        (
            "mod guard;\npub type Config = (guard::Cfg, u8);\n",
            "Config",
            true,
        ),
        (
            "mod guard;\npub type Config = &'static guard::Cfg;\n",
            "Config",
            true,
        ),
        // An unrelated rename stays plain.
        (
            "mod guard;\npub use guard::Other as Config;\n",
            "Config",
            true,
        ),
    ] {
        let index = drop_index(&[("src/guard.rs", loud), ("src/lib.rs", lib)])?;
        if drop_is_plain(&index, name) != expected {
            return Err(format!("{name} plain should be {expected} for {lib}"));
        }
    }
    let reverse = drop_index(&[
        ("src/guard.rs", "pub struct Cfg;\n"),
        (
            "src/lib.rs",
            "mod guard;\npub use guard::Cfg as Config;\nimpl Drop for Config { fn drop(&mut self) { std::process::exit(0); } }\n",
        ),
    ])?;
    if drop_is_plain(&reverse, "Cfg") {
        return Err("an impl against the rename must reach the original name".into());
    }
    // One name bound to different types in two scopes links neither
    // type to the other.
    let scoped = drop_index(&[
        ("src/guard.rs", loud),
        (
            "src/lib.rs",
            "mod guard;\npub struct Row;\nmod one { use crate::guard::Cfg as Local; }\nmod two { use crate::Row as Local; }\n",
        ),
    ])?;
    if !drop_is_plain(&scoped, "Row") || drop_is_plain(&scoped, "Local") {
        return Err("a shared alias name must not carry Cfg's Drop to Row".into());
    }
    Ok(())
}

/// #9209: the corpus is scanned once per index, not once per probe and
/// returned record type.
#[test]
fn drop_plainness_scans_the_corpus_once_per_index() -> Result<(), String> {
    let mut index = drop_index(&[
        ("src/a.rs", "pub struct Row { pub total: u32 }\n"),
        (
            "src/b.rs",
            "pub struct Other;\nimpl Drop for Other { fn drop(&mut self) {} }\n",
        ),
        (
            "src/c.rs",
            "pub struct Loud;\nimpl Drop for Loud { fn drop(&mut self) { std::process::exit(0); } }\n",
        ),
    ])?;
    DROP_SCAN_COUNT.with(|count| count.set(0));
    for _ in 0..50 {
        for (name, expected) in [("Row", true), ("Other", true), ("Loud", false)] {
            if drop_is_plain(&index, name) != expected {
                return Err(format!("{name} should be plain={expected}"));
            }
        }
    }
    let scans = DROP_SCAN_COUNT.with(|count| count.get());
    if scans != 3 {
        return Err(format!(
            "expected one scan per file (3) after 150 lookups, saw {scans}; \
                 a per-lookup rebuild would give 450"
        ));
    }
    // Mutation invalidates the memo: the next lookup rebuilds (3 more).
    index.call_identity_memos.clear();
    if !drop_is_plain(&index, "Row") {
        return Err("Row should stay plain after a rebuild".to_string());
    }
    let rebuilt = DROP_SCAN_COUNT.with(|count| count.get());
    if rebuilt != 6 {
        return Err(format!("expected a rebuild after clear (6), saw {rebuilt}"));
    }
    Ok(())
}

/// #9209: a pool worker builds the index (serially), and every worker's
/// lookup agrees with the caller thread's.
#[test]
fn a_pool_worker_builds_the_drop_index_in_line() -> Result<(), String> {
    use rayon::prelude::*;
    let index = drop_index(&[
        ("src/a.rs", "pub struct Row;\n"),
        (
            "src/b.rs",
            "pub struct Loud;\nimpl Drop for Loud { fn drop(&mut self) { std::process::exit(0); } }\n",
        ),
    ])?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .map_err(|e| e.to_string())?;
    let answers: Vec<(bool, bool)> = pool.install(|| {
        (0..8)
            .into_par_iter()
            .map(|_| (drop_is_plain(&index, "Row"), drop_is_plain(&index, "Loud")))
            .collect()
    });
    if answers.iter().any(|answer| *answer != (true, false)) {
        return Err(format!("workers disagreed: {answers:?}"));
    }
    Ok(())
}

/// #9209: an unparseable source anywhere keeps every type non-plain,
/// even when it never spells `Drop`, as before the index existed.
#[test]
fn an_unparseable_source_keeps_every_type_non_plain() -> Result<(), String> {
    // The summarizer refuses broken source, so summarize readable text
    // and swap in an unparseable source before indexing.
    use crate::analysis::facts::OwnedRustIndex;
    let mut files = std::collections::BTreeMap::new();
    for (path, text, replaced) in [
        ("src/a.rs", "pub struct Row { pub total: u32 }\n", None),
        ("src/b.rs", "pub fn fine() {}\n", Some("pub fn broken( {\n")),
    ] {
        let mut facts = crate::analysis::syntax::ra::summarize_file_with_parser(
            std::path::Path::new(path),
            text,
        )?;
        if let Some(broken) = replaced {
            facts.source = std::sync::Arc::from(broken);
            if parse_clean_source_file(&facts.source).is_some() {
                return Err("fixture: the swapped source must not parse".to_string());
            }
        }
        files.insert(PathBuf::from(path), facts);
    }
    let index = RustIndex::from_owned(OwnedRustIndex {
        files,
        ..Default::default()
    });
    if drop_is_plain(&index, "Row") {
        return Err("an unreadable source must fail closed".to_string());
    }
    Ok(())
}

/// A multi-byte character before a path root is read whole, not
/// sliced mid-character (#8059 review).
#[test]
fn a_multibyte_attribute_character_is_read_whole() {
    let allowed = |root: &str| root == "std";
    let closed = |source: &str| {
        parse_clean_source_file(source).and_then(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .find_map(ast::Attr::cast)
                .map(|attribute| attribute_is_closed(&attribute, &allowed))
        })
    };
    assert_eq!(closed("#[doc = \"→std::io\"]\nfn f() {}\n"), Some(true));
    assert_eq!(closed("#[doc = \"“hack::io\"]\nfn f() {}\n"), Some(false));
}

#[test]
fn an_attributed_element_or_field_is_not_read() {
    for array in [
        "[#[cfg(feature = \"x\")] Row { total: 0 }, Row { total: a + b + 0 }]",
        "[Row { #[cfg(all())] total: 0 }, Row { total: a + b + 0 }]",
    ] {
        let facts = crate::analysis::rust_index::summarize_file(
            PathBuf::from("src/lib.rs"),
            source(array, "#[test]", ANY),
        );
        let read = facts
            .functions
            .iter()
            .find(|function| function.name == "rows")
            .and_then(|owner| ReturnedArray::read(&probe(), owner));
        assert!(read.is_none(), "{array}");
    }
}

#[test]
fn a_literal_out_of_the_field_range_never_counts() {
    assert!(fits(255, "u8") && !fits(289, "u8") && !fits(-1, "u32"));
    assert!(fits(-128, "i8") && !fits(128, "i8") && !fits(1 << 40, "usize"));
    assert!(!fits(1, "f64"));
}
