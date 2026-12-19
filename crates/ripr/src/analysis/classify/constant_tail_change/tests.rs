#![cfg(not(ripr_lib_test_skip = "analysis::classify::constant_tail_change"))]
use super::*;
use crate::analysis::rust_index::RaRustSyntaxAdapter;
use crate::analysis::rust_index::RustSyntaxAdapter;
use crate::domain::{DeltaKind, ProbeId, SourceLocation};
use std::path::{Path, PathBuf};

/// One-hunk unified diff of `old` → `new` (common prefix and suffix
/// lines kept as context, the middle replaced).
fn unified_diff_at(path: &str, old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let prefix = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old_lines[prefix..]
        .iter()
        .rev()
        .zip(new_lines[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old_lines[prefix..old_lines.len() - suffix];
    let added = &new_lines[prefix..new_lines.len() - suffix];
    let mut diff = format!(
        "--- a/{path}\n+++ b/{path}\n@@ -{},{} +{},{} @@\n",
        prefix + 1,
        old_lines.len() - prefix,
        prefix + 1,
        new_lines.len() - prefix
    );
    for line in removed {
        diff.push_str(&format!("-{line}\n"));
    }
    for line in added {
        diff.push_str(&format!("+{line}\n"));
    }
    for line in &new_lines[new_lines.len() - suffix..] {
        diff.push_str(&format!(" {line}\n"));
    }
    diff
}

/// The change read for the `return_value` probe on the new-side line
/// holding `changed` inside owner `owner`, with the diff `old` → `new`.
fn read(
    old: &str,
    new: &str,
    owner: &str,
    changed: &str,
) -> Result<Option<ConstantTailChange>, String> {
    read_family(old, new, owner, changed, ProbeFamily::ReturnValue)
}

fn read_family(
    old: &str,
    new: &str,
    owner: &str,
    changed: &str,
    family: ProbeFamily,
) -> Result<Option<ConstantTailChange>, String> {
    read_with(old, new, owner, changed, family, false)
}

fn read_with(
    old: &str,
    new: &str,
    owner: &str,
    changed: &str,
    family: ProbeFamily,
    base_may_rebind_vec: bool,
) -> Result<Option<ConstantTailChange>, String> {
    read_in(
        ("src/lib.rs", old, new),
        &[],
        owner,
        changed,
        family,
        base_may_rebind_vec,
    )
}

/// [`read_with`] for an owner file `path` beside `others`, each
/// `(path, old, new)`: every file is indexed, every file whose sides
/// differ is changed, and the module declarations are read from both as
/// in production.
fn read_in(
    (path, old, new): (&str, &str, &str),
    others: &[(&str, &str, &str)],
    owner: &str,
    changed: &str,
    family: ProbeFamily,
    base_may_rebind_vec: bool,
) -> Result<Option<ConstantTailChange>, String> {
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new(path), new)?;
    let line = new
        .lines()
        .position(|line| line.trim() == changed)
        .ok_or("fixture premise: changed line missing")?
        + 1;
    let function = facts
        .functions
        .iter()
        .find(|function| {
            function.name == owner && (function.start_line..=function.end_line).contains(&line)
        })
        .cloned()
        .ok_or("fixture premise: owner not indexed")?;
    let mut index = RustIndex::default();
    index.insert_file(PathBuf::from(path), facts, true);
    let changed_file = crate::analysis::diff::parse_unified_diff(&unified_diff_at(path, old, new))
        .into_iter()
        .next()
        .ok_or("fixture premise: diff did not parse")?;
    let mut other_changes = Vec::new();
    for (other, other_old, other_new) in others {
        let other_facts = RaRustSyntaxAdapter.summarize_file(Path::new(other), other_new)?;
        index.insert_file(PathBuf::from(other), other_facts, true);
        if other_old != other_new {
            other_changes.extend(crate::analysis::diff::parse_unified_diff(&unified_diff_at(
                other, other_old, other_new,
            )));
        }
    }
    let all_changes: Vec<ChangedFile> = std::iter::once(changed_file.clone())
        .chain(other_changes)
        .collect();
    let modules = ModuleDeclarations::read(
        std::iter::once((Path::new(path), new)).chain(
            others
                .iter()
                .map(|(other, _, other_new)| (Path::new(*other), *other_new)),
        ),
        all_changes.iter().map(|file| {
            let source =
                find_file_facts(&index, &file.path).map(|facts| facts.data().source.as_ref());
            (file, source)
        }),
    );
    if changed_file.added_lines.is_empty() {
        return Err("fixture premise: diff adds nothing".into());
    }
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:src_lib_rs:tail".into()),
        location: SourceLocation::new(path, line, 5),
        owner: Some(function.id.clone()),
        family,
        delta: DeltaKind::Value,
        before: None,
        after: Some(changed.into()),
        expression: changed.into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    Ok(constant_tail_change(
        &probe,
        &function,
        &changed_file,
        &index,
        &modules,
        // As in production: the diff-wide base-side scan, here over the
        // changed files.
        base_may_rebind_vec || base_side_may_rebind_trusted_macros(&all_changes, &index),
    ))
}

#[test]
fn bool_constant_replaced_by_the_other_bool_is_admitted() -> Result<(), String> {
    let old = "pub fn ready() -> bool {\n    true\n}\n";
    let new = "pub fn ready() -> bool {\n    false\n}\n";
    let change = read(old, new, "ready", "false")?.ok_or("true -> false refused")?;
    assert_eq!(change.line, 2);
    assert_eq!(change.text, "false");
    Ok(())
}

#[test]
fn emptied_vec_constant_is_admitted() -> Result<(), String> {
    let old = "pub fn items() -> Vec<i32> {\n    vec![1, 2]\n}\n";
    let new = "pub fn items() -> Vec<i32> {\n    vec![]\n}\n";
    let change = read(old, new, "items", "vec![]")?.ok_or("vec emptied refused")?;
    assert_eq!(change.text, "vec![]");
    // Lengths differ, so element width never decides it.
    let old = "pub fn items() -> Vec<i32> {\n    vec![300]\n}\n";
    assert!(read(old, new, "items", "vec![]")?.is_some());
    Ok(())
}

/// The sink text is the raw tail: a masked copy would blank the byte
/// literals (`vec![b   , b   ]`).
#[test]
fn char_literal_tail_keeps_its_raw_text() -> Result<(), String> {
    let old = "pub fn bytes() -> Vec<u8> {\n    vec![b'a', b'b']\n}\n";
    let new = "pub fn bytes() -> Vec<u8> {\n    vec![b'x', b'y']\n}\n";
    let change = read(old, new, "bytes", "vec![b'x', b'y']")?.ok_or("bytes refused")?;
    assert_eq!(change.text, "vec![b'x', b'y']");
    let old = "pub fn letter() -> char {\n    'a'\n}\n";
    let new = "pub fn letter() -> char {\n    'b'\n}\n";
    let change = read(old, new, "letter", "'b'")?.ok_or("char refused")?;
    assert_eq!(change.text, "'b'");
    Ok(())
}

#[test]
fn a_name_in_the_new_tail_is_refused() -> Result<(), String> {
    for (old, new, owner, changed) in [
        (
            "pub fn neg(delta: i32) -> i32 {\n    0\n}\n",
            "pub fn neg(delta: i32) -> i32 {\n    -delta\n}\n",
            "neg",
            "-delta",
        ),
        (
            "pub fn both(a: bool, b: bool) -> bool {\n    false\n}\n",
            "pub fn both(a: bool, b: bool) -> bool {\n    a & b\n}\n",
            "both",
            "a & b",
        ),
        (
            "pub struct P { pub x: i32 }\npub fn px(p: P) -> i32 {\n    0\n}\n",
            "pub struct P { pub x: i32 }\npub fn px(p: P) -> i32 {\n    p.x\n}\n",
            "px",
            "p.x",
        ),
        (
            "const ON: bool = true;\npub fn on() -> bool {\n    false\n}\n",
            "const ON: bool = true;\npub fn on() -> bool {\n    ON\n}\n",
            "on",
            "ON",
        ),
    ] {
        assert_eq!(read(old, new, owner, changed)?, None, "{changed}");
    }
    Ok(())
}

/// #15274: a unit variant of a file-local enum replaced by a sibling unit
/// variant is a changed constant tail, for a free function and a method.
#[test]
fn a_unit_variant_replaced_by_a_sibling_variant_is_admitted() -> Result<(), String> {
    let enum_decl =
        "#[derive(Debug, PartialEq)]\npub enum Lv {\n    Off,\n    Debug,\n    Trace,\n}\n";
    let spaced = "#[derive(Clone, std::fmt::Debug,\n    core::cmp::PartialEq)]\npub enum Lv {\n    Debug,\n    Trace,\n}\n";
    let old = format!("{spaced}pub fn maxf() -> Lv {{\n    Lv::Trace\n}}\n");
    let new = format!("{spaced}pub fn maxf() -> Lv {{\n    Lv::Debug\n}}\n");
    read(&old, &new, "maxf", "Lv::Debug")?.ok_or("path-spelled derive refused")?;
    let old = format!("{enum_decl}pub fn maxf() -> Lv {{\n    Lv::Trace\n}}\n");
    let new = format!("{enum_decl}pub fn maxf() -> Lv {{\n    Lv::Debug\n}}\n");
    let change = read(&old, &new, "maxf", "Lv::Debug")?.ok_or("free fn variant refused")?;
    assert_eq!(change.text, "Lv::Debug");
    let old = format!(
        "{enum_decl}impl Lv {{\n    pub fn max() -> Lv {{\n        Lv::Trace\n    }}\n}}\n"
    );
    let new = format!(
        "{enum_decl}impl Lv {{\n    pub fn max() -> Lv {{\n        Lv::Debug\n    }}\n}}\n"
    );
    let change = read(&old, &new, "max", "Lv::Debug")?.ok_or("method variant refused")?;
    assert_eq!(change.text, "Lv::Debug");
    Ok(())
}

/// #15274: every variant tail the file does not prove to be two different
/// unit variants of one local enum keeps the fail-closed reading.
#[test]
fn a_variant_tail_without_a_proven_local_unit_enum_is_refused() -> Result<(), String> {
    let tail = |decl: &str, old_tail: &str, new_tail: &str| {
        (
            format!("{decl}pub fn maxf() -> Lv {{\n    {old_tail}\n}}\n"),
            format!("{decl}pub fn maxf() -> Lv {{\n    {new_tail}\n}}\n"),
            new_tail.to_string(),
        )
    };
    for (old, new, changed) in [
        // Not declared in this file.
        tail("use other::Lv;\n", "Lv::Trace", "Lv::Debug"),
        // Associated constants on a struct, which may hold equal values.
        tail(
            "pub struct Lv(u8);\nimpl Lv {\n    pub const Debug: Lv = Lv(1);\n    pub const Trace: Lv = Lv(1);\n}\n",
            "Lv::Trace",
            "Lv::Debug",
        ),
        // An enum whose associated const shadows a variant spelling.
        tail(
            "pub enum Lv {\n    Debug,\n    Trace,\n}\nimpl Lv {\n    pub const Debug: Lv = Lv::Trace;\n}\n",
            "Lv::Trace",
            "Lv::Debug",
        ),
        // A tuple variant is a constructor, not a unit value.
        tail(
            "pub enum Lv {\n    Debug(u8),\n    Trace,\n}\n",
            "Lv::Trace",
            "Lv::Debug",
        ),
        // A variant of another enum (refused as not distinct).
        tail(
            "pub enum Lv {\n    Debug,\n    Trace,\n}\npub enum Mode {\n    Debug,\n}\n",
            "Lv::Trace",
            "Mode::Debug",
        ),
        // `Self::` is not resolved here.
        tail(
            "pub enum Lv {\n    Debug,\n    Trace,\n}\n",
            "Lv::Trace",
            "Self::Debug",
        ),
        // A constant replaced by a variant or the other way round.
        tail(
            "pub enum Lv {\n    Debug,\n    Trace,\n}\n",
            "0",
            "Lv::Debug",
        ),
        // A hand-written `PartialEq` may answer `true` for every pair.
        tail(
            "#[derive(Debug)]\npub enum Lv {\n    Debug,\n    Trace,\n}\nimpl PartialEq for Lv {\n    fn eq(&self, _: &Lv) -> bool {\n        true\n    }\n}\n",
            "Lv::Trace",
            "Lv::Debug",
        ),
        // No derive at all.
        tail(
            "pub enum Lv {\n    Debug,\n    Trace,\n}\n",
            "Lv::Trace",
            "Lv::Debug",
        ),
        // A derive gated behind `cfg_attr` may be absent.
        tail(
            "#[cfg_attr(test, derive(Debug, PartialEq))]\npub enum Lv {\n    Debug,\n    Trace,\n}\n",
            "Lv::Trace",
            "Lv::Debug",
        ),
        // `PartialEq` derived without `Debug` leaves a hand-written `{:?}`.
        tail(
            "#[derive(PartialEq)]\npub enum Lv {\n    Debug,\n    Trace,\n}\n",
            "Lv::Trace",
            "Lv::Debug",
        ),
        // An imported `PartialEq` may be another derive macro.
        tail(
            "use my_derives::PartialEq;\n#[derive(Debug, PartialEq)]\npub enum Lv {\n    Debug,\n    Trace,\n}\n",
            "Lv::Trace",
            "Lv::Debug",
        ),
    ] {
        assert_eq!(read(&old, &new, "maxf", &changed)?, None, "{changed}");
    }
    Ok(())
}

#[test]
fn a_name_in_the_old_tail_is_refused() -> Result<(), String> {
    let old = "pub fn enabled(flag: bool) -> bool {\n    flag\n}\n";
    let new = "pub fn enabled(flag: bool) -> bool {\n    false\n}\n";
    assert_eq!(read(old, new, "enabled", "false")?, None);
    let old = "pub fn enabled(flag: bool) -> bool {\n    !flag\n}\n";
    assert_eq!(read(old, new, "enabled", "false")?, None);
    Ok(())
}

/// The probe's paired removed line (`true`) is a constant, but the
/// base-side owner body also returns early, so it is not a whole-body
/// constant tail.
#[test]
fn a_base_body_that_is_not_a_constant_tail_is_refused() -> Result<(), String> {
    let old = "pub fn ready(flag: bool) -> bool {\n    if flag { return false; }\n    true\n}\n";
    let new = "pub fn ready(flag: bool) -> bool {\n    // c\n    false\n}\n";
    assert_eq!(read(old, new, "ready", "false")?, None);
    let old =
        "pub fn pick(x: i32) -> Vec<i32> {\n    if x == 0 { return Vec::new(); }\n    vec![9]\n}\n";
    let new = "pub fn pick(x: i32) -> Vec<i32> {\n    // c\n    vec![]\n}\n";
    assert_eq!(read(old, new, "pick", "vec![]")?, None);
    let old = "pub fn ready() -> bool {\n    let on = true;\n    on\n}\n";
    let new = "pub fn ready() -> bool {\n    false\n}\n";
    assert_eq!(read(old, new, "ready", "false")?, None);
    Ok(())
}

#[test]
fn constants_that_fold_equal_or_unprovably_apart_are_refused() -> Result<(), String> {
    for (old_tail, new_tail) in [
        ("false", "!true"),
        ("true", "true && !false"),
        ("false", "(true == false)"),
        ("vec![true]", "vec![!false]"),
        // Outside i8 range, an allowed overflow lint could wrap either.
        ("vec![200]", "vec![300]"),
        ("vec![-1]", "vec![255]"),
        // Floats are never folded.
        ("vec![1.0]", "vec![2.0]"),
        ("vec![1f32]", "vec![2f32]"),
        // `!` on an integer depends on its width.
        ("vec![!0]", "vec![1]"),
        // Repeat form is not folded.
        ("vec![true; 2]", "vec![false; 2]"),
    ] {
        let old = format!("pub fn value() -> T {{\n    {old_tail}\n}}\n");
        let new = format!("pub fn value() -> T {{\n    {new_tail}\n}}\n");
        assert_eq!(
            read(&old, &new, "value", new_tail)?,
            None,
            "{old_tail} -> {new_tail}"
        );
    }
    let old = "pub fn value() -> Vec<i8> {\n    vec![1, -2]\n}\n";
    let new = "pub fn value() -> Vec<i8> {\n    vec![1, -3]\n}\n";
    assert!(read(old, new, "value", "vec![1, -3]")?.is_some());
    Ok(())
}

#[test]
fn another_change_inside_the_owner_span_is_refused() -> Result<(), String> {
    // Header changed: the header line has no base-side counterpart.
    let old = "pub fn ready() -> bool {\n    true\n}\n";
    let new = "pub fn ready(_x: u8) -> bool {\n    false\n}\n";
    assert_eq!(read(old, new, "ready", "false")?, None);
    // A comment inside the body changed along with the tail.
    let old = "pub fn ready() -> bool {\n    // on\n    true\n}\n";
    let new = "pub fn ready() -> bool {\n    // off\n    false\n}\n";
    assert_eq!(read(old, new, "ready", "false")?, None);
    Ok(())
}

#[test]
fn a_rebound_vec_macro_is_refused() -> Result<(), String> {
    let rebind = "macro_rules! vec { ($($t:tt)*) => { Vec::<i32>::new() }; }\n";
    let old = format!("{rebind}pub fn items() -> Vec<i32> {{\n    vec![1, 2]\n}}\n");
    let new = format!("{rebind}pub fn items() -> Vec<i32> {{\n    vec![]\n}}\n");
    assert_eq!(read(&old, &new, "items", "vec![]")?, None);
    // Only the base side rebinds it.
    let old = format!("{rebind}pub fn items() -> Vec<i32> {{\n    vec![1, 2]\n}}\n");
    let new = "\npub fn items() -> Vec<i32> {\n    vec![]\n}\n";
    assert_eq!(read(&old, new, "items", "vec![]")?, None);
    Ok(())
}

/// #14953 review: an inner `#![cfg(any())]` in the body compiles the
/// function out, and the shared gate check reads only outer attributes.
#[test]
fn an_inner_attribute_in_the_body_is_refused() -> Result<(), String> {
    for inner in ["#![cfg(any())]", "#![allow(unused)]"] {
        let old = format!("pub fn ready() -> bool {{\n    {inner}\n    true\n}}\n");
        let new = format!("pub fn ready() -> bool {{\n    {inner}\n    false\n}}\n");
        assert_eq!(read(&old, &new, "ready", "false")?, None, "{inner}");
    }
    // Control: the same edit without the inner attribute is read.
    let old = "pub fn ready() -> bool {\n    true\n}\n";
    let new = "pub fn ready() -> bool {\n    false\n}\n";
    assert!(read(old, new, "ready", "false")?.is_some());
    Ok(())
}

/// #14953 review: `#[cfg(any())]` removes an element, so the syntax
/// differs while the returned value does not.
#[test]
fn an_attribute_inside_the_constant_is_refused() -> Result<(), String> {
    for (ty, old_tail, new_tail) in [
        ("Vec<i32>", "vec![]", "vec![#[cfg(any())] 1]"),
        ("Vec<i32>", "vec![#[cfg(any())] 1]", "vec![]"),
        (
            "Vec<Vec<i32>>",
            "vec![vec![]]",
            "vec![vec![#[cfg(any())] 1]]",
        ),
        ("[i32; 1]", "[1]", "[1, #[cfg(any())] 2]"),
    ] {
        let old = format!("pub fn items() -> {ty} {{\n    {old_tail}\n}}\n");
        let new = format!("pub fn items() -> {ty} {{\n    {new_tail}\n}}\n");
        assert_eq!(
            read(&old, &new, "items", new_tail)?,
            None,
            "{old_tail} -> {new_tail}"
        );
    }
    // Control: the same edit without the attribute is read.
    let old = "pub fn items() -> Vec<i32> {\n    vec![]\n}\n";
    let new = "pub fn items() -> Vec<i32> {\n    vec![1]\n}\n";
    assert!(read(old, new, "items", "vec![1]")?.is_some());
    Ok(())
}

/// A `vec![..]` inside a standard assertion is not a binding site.
#[test]
fn a_vec_inside_a_standard_assertion_is_not_a_rebinding() -> Result<(), String> {
    let test = "#[test]\nfn pins() {\n    assert_eq!(items(), vec![]);\n}\n";
    let old = format!("pub fn items() -> Vec<i32> {{\n    vec![1, 2]\n}}\n{test}");
    let new = format!("pub fn items() -> Vec<i32> {{\n    vec![]\n}}\n{test}");
    assert!(read(&old, &new, "items", "vec![]")?.is_some());
    // An unknown wrapper's arguments may still define `vec`.
    let test = "#[test]\nfn pins() {\n    wrap!(vec![]);\n}\n";
    let old = format!("pub fn items() -> Vec<i32> {{\n    vec![1, 2]\n}}\n{test}");
    let new = format!("pub fn items() -> Vec<i32> {{\n    vec![]\n}}\n{test}");
    assert_eq!(read(&old, &new, "items", "vec![]")?, None);
    Ok(())
}

/// Review F2: the unchanged `pub fn ready() -> bool {` line pairs with
/// the other module's (or impl's) function when a diff swaps them, so
/// the base-side item must have the same enclosing items.
#[test]
fn a_swapped_function_of_another_scope_is_refused() -> Result<(), String> {
    let module = |name: &str, value: &str| {
        format!("pub mod {name} {{\n    pub fn ready() -> bool {{\n        {value}\n    }}\n}}\n")
    };
    let old = format!("{}\n{}", module("a", "true"), module("b", "false"));
    let new = format!("{}\n{}", module("b", "false"), module("a", "true"));
    let lines: Vec<&str> = new.lines().collect();
    // Premise: the changed tails sit under unchanged headers.
    assert_eq!(lines.get(1), Some(&"    pub fn ready() -> bool {"));
    for tail in ["false", "true"] {
        assert_eq!(read(&old, &new, "ready", tail)?, None, "swap_mods {tail}");
    }
    let imp = |name: &str, value: &str| {
        format!("impl {name} {{\n    pub fn ready() -> bool {{\n        {value}\n    }}\n}}\n")
    };
    let types = "pub struct A;\npub struct B;\n";
    let old = format!("{types}{}\n{}", imp("A", "true"), imp("B", "false"));
    let new = format!("{types}{}\n{}", imp("B", "false"), imp("A", "true"));
    for tail in ["false", "true"] {
        assert_eq!(read(&old, &new, "ready", tail)?, None, "swap_impls {tail}");
    }
    // Positive control: the same impl changes in place.
    let old = format!("{types}{}", imp("A", "true"));
    let new = format!("{types}{}", imp("A", "false"));
    assert!(read(&old, &new, "ready", "false")?.is_some());
    Ok(())
}

/// Review F2: a `cfg`-gated function, or one with a same-named twin, may
/// not be the function a test runs.
#[test]
fn a_cfg_gated_or_twinned_function_is_refused() -> Result<(), String> {
    let twin = |gate_a: &str, a: &str, gate_b: &str, b: &str| {
        format!(
            "#[cfg({gate_a})]\npub fn ready() -> bool {{\n    {a}\n}}\n\n#[cfg({gate_b})]\npub fn ready() -> bool {{\n    {b}\n}}\n"
        )
    };
    // cfg_dup2: the non-test twin changes; tests run the other.
    let old = twin("not(test)", "true", "test", "false");
    let new = twin("not(test)", "false", "test", "false");
    assert_eq!(read(&old, &new, "ready", "false")?, None);
    // cfg_never2: the never-compiled twin changes.
    let old = twin("any()", "true", "not(any())", "false");
    let new = twin("any()", "false", "not(any())", "false");
    assert_eq!(read(&old, &new, "ready", "false")?, None);
    // cfg_swap: the gates swap between the twins.
    let old = twin("any()", "false", "not(any())", "true");
    let new = twin("not(any())", "true", "any()", "false");
    assert_eq!(read(&old, &new, "ready", "false")?, None);
    // A gated module.
    let old =
        "#[cfg(feature = \"x\")]\nmod m {\n    pub fn ready() -> bool {\n        true\n    }\n}\n";
    let new =
        "#[cfg(feature = \"x\")]\nmod m {\n    pub fn ready() -> bool {\n        false\n    }\n}\n";
    assert_eq!(read(old, new, "ready", "false")?, None);
    // A file-level inner gate.
    let old = "#![cfg(unix)]\npub fn ready() -> bool {\n    true\n}\n";
    let new = "#![cfg(unix)]\npub fn ready() -> bool {\n    false\n}\n";
    assert_eq!(read(old, new, "ready", "false")?, None);
    Ok(())
}

/// Review N1: a gate or `#[path]` swap on the parent's `mod`
/// declaration lives in another file.
#[test]
fn a_gate_or_retarget_on_the_parent_declaration_is_refused() -> Result<(), String> {
    let old = "pub fn ready() -> bool {\n    true\n}\n";
    let new = "pub fn ready() -> bool {\n    false\n}\n";
    let read_real = |others: &[(&str, &str, &str)]| {
        read_in(
            ("src/real.rs", old, new),
            others,
            "ready",
            "false",
            ProbeFamily::ReturnValue,
            false,
        )
    };
    // Premise: an ungated parent declaration is admitted.
    let lib = "mod real;\npub use real::ready;\n";
    assert!(read_real(&[("src/lib.rs", lib, lib)])?.is_some());
    // cfg_mod_twin.
    let twin = "#[cfg(not(test))]\nmod real;\n#[cfg(not(test))]\npub use real::ready;\n\n#[cfg(test)]\nmod fake;\n#[cfg(test)]\npub use fake::ready;\n";
    assert_eq!(
        read_real(&[("src/lib.rs", twin, twin), ("src/fake.rs", new, new)])?,
        None
    );
    // path_swap: the parent swaps `#[path]` targets, the files swap tails.
    let old_lib = "#[path = \"x.rs\"]\npub mod a;\n#[path = \"y.rs\"]\npub mod b;\n";
    let new_lib = "#[path = \"y.rs\"]\npub mod a;\n#[path = \"x.rs\"]\npub mod b;\n";
    assert_eq!(
        read_in(
            ("src/x.rs", old, new),
            &[("src/lib.rs", old_lib, new_lib), ("src/y.rs", new, old)],
            "ready",
            "false",
            ProbeFamily::ReturnValue,
            false,
        )?,
        None
    );
    Ok(())
}

fn changed(diff: &str) -> Result<Vec<ChangedFile>, String> {
    let files = crate::analysis::diff::parse_unified_diff(diff);
    if files.is_empty() {
        return Err("fixture premise: diff did not parse".into());
    }
    Ok(files)
}

/// Review F1: a binding the diff removed from another file (a deleted
/// `#[macro_use]` module, a removed `#[macro_use] extern crate`) is
/// only on the base side, which the new-side index never sees.
#[test]
fn a_base_side_rebinding_in_another_file_is_seen() -> Result<(), String> {
    let new_lib = "pub mod a;\n";
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), new_lib)?;
    let mut index = RustIndex::default();
    index.insert_file(PathBuf::from("src/lib.rs"), facts, true);
    // old_macro_use3: `#[macro_use] mod macros;` removed and the module
    // file deleted.
    let files = changed(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,1 @@\n-#[macro_use]\n-mod macros;\n pub mod a;\n\
             --- a/src/macros.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-macro_rules! vec {\n-    ($($x:expr),*) => { ::std::vec::Vec::new() };\n-}\n",
    )?;
    assert!(base_side_may_rebind_trusted_macros(&files, &index));
    // The diff parser registers no section for a deleted file, so the
    // removed parent declaration above is what carries that binding: a
    // `macro_rules!` in a deleted module reaches other files only through
    // a removed `#[macro_use]`, `use` or `extern crate` line.
    // old_extern3: `#[macro_use] extern crate helper;` removed.
    let files = changed(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,1 @@\n-#[macro_use]\n-extern crate helper;\n pub mod a;\n",
    )?;
    assert!(base_side_may_rebind_trusted_macros(&files, &index));
    // A removed `use helper::vec;` import.
    let files = changed(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,1 @@\n-use helper::vec;\n pub mod a;\n",
    )?;
    assert!(base_side_may_rebind_trusted_macros(&files, &index));
    // A removed assertion import can also substitute the old observer.
    for (import, rebound) in [
        ("use observer::assert_eq;", true),
        ("use observer::{check as assert_eq};", true),
        ("use observer::*;", true),
        ("use observer::check as unrelated;", false),
    ] {
        let files = changed(&format!(
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,1 @@\n-{import}\n pub mod a;\n"
        ))?;
        if base_side_may_rebind_trusted_macros(&files, &index) != rebound {
            return Err(format!("unexpected base assertion identity for {import}"));
        }
    }
    // Control: an unrelated removed line rebinds nothing.
    let files = changed(
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,1 @@\n-pub fn gone() {}\n pub mod a;\n",
    )?;
    assert!(!base_side_may_rebind_trusted_macros(&files, &index));
    // A non-Rust file is not read.
    let files = changed(
        "--- a/Cargo.toml\n+++ b/Cargo.toml\n@@ -1,2 +1,1 @@\n-helper = { path = \"helper\" }\n [package]\n",
    )?;
    assert!(!base_side_may_rebind_trusted_macros(&files, &index));
    Ok(())
}

/// The reader refuses a `vec!` tail when the diff-wide answer is yes,
/// but still admits a `bool` tail.
#[test]
fn a_base_side_rebinding_refuses_only_vec_tails() -> Result<(), String> {
    let old = "pub fn items() -> Vec<i32> {\n    vec![1, 2]\n}\n";
    let new = "pub fn items() -> Vec<i32> {\n    vec![]\n}\n";
    assert!(read_with(old, new, "items", "vec![]", ProbeFamily::ReturnValue, false)?.is_some());
    assert_eq!(
        read_with(old, new, "items", "vec![]", ProbeFamily::ReturnValue, true)?,
        None
    );
    let old = "pub fn ready() -> bool {\n    true\n}\n";
    let new = "pub fn ready() -> bool {\n    false\n}\n";
    assert!(read_with(old, new, "ready", "false", ProbeFamily::ReturnValue, true)?.is_some());
    Ok(())
}

#[test]
fn only_a_return_value_probe_on_the_tail_line_is_read() -> Result<(), String> {
    let old = "pub fn ready() -> bool {\n    true\n}\n";
    let new = "pub fn ready() -> bool {\n    false\n}\n";
    assert_eq!(
        read_family(old, new, "ready", "false", ProbeFamily::Predicate)?,
        None
    );
    Ok(())
}

#[test]
fn an_equal_value_respelling_is_recognized() {
    for (old, new) in [
        ("65", "0x41"),
        ("-128", "-0x80"),
        ("0", "-0"),
        ("1_000", "1000"),
        ("\"A\"", "\"\\x41\""),
        ("\"A\"", "r#\"A\"#"),
        ("'A'", "'\\u{41}'"),
        ("b'A'", "b'\\x41'"),
        ("1.0", "1e0"),
        ("0.5f32", "5e-1f32"),
        ("0.0", "0e5"),
        ("1.", "10e-1"),
        ("2E+3", "2000.0"),
        ("[1, 2]", "[0x1, 0b10]"),
        ("true", "!false"),
    ] {
        assert!(is_equal_constant_respelling(old, new), "{old} -> {new}");
    }
}

#[test]
fn a_changed_or_unfoldable_respelling_is_not_recognized() {
    for (old, new) in [
        // Same text is not an edit.
        ("65", "65"),
        // A different value.
        ("65", "66"),
        ("\"A\"", "\"B\""),
        ("1.0", "1.5"),
        // Values that round alike in f64 but differ at a wider type.
        ("9007199254740992.0f128", "9007199254740993.0f128"),
        ("9007199254740992.0", "9007199254740993.0"),
        ("0.1", "0.10000000000000000555"),
        ("0.0", "-0.0"),
        ("[1, 2]", "[1, 2, 3]"),
        // A suffix added, removed or changed can change the inferred type.
        ("1", "1i8"),
        ("1u8", "1i8"),
        ("1.0", "1.0f32"),
        // A different literal kind is a different type.
        ("b'A'", "65"),
        ("'A'", "\"A\""),
        // `vec!` may be rebound; names and calls are not constants.
        ("vec![1]", "vec![0x1]"),
        ("LIMIT", "0x41"),
        ("f(65)", "f(0x41)"),
        // An attribute can remove what the syntax shows.
        ("[1, 2]", "[1, #[cfg(any())] 2]"),
        // A minus sign on anything but a literal can overflow the
        // literal's type: `-(-128i8)` panics where `128i8` wraps.
        ("128i8", "-(-128i8)"),
        ("-(-128i8)", "128i8"),
        ("1", "--1"),
        ("-1", "-(1)"),
    ] {
        assert!(!is_equal_constant_respelling(old, new), "{old} -> {new}");
    }
}

#[test]
fn a_float_tail_is_still_not_an_admitted_constant_change() -> Result<(), String> {
    // #14938 folds floats for equality only; #14852 keeps refusing them.
    let old = Const::Float {
        digits: "1".into(),
        exponent: 0,
    };
    let list = Const::List {
        vec: false,
        elements: vec![old.clone()],
    };
    assert!(old.holds_float());
    assert!(list.holds_float());
    assert!(!Const::Int(1).holds_float());
    // The admission itself refuses distinct float tails, including a
    // float list whose length changed, which `distinct` alone would admit.
    for (old_tail, new_tail) in [("1.0", "2.0"), ("[1.0]", "[1.0, 2.0]")] {
        let old = format!("pub fn ratio() -> f64 {{\n    {old_tail}\n}}\n");
        let new = format!("pub fn ratio() -> f64 {{\n    {new_tail}\n}}\n");
        assert_eq!(read(&old, &new, "ratio", new_tail)?, None, "{new_tail}");
    }
    Ok(())
}

/// The #14936 reading for the removed-only `return_value` probe on the
/// deleted base line `deleted` of owner `owner`, with the diff
/// `old` → `new`.
fn read_deleted_guard(
    old: &str,
    new: &str,
    owner: &str,
    deleted: &str,
) -> Result<Option<DeletedGuardReturn>, String> {
    let path = "src/lib.rs";
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new(path), new)?;
    let changed_file = crate::analysis::diff::parse_unified_diff(&unified_diff_at(path, old, new))
        .into_iter()
        .next()
        .ok_or("fixture premise: diff did not parse")?;
    let removed = changed_file
        .removed_lines
        .iter()
        .find(|line| line.text.trim() == deleted)
        .ok_or("fixture premise: deleted line is not a removed line")?;
    let line = removed.new_side_line;
    let function = facts
        .functions
        .iter()
        .find(|function| {
            function.name == owner && (function.start_line..=function.end_line).contains(&line)
        })
        .cloned()
        .ok_or("fixture premise: owner not indexed")?;
    let mut index = RustIndex::default();
    index.insert_file(PathBuf::from(path), facts, true);
    let modules = ModuleDeclarations::read(
        std::iter::once((Path::new(path), new)),
        std::iter::once((
            &changed_file,
            find_file_facts(&index, Path::new(path)).map(|facts| facts.data().source.as_ref()),
        )),
    );
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:src_lib_rs:guard".into()),
        location: SourceLocation::new(path, line, 5),
        owner: Some(function.id.clone()),
        family: ProbeFamily::ReturnValue,
        delta: DeltaKind::Value,
        before: Some(deleted.into()),
        after: None,
        expression: deleted.into(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    Ok(
        deleted_guard_return(&probe, &function, &changed_file, &index, &modules, false)
            .filter(DeletedGuardReturn::established_agreement),
    )
}

#[test]
fn deleted_guard_pin_requires_taken_argument_and_distinct_assertion_outcomes() -> Result<(), String>
{
    let guard = DeletedGuardReturn {
        tail: "vec![9]".to_string(),
        before_value: Const::List {
            vec: true,
            elements: vec![],
        },
        after_value: Const::List {
            vec: true,
            elements: vec![Const::Int(9)],
        },
        taken_argument: Some(0),
        return_type: "Vec<u32>".to_string(),
        trusted_source: true,
    };
    for (text, expected) in [
        ("assert_eq!(pick(0), Vec::<u32>::new());", true),
        ("assert_eq!(vec![9], pick(0));", true),
        ("assert_eq!(pick(1), Vec::<u32>::new());", false),
        ("assert_ne!(pick(0), vec![2]);", false),
        ("assert_eq!(pick(0), pick(0));", false),
        ("assert_eq!(pick(0), vec![2]);", false),
        ("assert_eq!(pick(0), Vec::<u32>::from([2]));", false),
        ("assert_eq!(other(0), Vec::<u32>::new());", false),
        ("assert_eq!(vec![9], vec![9], \"{:?}\", pick(0));", false),
    ] {
        let got = guard.compared_call("pick", text).is_some();
        if got != expected {
            return Err(format!(
                "{text}: expected a guard pin {expected}, got {got}"
            ));
        }
    }
    Ok(())
}

#[test]
fn deleted_guard_pin_combines_only_compatible_straight_comparisons() -> Result<(), String> {
    let guard = DeletedGuardReturn {
        tail: "vec![9]".to_string(),
        before_value: Const::List {
            vec: true,
            elements: vec![],
        },
        after_value: Const::List {
            vec: true,
            elements: vec![Const::Int(9)],
        },
        taken_argument: Some(0),
        return_type: "Vec<u32>".to_string(),
        trusted_source: true,
    };
    let baseline = "assert_eq!(pick(0), Vec::<u32>::new());";
    let alternate = "assert_eq!(pick(0), vec![9]);";
    for (body, count, result) in [
        (format!("{baseline} {baseline}"), 2, true),
        (format!("{baseline} {alternate}"), 2, false),
        (
            format!("{baseline} assert_eq!(pick(0), vec![2]);"),
            2,
            false,
        ),
        (format!("return; {baseline}"), 1, false),
        (format!("if false {{ {baseline} }}"), 1, false),
        (
            "assert_eq!(pick(0), Vec::<u32>::new()).extra();".to_string(),
            1,
            false,
        ),
    ] {
        let code = format!("fn test() {{ {body} }}");
        if guard.straight_comparisons("pick", &code, count, true) != result {
            return Err(format!("unexpected whole-test result for {code}"));
        }
    }
    Ok(())
}

#[test]
fn deleted_guard_prelude_names_are_resolved_in_the_whole_owner_module() -> Result<(), String> {
    let owner = "pub fn pick(x: u32) -> Vec<u8> { vec![9] }";
    for (prefix, trusted) in [
        ("", true),
        (
            "struct Unrelated; fn other() {} mod sibling { pub struct Other; }",
            true,
        ),
        ("use std::fmt::Debug;", true),
        (
            "#[cfg(test)] mod tests { use super::*; #[test] fn run() { assert_eq!(pick(0), vec![9]); } }",
            true,
        ),
        ("use inject::emit_vec as test; #[test] fn seed() {}", false),
        (
            "use inject::{emit_vec as r#test}; #[test] fn seed() {}",
            false,
        ),
        ("use inject::test; #[test] fn seed() {}", false),
        ("mod inner { use inject::*; #[test] fn seed() {} }", false),
        (
            "use inject::emit_vec as test; mod inner { use super::*; #[test] fn seed() {} }",
            false,
        ),
        (
            "mod inner { use inject::emit_vec as test; } #[test] fn seed() {}",
            true,
        ),
        ("use std::vec::Vec;", true),
        (
            "mod std { pub mod vec { pub struct Vec; } } use std::vec::Vec;",
            false,
        ),
        ("struct Vec<T>(T);", false),
        ("type Vec<T> = pretend::Container<T>;", false),
        ("use pretend::Container as Vec;", false),
        ("use pretend::*;", false),
        ("mod removed; use removed::Container as Vec;", false),
        ("mod external;", false),
        (
            "mod sibling { #[macro_export] macro_rules! vec { () => {} } }",
            false,
        ),
        ("include!(\"bindings.rs\");", false),
    ] {
        let source = format!("{prefix}\n{owner}");
        if guard_prelude_identity(&source, 2, "pick") != trusted {
            return Err(format!("unexpected guard prelude binding for {prefix:?}"));
        }
    }
    Ok(())
}

const GUARD: &str = "if x == 0 { return Vec::new(); }";

#[test]
fn deleted_guard_agreement_refuses_a_removed_nominal_empty_constructor() -> Result<(), String> {
    let new = "pub fn pick(x: u32) -> Vec<u8> {\n    vec![]\n}\n";
    let old = format!(
        "pub fn pick(x: u32) -> Vec<u8> {{\n    {GUARD}\n    Vec::new()\n}}\nstruct Vec<T>(std::vec::Vec<T>);\nimpl Vec<u8> {{ fn new() -> Self {{ Self(vec![9]) }} }}\n"
    );
    if read_deleted_guard(&old, new, "pick", GUARD)?.is_some() {
        return Err(
            "the removed constructor returned [9], not the candidate's empty vector".into(),
        );
    }
    Ok(())
}

#[test]
fn deleted_guard_returning_the_remaining_tail_value_agrees() -> Result<(), String> {
    // #14936: `pick(0)` returns an empty vector on both sides.
    let old = format!("pub fn pick(x: u32) -> Vec<u32> {{\n    {GUARD}\n    vec![]\n}}\n");
    let new = "pub fn pick(x: u32) -> Vec<u32> {\n    vec![]\n}\n";
    let agreement =
        read_deleted_guard(&old, new, "pick", GUARD)?.ok_or("same-value guard refused")?;
    assert_eq!(agreement.tail, "vec![]");
    assert!(agreement.summary().contains("deleted_guard_same_value"));
    // The tail the diff also changed (the fixture's `vec![9]` -> `vec![]`)
    // is read on the candidate side, where the guard's inputs now go.
    let old = format!("pub fn pick(x: u32) -> Vec<u32> {{\n    {GUARD}\n    vec![9]\n}}\n");
    assert!(read_deleted_guard(&old, new, "pick", GUARD)?.is_some());
    // Either spelling of the empty value on either side.
    let old =
        "pub fn pick(x: u32) -> Vec<u32> {\n    if x == 0 { return vec![]; }\n    Vec::new()\n}\n";
    let new = "pub fn pick(x: u32) -> Vec<u32> {\n    Vec::new()\n}\n";
    assert!(read_deleted_guard(old, new, "pick", "if x == 0 { return vec![]; }")?.is_some());
    let old = "pub fn flag(x: u32) -> bool {\n    if x == 0 { return !true; }\n    false\n}\n";
    let new = "pub fn flag(x: u32) -> bool {\n    false\n}\n";
    assert!(read_deleted_guard(old, new, "flag", "if x == 0 { return !true; }")?.is_some());
    Ok(())
}

#[test]
fn deleted_guard_whose_value_differs_or_is_unread_keeps_today() -> Result<(), String> {
    let new_nine = "pub fn pick(x: u32) -> Vec<u32> {\n    vec![9]\n}\n";
    // A remaining tail that differs: the guard's inputs now see `[9]`.
    let old = format!("pub fn pick(x: u32) -> Vec<u32> {{\n    {GUARD}\n    vec![9]\n}}\n");
    assert_eq!(read_deleted_guard(&old, new_nine, "pick", GUARD)?, None);
    // A tail that names a parameter can differ on the guard's inputs.
    let old = "pub fn pick(x: u32) -> u32 {\n    if x == 0 { return 0; }\n    x\n}\n";
    let new = "pub fn pick(x: u32) -> u32 {\n    x\n}\n";
    assert_eq!(
        read_deleted_guard(old, new, "pick", "if x == 0 { return 0; }")?,
        None
    );
    // A candidate body with a statement before its tail.
    let old = "pub fn pick(x: u32) -> u32 {\n    if x == 0 { return 0; }\n    if x == 1 { return 1; }\n    0\n}\n";
    let new = "pub fn pick(x: u32) -> u32 {\n    if x == 1 { return 1; }\n    0\n}\n";
    assert_eq!(
        read_deleted_guard(old, new, "pick", "if x == 0 { return 0; }")?,
        None
    );
    // A guard that is not the base body's first statement.
    let old =
        "pub fn pick(x: u32) -> u32 {\n    let _y = x;\n    if x == 0 { return 0; }\n    0\n}\n";
    let new = "pub fn pick(x: u32) -> u32 {\n    let _y = x;\n    0\n}\n";
    assert_eq!(
        read_deleted_guard(old, new, "pick", "if x == 0 { return 0; }")?,
        None
    );
    // A guard with an `else`, or a returned value the folder cannot read.
    let old = "pub fn pick(x: u32) -> u32 {\n    if x == 0 { return 0; } else {}\n    0\n}\n";
    let new = "pub fn pick(x: u32) -> u32 {\n    0\n}\n";
    assert_eq!(
        read_deleted_guard(old, new, "pick", "if x == 0 { return 0; } else {}")?,
        None
    );
    let old = "pub fn pick(x: u32) -> u32 {\n    if x == 0 { return zero(); }\n    0\n}\n";
    assert_eq!(
        read_deleted_guard(old, new, "pick", "if x == 0 { return zero(); }")?,
        None
    );
    Ok(())
}

#[test]
fn a_second_deleted_guard_differing_only_inside_a_string_borrows_no_agreement() -> Result<(), String>
{
    // Both guards are deleted and share one candidate-side line. Only the
    // first returns the tail's value; the second differs only by the
    // whitespace inside its string literal.
    let first = "if x == \"a b\" { return \"a b\"; }";
    let second = "if x == \"a  b\" { return \"a  b\"; }";
    let old = format!(
        "pub fn pick(x: &str) -> &'static str {{\n    {first}\n    {second}\n    \"a b\"\n}}\n"
    );
    let new = "pub fn pick(x: &str) -> &'static str {\n    \"a b\"\n}\n";
    assert!(read_deleted_guard(&old, new, "pick", first)?.is_some());
    assert_eq!(read_deleted_guard(&old, new, "pick", second)?, None);
    Ok(())
}

/// #15274: the whole-body variant tail and the local-enum reading the
/// exact-assertion contradiction fold shares with the changed-tail reading.
#[test]
fn a_whole_body_variant_tail_and_its_local_siblings_are_read() {
    let source = "#[derive(Debug, PartialEq)]\npub enum Lv {\n    Off,\n    Debug,\n    Trace,\n}\npub fn maxf() -> Lv {\n    Lv::Debug\n}\n";
    assert_eq!(
        whole_body_unit_variant_tail("pub fn maxf() -> Lv {\n    Lv::Debug\n}\n"),
        Some(("Lv".to_string(), "Debug".to_string()))
    );
    assert_eq!(
        whole_body_unit_variant_tail("pub fn maxf() -> Lv {\n    let x = 1;\n    Lv::Debug\n}\n"),
        None
    );
    assert_eq!(
        whole_body_unit_variant_tail("pub fn maxf() -> u8 {\n    7\n}\n"),
        None
    );
    assert!(distinct_local_unit_variants(source, "Lv", "Debug", "Off"));
    assert!(!distinct_local_unit_variants(
        source, "Lv", "Debug", "Debug"
    ));
    assert!(!distinct_local_unit_variants(
        source, "Lv", "Debug", "Missing"
    ));
    let hand_eq = "#[derive(Debug)]\npub enum Lv {\n    Off,\n    Debug,\n}\nimpl PartialEq for Lv {\n    fn eq(&self, _: &Lv) -> bool {\n        true\n    }\n}\n";
    assert!(!distinct_local_unit_variants(hand_eq, "Lv", "Debug", "Off"));
}
