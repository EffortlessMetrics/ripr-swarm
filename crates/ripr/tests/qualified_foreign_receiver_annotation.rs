//! A multi-segment type annotation stops naming the workspace type only when
//! its path qualifier is shown foreign (#19560; RIPR-SPEC-0197). A test-body
//! `let` or a test function parameter annotated `std::path::Path` is the
//! standard library type even when the workspace declares its own `Path`, so
//! the test's `q.starts_with(..)` is not a call on the workspace method. A
//! qualifier is shown foreign when it is `std`/`core`/`alloc`, when the test's
//! file binds its first segment through a `use` or `extern crate` rooted
//! outside the workspace, or when nothing in the file (no `use`, `extern
//! crate`, `mod` or glob import) could bind it, leaving only the extern
//! prelude. Every other qualifier (a module or alias bound to the workspace,
//! `mod` declared in the file, a possible glob, `crate`/`self`/`super`, the
//! package's own crate name) keeps the last-segment reading, as does a
//! single-segment annotation.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-qualified-annotation-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const BEFORE_PREDICATE: &str = "if x > r.v {";
const AFTER_PREDICATE: &str = "if x >= r.v {";

/// The library: a workspace `Path` whose inherent `starts_with` reaches
/// `inner`, where the changed predicate lives. `tail` is appended (a unit
/// test module for the in-crate controls).
fn library(predicate: &str, tail: &str) -> String {
    format!(
        "pub struct Path {{\n    pub v: u32,\n}}\n\n\
         pub mod nested {{\n    pub use crate::Path;\n}}\n\n\
         impl Path {{\n    pub fn starts_with(&self, x: &str) -> bool {{\n        \
         inner(self, x.len() as u32)\n    }}\n}}\n\n\
         fn inner(r: &Path, x: u32) -> bool {{\n    {predicate} \n        return true;\n    }}\n    false\n}}\n{tail}"
    )
}

/// A unified diff of the one changed predicate line, with the whole file as
/// context.
fn diff(before: &str, after: &str) -> Result<String, String> {
    let before_lines: Vec<&str> = before.lines().collect();
    let after_lines: Vec<&str> = after.lines().collect();
    if before_lines.len() != after_lines.len() {
        return Err("the two library texts differ in length".to_string());
    }
    let mut out = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{n} +1,{n} @@\n",
        n = before_lines.len()
    );
    let mut changed = 0;
    for (old, new) in before_lines.iter().zip(&after_lines) {
        if old == new {
            out.push_str(&format!(" {old}\n"));
        } else {
            changed += 1;
            out.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    if changed != 1 {
        return Err(format!("expected one changed line, found {changed}"));
    }
    Ok(out)
}

struct Shape {
    package: &'static str,
    /// Appended to `src/lib.rs` (the in-crate test module).
    tail: &'static str,
    /// The text of `tests/probe.rs`, when the shape lives there.
    integration: Option<String>,
}

/// The `inner` predicate finding for the shape.
fn finding(shape: &Shape) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let write = |path: &str, text: &str| -> Result<(), String> {
        let target = scratch.0.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        &format!(
            "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n",
            shape.package
        ),
    )?;
    let before = library(BEFORE_PREDICATE, shape.tail);
    let after = library(AFTER_PREDICATE, shape.tail);
    write("src/lib.rs", &after)?;
    if let Some(test) = &shape.integration {
        write("tests/probe.rs", test)?;
    }
    write("change.diff", &diff(&before, &after)?)?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| {
            finding["probe"]["file"]
                .as_str()
                .is_some_and(|file| file.ends_with("src/lib.rs"))
        })
        .cloned()
        .ok_or_else(|| format!("no finding: {json}"))
}

/// The relation reason of the related row for `test_basic`, if any.
fn relation_of(finding: &Value) -> Option<String> {
    finding["related_tests"]
        .as_array()?
        .iter()
        .find(|row| row["name"] == "test_basic")
        .and_then(|row| row["relation_reason"].as_str())
        .map(str::to_string)
}

/// `#[test] fn test_basic() { <lines> }` in `tests/probe.rs`.
fn let_test(imports: &str, lines: &[&str]) -> String {
    let mut text = format!("{imports}\n#[test]\nfn test_basic() {{\n");
    for line in lines {
        text.push_str("    ");
        text.push_str(line);
        text.push('\n');
    }
    text.push_str("}\n");
    text
}

/// `#[rstest] fn test_basic(<parameter>) { assert!(q.starts_with("abc")); }`.
fn parameter_test(imports: &str, parameter: &str) -> String {
    format!(
        "use rstest::rstest;\n{imports}\n#[rstest]\nfn test_basic({parameter}) {{\n    assert!(q.starts_with(\"abc\"));\n}}\n"
    )
}

fn shape(package: &'static str, integration: String) -> Shape {
    Shape {
        package,
        tail: "",
        integration: Some(integration),
    }
}

const CALL: &str = "assert!(q.starts_with(\"abc\"));";

/// The control: the single-segment annotation through the package's own
/// import reads as a direct typed receiver.
fn baseline() -> Result<String, String> {
    let found = finding(&shape(
        "mycrate",
        let_test(
            "use mycrate::Path;\n",
            &["let q: Path = Path { v: 1 };", CALL],
        ),
    ))?;
    relation_of(&found).ok_or_else(|| format!("the baseline relates no test: {found}"))
}

#[test]
fn a_qualified_foreign_let_annotation_leaves_the_receiver_untyped() -> Result<(), String> {
    for annotation in [
        "std::path::Path",
        "&std::path::Path",
        "&mut std::path::Path",
        "::std::path::Path",
        // Every reference layer is peeled, each with its lifetime and `mut`,
        // and `r#std` denotes `std`.
        "& &std::path::Path",
        "&&std::path::Path",
        "&'static &'static mut std::path::Path",
        "&r#std::path::Path",
        "r#core::path::Path",
        "core::path::Path",
        "alloc::path::Path",
        "other::Path",
        // Bound by nothing in the file and no glob import: only the extern
        // prelude can supply the name.
        "unresolved_module::Path",
    ] {
        let found = finding(&shape(
            "mycrate",
            let_test("", &[&format!("let q: {annotation} = todo!();"), CALL]),
        ))?;
        assert_eq!(
            relation_of(&found),
            None,
            "let q: {annotation}: the foreign receiver must not relate the test: {found}"
        );
    }
    Ok(())
}

#[test]
fn a_qualified_foreign_test_parameter_leaves_the_receiver_untyped() -> Result<(), String> {
    for parameter in [
        "q: &std::path::Path",
        "q: std::path::Path",
        "q: &mut core::path::Path",
        "q: &::std::path::Path",
        "q: &other::Path",
    ] {
        let found = finding(&shape("mycrate", parameter_test("", parameter)))?;
        assert_eq!(
            relation_of(&found),
            None,
            "{parameter}: the foreign receiver must not relate the test: {found}"
        );
    }
    Ok(())
}

#[test]
fn an_established_local_qualifier_keeps_the_receiver_typed() -> Result<(), String> {
    let baseline = baseline()?;
    for (package, annotation) in [
        ("mycrate", "mycrate::Path"),
        ("mycrate", "&mycrate::Path"),
        ("mycrate", "&mut mycrate::Path"),
        ("mycrate", "mycrate::nested::Path"),
        ("my-crate", "my_crate::Path"),
    ] {
        let found = finding(&shape(
            package,
            let_test("", &[&format!("let q: {annotation} = todo!();"), CALL]),
        ))?;
        assert_eq!(
            relation_of(&found).as_deref(),
            Some(baseline.as_str()),
            "let q: {annotation}: {found}"
        );
    }
    Ok(())
}

#[test]
fn an_established_local_qualifier_keeps_a_test_parameter_typed() -> Result<(), String> {
    let baseline = baseline()?;
    for parameter in ["q: &mycrate::Path", "q: mycrate::nested::Path"] {
        let found = finding(&shape("mycrate", parameter_test("", parameter)))?;
        assert_eq!(
            relation_of(&found).as_deref(),
            Some(baseline.as_str()),
            "{parameter}: {found}"
        );
    }
    Ok(())
}

#[test]
fn crate_and_super_qualifiers_keep_the_unit_test_receiver_typed() -> Result<(), String> {
    const UNQUALIFIED: &str = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn test_basic() {\n        let q: Path = Path { v: 1 };\n        assert!(q.starts_with(\"abc\"));\n    }\n}\n";
    const CRATE: &str = "\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn test_basic() {\n        let q: crate::Path = crate::Path { v: 1 };\n        assert!(q.starts_with(\"abc\"));\n    }\n}\n";
    const SUPER: &str = "\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn test_basic() {\n        let q: super::Path = super::Path { v: 1 };\n        assert!(q.starts_with(\"abc\"));\n    }\n}\n";
    const FOREIGN: &str = "\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn test_basic() {\n        let q: std::path::Path = todo!();\n        assert!(q.starts_with(\"abc\"));\n    }\n}\n";
    let unit = |tail: &'static str| {
        finding(&Shape {
            package: "mycrate",
            tail,
            integration: None,
        })
    };
    let baseline = relation_of(&unit(UNQUALIFIED)?)
        .ok_or_else(|| "the unit-test baseline relates no test".to_string())?;
    for (name, tail) in [("crate", CRATE), ("super", SUPER)] {
        let found = unit(tail)?;
        assert_eq!(
            relation_of(&found).as_deref(),
            Some(baseline.as_str()),
            "{name}::Path: {found}"
        );
    }
    // An in-file test stays related by its file, but no longer as a call on
    // the workspace type.
    let foreign = unit(FOREIGN)?;
    assert_ne!(
        relation_of(&foreign).as_deref(),
        Some(baseline.as_str()),
        "the foreign unit-test receiver must not read as the workspace type: {foreign}"
    );
    Ok(())
}

/// The (b) rows: the file binds the qualifier by a `use` or `extern crate`
/// rooted outside the workspace.
#[test]
fn a_foreign_rooted_binding_leaves_the_receiver_untyped() -> Result<(), String> {
    for (imports, annotation) in [
        ("use std::path;\n", "path::Path"),
        ("use std::path as p;\n", "p::Path"),
        ("use other_crate::thing;\n", "thing::Path"),
        ("use ::other_crate::thing;\n", "thing::Path"),
        ("use other_crate::{thing, more};\n", "&thing::Path"),
        ("use other_crate::thing::{self, more};\n", "thing::Path"),
        ("extern crate other as o;\n", "o::Path"),
        ("use std::path;\nuse path as alias;\n", "alias::Path"),
        // A glob import cannot rebind a name a `use` already binds.
        ("use std::path;\nuse std::io::*;\n", "path::Path"),
        // Nor does a workspace glob rebind a sysroot crate name.
        ("use mycrate::*;\n", "std::path::Path"),
        ("use mycrate::*;\n", "&core::path::Path"),
    ] {
        let found = finding(&shape(
            "mycrate",
            let_test(imports, &[&format!("let q: {annotation} = todo!();"), CALL]),
        ))?;
        assert_eq!(
            relation_of(&found),
            None,
            "{imports}let q: {annotation}: the foreign receiver must not relate the test: {found}"
        );
    }
    Ok(())
}

/// A glob import could bring a module of the qualifier's name into scope, so
/// an otherwise unbound qualifier is not shown foreign and keeps main's
/// reading.
#[test]
fn a_possible_glob_binding_keeps_the_last_segment_reading() -> Result<(), String> {
    let baseline = baseline()?;
    for imports in ["use mycrate::*;\n", "use std::io::*;\n"] {
        let found = finding(&shape(
            "mycrate",
            let_test(imports, &["let q: nested::Path = todo!();", CALL]),
        ))?;
        assert_eq!(
            relation_of(&found).as_deref(),
            Some(baseline.as_str()),
            "{imports}let q: nested::Path: {found}"
        );
    }
    Ok(())
}

/// The module- and alias-qualified spellings of the workspace type are not
/// shown foreign, so they keep main's reading.
#[test]
fn a_module_or_alias_bound_to_the_workspace_keeps_the_receiver_typed() -> Result<(), String> {
    let baseline = baseline()?;
    let inline_module = "mod nested {\n    pub use mycrate::nested::Path;\n}\n";
    for (imports, annotation) in [
        ("use mycrate::nested;\n", "nested::Path"),
        ("use mycrate::nested;\n", "&nested::Path"),
        ("use mycrate::nested;\n", "&mut nested::Path"),
        ("use mycrate::nested;\n", "&'static nested::Path"),
        ("use mycrate::nested;\n", "nested::Path<u8>"),
        ("use mycrate::nested;\n", "nested :: Path"),
        ("use mycrate::nested as m;\n", "m::Path"),
        // A sysroot crate name the file itself binds to the workspace or
        // declares as a module is that binding, not the sysroot crate.
        ("use mycrate::nested as core;\n", "core::Path"),
        ("use mycrate::nested as std;\n", "&std::Path"),
        ("extern crate mycrate as alloc;\n", "alloc::nested::Path"),
        (
            "mod core {\n    pub use mycrate::nested::Path;\n}\n",
            "core::Path",
        ),
        ("use crate::nested as m;\n", "m::Path"),
        ("use mycrate as mc;\n", "mc::nested::Path"),
        ("use mycrate as mc;\n", "mc::Path"),
        ("use mycrate as mc;\nuse mc::nested;\n", "nested::Path"),
        ("extern crate mycrate as mc;\n", "mc::Path"),
        ("use mycrate::*;\n", "nested::Path"),
        ("use mycrate::{nested, Path as _};\n", "nested::Path"),
        ("use mycrate::{self as mc, Path as _};\n", "mc::Path"),
        ("use mycrate::nested::{self, Path as _};\n", "nested::Path"),
        ("mod nested;\n", "nested::Path"),
        (inline_module, "nested::Path"),
        // `mod r#nested` declares `nested`, and `r#std` is the file's own
        // `std` binding.
        (
            "mod r#nested {\n    pub use mycrate::nested::Path;\n}\n",
            "nested::Path",
        ),
        ("use mycrate::nested as r#std;\n", "&r#std::Path"),
        ("use mycrate::nested as std;\n", "& &r#std::Path"),
        ("", "& &mycrate::Path"),
        ("", "&r#mycrate::nested::Path"),
        ("", "::mycrate::Path"),
        ("", "::mycrate::nested::Path"),
    ] {
        let found = finding(&shape(
            "mycrate",
            let_test(imports, &[&format!("let q: {annotation} = todo!();"), CALL]),
        ))?;
        assert_eq!(
            relation_of(&found).as_deref(),
            Some(baseline.as_str()),
            "{imports}let q: {annotation}: {found}"
        );
    }
    Ok(())
}

#[test]
fn a_multi_line_or_tuple_annotation_keeps_the_receiver_typed() -> Result<(), String> {
    let baseline = baseline()?;
    let multi_line = let_test(
        "use mycrate::nested;\n",
        &["let q: nested::Path", "    = todo!();", CALL],
    );
    let tuple = let_test(
        "use mycrate::nested;\n",
        &["let (q, _n): (nested::Path, u8) = todo!();", CALL],
    );
    for (name, text) in [("multi-line", multi_line), ("tuple", tuple)] {
        let found = finding(&shape("mycrate", text))?;
        assert_eq!(
            relation_of(&found).as_deref(),
            Some(baseline.as_str()),
            "{name} let annotation: {found}"
        );
    }
    Ok(())
}
