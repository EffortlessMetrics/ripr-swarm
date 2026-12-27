//! Functions assigned to a property of a top-level function as nodes of the
//! entry graph (#20960, micromatch/picomatch `picomatch.makeRe = ...`).

use super::*;

const HELPER: &str =
    "function parse(input) {\n  return input.length;\n}\nparse.fast = (input) => input;\n";

/// The exported names whose code reaches `parse`.
fn entries(module: &str) -> Vec<String> {
    let source = format!("{HELPER}{module}");
    let mut names: Vec<String> = extract_owners(Path::new("lib/match.js"), &source)
        .into_iter()
        .find(|owner| owner.name == "parse")
        .map(|owner| {
            owner
                .module_entries
                .into_iter()
                .filter(|entry| !entry.closure)
                .map(|entry| format!("{}@{}", entry.name, entry.hops))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

const MATCH: &str = "export const match = (glob) => match.makeRe(glob);\n";
const MAKE: &str = "match.makeRe = (glob) => parse(glob);\n";

#[test]
fn a_call_through_an_attached_function_is_followed() {
    assert_eq!(entries(&format!("{MATCH}{MAKE}")), ["match@2"]);
    // A function declaration, a function expression and a longer chain.
    assert_eq!(
        entries(
            "export function match(glob) {\n  return match.makeRe(glob);\n}\nmatch.makeRe = function (glob) {\n  return match.build(glob);\n};\nmatch.build = (glob) => parse(glob);\n"
        ),
        ["match@3"]
    );
    // Another export calls it.
    assert_eq!(
        entries(&format!(
            "const match = (glob) => glob;\n{MAKE}export const run = (glob) => match.makeRe(glob);\n"
        )),
        ["run@2"]
    );
    assert_eq!(
        entries(&format!(
            "function match(glob) {{\n  return match.makeRe(glob);\n}}\n{MAKE}module.exports = match;\n"
        )),
        ["match@2"]
    );
}

#[test]
fn naming_a_property_of_a_function_keeps_its_bare_call() {
    assert_eq!(
        entries("export const run = (glob) => parse.fast(glob) || parse(glob);\n"),
        ["run@1"]
    );
    // Only the property is called.
    assert!(entries("export const run = (glob) => parse.fast(glob);\n").is_empty());
    // The name is handed on as well.
    assert!(
        entries(
            "export const run = (glob, f) => { f(parse); parse.fast(glob); return parse(glob); };\n"
        )
        .is_empty()
    );
}

#[test]
fn a_property_that_may_hold_another_function_is_not_followed() {
    for (label, rest) in [
        ("second write", "match.makeRe = (glob) => glob;\n"),
        ("deleted", "delete match.makeRe;\n"),
        ("compound write", "match.makeRe ||= (glob) => glob;\n"),
        ("computed write", "match[key] = (glob) => glob;\n"),
        ("copied onto", "Object.assign(match, other);\n"),
        ("handed on", "patch(match);\n"),
    ] {
        let module = format!("{MATCH}{MAKE}{rest}");
        assert!(
            entries(&module).is_empty(),
            "{label}: {:?}",
            entries(&module)
        );
    }
    let reassigned = format!(
        "export let match = (glob) => match.makeRe(glob);\n{MAKE}match = (glob) => glob;\n"
    );
    assert!(entries(&reassigned).is_empty());
    // A write inside a function is not a top-level assignment; `setup` keeps
    // the reach its own text already gave it.
    let nested = format!("{MATCH}export function setup() {{\n  {MAKE}}}\n");
    assert_eq!(entries(&nested), ["setup@1"]);
}

#[test]
fn a_caller_that_binds_the_name_itself_is_not_followed() {
    let parameter = format!(
        "const match = (glob) => glob;\n{MAKE}export const run = (match, glob) => match.makeRe(glob);\n"
    );
    assert!(entries(&parameter).is_empty());
    let only_named = format!(
        "const match = (glob) => glob;\n{MAKE}export const run = () => match.makeRe.length;\n"
    );
    assert!(entries(&only_named).is_empty());
}
