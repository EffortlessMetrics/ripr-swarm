use super::{
    ConstantKeyPath, Level, Writes, constant_object, member, read_levels, test_may_run_key,
};
use crate::analysis::language::typescript::{extract_tests, source_type_for};
use std::path::Path;

/// The path to the line that holds `500` in the constant `codes`.
fn path(source: &str) -> Result<ConstantKeyPath, String> {
    let allocator = oxc_allocator::Allocator::default();
    let parsed =
        oxc_parser::Parser::new(&allocator, source, source_type_for(Path::new("e.ts"))).parse();
    let object = constant_object(&parsed.program.body, "codes").ok_or("no constant object")?;
    let at = source.find("500").ok_or("no changed value")?;
    let start = source[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let end = source[at..].find('\n').map_or(source.len(), |len| at + len);
    let mut levels = Vec::new();
    read_levels(object, start..end, "codes", &mut levels);
    Ok(ConstantKeyPath { levels })
}

const FLAT: &str = "export const codes = {\n  A: 500,\n  B: 1,\n  'c-d': /x/\n} as const\n";
const NESTED: &str = "const codes = Object.freeze({\n  x: {\n    A: 500,\n    B: 1\n  },\n  y: { A: 2 }\n})\nexport { codes }\n";

#[test]
fn the_path_holds_one_level_for_each_object_around_the_line() -> Result<(), String> {
    let level = |changed: &str, others: &[&str]| Level {
        changed: changed.to_string(),
        others: others.iter().map(ToString::to_string).collect(),
        writes: Writes::Nothing,
    };
    assert_eq!(path(FLAT)?.levels, [level("A", &["B", "c-d"])]);
    assert_eq!(
        path(NESTED)?.levels,
        [level("x", &["y"]), level("A", &["B"])]
    );
    Ok(())
}

#[test]
fn a_read_of_another_key_leaves_the_change_out() -> Result<(), String> {
    for (source, observed) in [
        (FLAT, "codes.B"),
        (FLAT, "codes['B']"),
        (FLAT, "codes?.[\"c-d\"]"),
        (FLAT, "codes!.B.length"),
        (FLAT, " e.codes.B "),
        (FLAT, "codes.toString()"),
        (NESTED, "codes.x.B"),
        (NESTED, "codes.y"),
        (NESTED, "codes.y.A"),
    ] {
        assert!(
            path(source)?.only_other_keys(observed, &["codes"], &|_| true),
            "{observed}"
        );
    }
    Ok(())
}

#[test]
fn a_read_that_can_see_the_change_keeps_its_credit() -> Result<(), String> {
    for (source, observed) in [
        (FLAT, "codes"),
        (FLAT, "codes.A"),
        (FLAT, "codes['A']"),
        (FLAT, "codes[key]"),
        (FLAT, "codes.B + codes.A"),
        (FLAT, "codes.B + A"),
        (FLAT, "codes.B + get()"),
        (FLAT, "find(codes.B)"),
        (FLAT, "codes.B.valueOf()"),
        (FLAT, "sum(codes)"),
        (FLAT, "codes.missing"),
        (FLAT, "other.B"),
        (FLAT, "'codes.B'"),
        (NESTED, "codes.x"),
        (NESTED, "codes.x.A"),
        (NESTED, "codes.x.A.B"),
    ] {
        assert!(
            !path(source)?.only_other_keys(observed, &["codes"], &|_| true),
            "{observed}"
        );
    }
    Ok(())
}

#[test]
fn a_key_that_can_answer_with_the_changed_value_is_no_other_key() -> Result<(), String> {
    for value in [
        "f() { return this.A }",
        "f: () => codes.A",
        "get f() { return this.A }",
        "f: function () { return 1 }",
        "f: class { static a = 1 }",
        "f: read(codes)",
        "f: next++",
        "f: (next += 1)",
        "['f']: 1",
        "...rest",
        "A: 1",
    ] {
        let source = format!("export const codes = {{\n  A: 500,\n  {value}\n}}\n");
        let others = path(&source)?
            .levels
            .into_iter()
            .flat_map(|level| level.others);
        assert_eq!(others.count(), 0, "{value}");
    }
    Ok(())
}

#[test]
fn a_changed_method_rules_out_the_keys_it_cannot_write() -> Result<(), String> {
    let keys = |keys: &[&str]| Writes::Keys(keys.iter().map(ToString::to_string).collect());
    for (value, writes) in [
        ("A() { this.B = 500 }", keys(&["B"])),
        ("A: () => { codes.B = 500 }", keys(&["B"])),
        ("A() { this.B += this.C + 500 }", keys(&["B"])),
        ("A() { this.B.x = 500; this.C++ }", keys(&["B", "C"])),
        ("A: () => reset(codes, 500)", Writes::Unknown),
        ("A() { this.list.push(500) }", Writes::Unknown),
        ("A() { [this.B] = [500] }", Writes::Unknown),
        ("A() { this[key] = 500 }", Writes::Unknown),
        ("A: () => { shared.total = 500 }", Writes::Unknown),
        ("A: () => next++ + 500", Writes::Unknown),
        ("A: (n: number) => n + 500", Writes::Nothing),
        ("A() { return this.C + 500 }", Writes::Nothing),
    ] {
        let source = format!("export const codes = {{\n  {value},\n  B: 1\n}}\n");
        let found = path(&source)?.levels.pop().ok_or("one level")?;
        assert_eq!(found.others, ["B"], "{value}");
        assert_eq!(found.writes, writes, "{value}");
    }
    Ok(())
}

#[test]
fn a_written_key_counts_only_where_the_changed_one_may_run() -> Result<(), String> {
    let source = "export const codes = {\n  A() { this.B = 500 },\n  B: 1,\n  C: 7\n}\n";
    let left_alone = |observed: &str, runs: bool| -> Result<bool, String> {
        Ok(path(source)?.only_other_keys(observed, &["codes"], &|key| runs && key == "A"))
    };
    assert!(!left_alone("codes.B", true)?);
    assert!(left_alone("codes.B", false)?);
    assert!(left_alone("codes.C", true)?);
    Ok(())
}

#[test]
fn a_test_may_run_a_key_it_spells_or_hands_on() -> Result<(), String> {
    let head = "import { it, expect, beforeEach } from 'vitest';\nimport { codes } from './m';\nimport { helper } from './h';\n";
    let read = "expect(codes.B).toBe(1);";
    for (around, body, runs) in [
        ("", "codes.A(); expect(codes.B).toBe(1);", true),
        ("", "codes['A'](); expect(codes.B).toBe(1);", true),
        ("", "codes[key](); expect(codes.B).toBe(1);", true),
        ("", "run(codes); expect(codes.B).toBe(1);", true),
        ("", "helper(); expect(codes.B).toBe(1);", true),
        ("beforeEach(() => codes.A());\n", read, true),
        ("const go = () => codes.A();\n", read, true),
        ("", read, false),
        ("", "expect(codes['B']).toBe(1);", false),
        // Another test calls it.
        ("it('a', () => { codes.A(); });\n", read, false),
    ] {
        let file = format!("{head}{around}it('t', () => {{ {body} }});\n");
        let tests = extract_tests(Path::new("m.test.ts"), &file);
        let test = tests
            .iter()
            .find(|test| test.local_name == "t")
            .ok_or("the test t")?;
        assert_eq!(
            test_may_run_key(test, &["codes"], "A"),
            runs,
            "{around}{body}"
        );
    }
    Ok(())
}

#[test]
fn a_line_with_two_keys_or_a_built_value_has_no_path() -> Result<(), String> {
    assert!(
        path("const codes = {\n  A: 500, B: 1,\n  C: 2\n}\n")?
            .levels
            .is_empty()
    );
    assert!(
        path("const codes = {\n  ...{ A: 500 },\n  B: 1\n}\n")?
            .levels
            .is_empty()
    );
    for source in [
        "const codes = make({\n  A: 500,\n  B: 1\n})\n",
        "let codes = {\n  A: 500\n}\n",
        "const codes = [\n  500\n]\n",
    ] {
        assert_eq!(
            path(source),
            Err("no constant object".to_string()),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn a_member_read_is_static() {
    for (text, key) in [(".a.b", "a"), ("?.a", "a"), ("!.a", "a"), (" [ 'a' ]", "a")] {
        assert_eq!(member(text).map(|(key, _)| key), Some(key), "{text}");
    }
    for text in ["", "(1)", "[0]", "[key]", "['a\\'b']", " + b"] {
        assert_eq!(member(text), None, "{text}");
    }
}
