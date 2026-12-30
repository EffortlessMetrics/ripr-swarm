#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Which names are parameters of a function inside the owner (#23009).

use super::reads_inner_parameter;
use std::path::Path;

/// Asks about the `n` of the `n > 0` in `source`.
fn inner(source: &str) -> bool {
    let offset = source.find("n > 0");
    assert!(offset.is_some(), "{source}");
    reads_inner_parameter(Path::new("src/m.ts"), source, "n", offset.unwrap_or(0))
}

#[test]
fn a_parameter_of_a_function_inside_the_owner_is_found() {
    for source in [
        "export function make(w: number) {\n  function up(n: number) { return n > 0; }\n  return { up };\n}",
        "export function make() {\n  const up = (n: number) => n > 0;\n  return { up };\n}",
        "export function make() {\n  return { up(n: number) { return n > 0; } };\n}",
        "export function make() {\n  return { up: ({ n }: P) => n > 0 };\n}",
        "export function make() {\n  return { up: (...n: number[]) => n > 0 };\n}",
        "export const make = (w: number) => (n: number) => n > 0;",
        // The inner parameter hides the owner's own.
        "export function make(n: number) {\n  return (n: number) => n > 0;\n}",
        // The comparison sits in a callback that reads the inner parameter.
        "export function make() {\n  return (n: number) => run(() => n > 0);\n}",
        "export function make() {\n  return (first: string, n?: number) => n > 0;\n}",
        "export function make() {\n  return { up: ({ of: n = 1 }: P) => n > 0 };\n}",
        "export function make() {\n  return { up: ([, n]: P) => n > 0 };\n}",
        "export function make() {\n  return { up: (/* count */ n /* kept */: number) => n > 0 };\n}",
        "export function make() {\n  return { up: async n => n > 0 };\n}",
        // A method is no statement by itself.
        "make(w: number) {\n  return (n: number) => n > 0;\n}",
    ] {
        assert!(inner(source), "{source}");
    }
}

#[test]
fn any_other_name_keeps_its_reading() {
    for source in [
        "export function make(n: number) { return n > 0; }",
        "export const make = (n: number) => n > 0;",
        // The owner's parameter, read by an inner function.
        "export function make(n: number) {\n  return () => n > 0;\n}",
        // An element may come from an argument of the owner.
        "export function make(all: number[]) {\n  return all.filter((n) => n > 0);\n}",
        "export function make(all: number[]) {\n  return all.filter(function (n) { return n > 0; });\n}",
        // The parameter of a function beside the comparison.
        "export function make(w: number) {\n  const up = (n: number) => n;\n  return n > 0;\n}",
        "make(n: number) { return n > 0; }",
        // Not readable.
        "export function make( { return (n) => n > 0; }",
    ] {
        assert!(!inner(source), "{source}");
    }
}
