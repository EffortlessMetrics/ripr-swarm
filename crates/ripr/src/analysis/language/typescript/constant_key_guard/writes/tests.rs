#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{ConstantKey, Writes, test_may_run_key};
use crate::analysis::language::typescript::{extract_owners, extract_tests};
use std::path::Path;

/// The key of `codes` whose line holds `text`.
fn key_at(source: &str, text: &str) -> Result<ConstantKey, String> {
    let file = Path::new("e.ts");
    let owners = extract_owners(file, source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "codes")
        .ok_or("the constant is an owner")?;
    let line = source
        .lines()
        .position(|line| line.contains(text))
        .ok_or("no changed line")?;
    ConstantKey::read(owner, file, source, line + 1).ok_or_else(|| format!("no path in {source}"))
}

#[test]
fn a_changed_method_rules_out_the_keys_it_cannot_write() -> Result<(), String> {
    let keys = |keys: &[&str]| Writes::Keys(keys.iter().map(ToString::to_string).collect());
    for (value, writes) in [
        ("A() { this.B = 500 }", keys(&["B"])),
        ("A: () => { codes.B = 500 }", keys(&["B"])),
        ("A() { this.B += this.C + 500 }", keys(&["B"])),
        ("A() { this.B.x = 500; this.C++ }", keys(&["B", "x", "C"])),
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
        let found = key_at(&source, "500")?;
        assert!(found.path.only_other_keys("codes.B", &["codes"]), "{value}");
        assert_eq!(found.writes, [("A".to_string(), writes)], "{value}");
    }
    Ok(())
}

#[test]
fn a_written_key_counts_only_where_the_changed_one_may_run() -> Result<(), String> {
    let source = "export const codes = {\n  A() { this.B = 500 },\n  B: 1,\n  C: 7\n}\n";
    let left_alone = |observed: &str, runs: bool| -> Result<bool, String> {
        Ok(key_at(source, "500")?.only_other_keys(observed, &["codes"], &|key| runs && key == "A"))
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
        ("", "run({ ...codes }); expect(codes.B).toBe(1);", true),
        (
            "",
            "expect(m.codes).toBeDefined(); expect(codes.B).toBe(1);",
            false,
        ),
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
fn an_inner_method_writes_the_keys_of_its_own_object() -> Result<(), String> {
    for target in ["this.B", "codes.x.B"] {
        let source = format!(
            "export const codes = {{\n  x: {{\n    A() {{ {target} = 500 }},\n    B: 1,\n    C: 2\n  }},\n  y: 3\n}}\n"
        );
        let key = key_at(&source, "500")?;
        assert!(
            !key.only_other_keys("codes.x.B", &["codes"], &|_| true),
            "{target}"
        );
        assert!(
            key.only_other_keys("codes.x.C", &["codes"], &|_| true),
            "{target}"
        );
    }
    Ok(())
}
