//! #23390: a throw check at a limit that an edit makes throw is credited only
//! when it would refuse whatever the code after the guard can throw.

use super::*;

/// The class of `if (n >= 10) throw new <thrown>;` after the edit from `>`,
/// with `beside` above the owner, `rest` after the guard and a test of
/// `expect(() => f(10)).<check>`.
fn class_for(beside: &str, thrown: &str, rest: &str, check: &str) -> Result<ExposureClass, String> {
    let guard = format!("  if (n >= 10) throw new {thrown};");
    let owner = format!("{beside}\nexport function f(n: number): any {{\n{guard}\n  {rest}\n}}\n");
    let line = 1 + owner
        .lines()
        .position(|text| text == guard)
        .ok_or("the guard is not on a line of its own")?;
    let root = ts_unique_tempdir("throw-rest")?;
    ts_write_file(&root.join("src/m.ts"), &owner)?;
    ts_write_file(
        &root.join("test/m.test.ts"),
        &format!(
            "import {{ expect, it }} from \"vitest\";\nimport {{ f, LimitError }} from \"../src/m\";\n\nit(\"limit\", () => {{\n  expect(() => f(10)).{check};\n}});\n"
        ),
    )?;
    let changed_line = |text: String| crate::analysis::diff::ChangedLine {
        line,
        text,
        new_side_line: line,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![changed_line(guard.clone())],
        removed_lines: vec![changed_line(guard.replacen(">=", ">", 1))],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or("expected a finding on the changed line")?;
    Ok(finding.class)
}

fn expect_class(wanted: ExposureClass, rows: &[(&str, &str, &str, &str)]) -> Result<(), String> {
    let mut wrong = Vec::new();
    for &(beside, thrown, rest, check) in rows {
        let class = class_for(beside, thrown, rest, check)?;
        if class != wanted {
            wrong.push(format!("{beside} | {thrown} | {rest} | {check}: {class:?}"));
        }
    }
    assert!(wrong.is_empty(), "not {wanted:?}:\n{}", wrong.join("\n"));
    Ok(())
}

const SIZE: &str = "RangeError(\"Invalid size\")";
const BIG: &str = "RangeError(\"too big\")";
const BAD: &str = "RangeError(\"bad size\")";
const LIMIT: &str = "LimitError(\"big\")";
const CHECK: &str = "function check(n: number) {\n  if (n % 2 === 0) throw new RangeError(\"bad size\");\n  return n;\n}";
const CHECKER: &str =
    "class Checker {\n  constructor() {\n    throw new RangeError(\"bad size\");\n  }\n}";
const EVEN: &str = "export class LimitError extends Error {}\nfunction even(n: number) {\n  if (n % 2 === 0) throw new LimitError(\"odd\");\n  return n;\n}";

#[test]
fn a_built_in_that_can_throw_after_the_guard_withdraws_the_check() -> Result<(), String> {
    let mut rows = vec![
        ("", SIZE, "return new Array(9 - n);", "toThrow(\"Invalid\")"),
        ("", SIZE, "return new Array(9 - n);", "toThrow(RangeError)"),
        ("", SIZE, "return new Array(9 - n);", "toThrow()"),
        (
            "",
            "RangeError(\"Invalid array length\")",
            "return new Array(9 - n);",
            "toThrow(\"Invalid array length\")",
        ),
        (
            "",
            "RangeError(\"Invalid array length\")",
            "return new Array(9 - n);",
            "toThrowErrorMatchingInlineSnapshot(`[RangeError: Invalid array length]`)",
        ),
        (
            "",
            "SyntaxError(\"Unexpected size\")",
            "return JSON.parse(\"x\" + n);",
            "toThrow(\"Unexpected\")",
        ),
        (
            "",
            "RangeError(\"digits too big\")",
            "return (1).toFixed(n * 20);",
            "toThrow(\"digits\")",
        ),
    ];
    for rest in [
        "const out: any[] = [];\n  out.length = 9 - n;\n  return out;",
        "const d = n > 9 ? 0n : 1n;\n  return 100n / d;",
        "const box = { get size(): number { return new Array(-1).length; } };\n  return box.size;",
        "return Array(9 - n);",
        "return n.toString(n * 20);",
        "return n.toPrecision(n * 20);",
        "return n.toExponential(n * 20);",
        "return n.toLocaleString(\"en\", { maximumFractionDigits: n * 20 });",
        "return String.fromCodePoint(-n);",
        "return \"a\".normalize(\"x\" + n);",
        "return \"a\".repeat(9 - n);",
        "return structuredClone(n);",
        "return decodeURIComponent(\"%\" + n);",
        "return new RegExp(\"(\" + n);",
        "return new Intl.NumberFormat(\"x\" + n);",
        "return BigInt(n + 0.5);",
    ] {
        rows.push(("", BIG, rest, "toThrow(RangeError)"));
        rows.push(("", BIG, rest, "toThrow(\"too big\")"));
        rows.push(("", BIG, rest, "toThrow()"));
    }
    // An imported function may run the callback it is given.
    rows.push((
        "import { run } from \"./run\";",
        BIG,
        "return run(() => new Array(9 - n));",
        "toThrow(\"too big\")",
    ));
    expect_class(ExposureClass::WeaklyExposed, &rows)
}

#[test]
fn a_thrower_of_the_file_that_is_not_called_by_name_withdraws_the_check() -> Result<(), String> {
    let mut rows = vec![(EVEN, LIMIT, "return even(n);", "toThrow(LimitError)")];
    for rest in [
        "return [n].map(check);",
        "[n].forEach(check);",
        "setTimeout(check);",
        "const c = check;\n  return c(n);",
        "return check.bind(null, n)();",
        "return check.call(null, n);",
        "return [check][0](n);",
        "return { run: check }.run(n);",
        "return check`x`;",
        "return String({ [Symbol.toPrimitive]: check });",
        "return `${{ valueOf: check }}`;",
        "return Object.defineProperty({}, \"x\", { get: check }) as any;",
    ] {
        for check in ["toThrow(\"bad size\")", "toThrow(RangeError)", "toThrow()"] {
            rows.push((CHECK, BAD, rest, check));
        }
    }
    for rest in [
        "return new Checker;",
        "return new Checker();",
        "const make = Checker;\n  return new make();",
    ] {
        rows.push((CHECKER, BAD, rest, "toThrow(\"bad size\")"));
        rows.push((CHECKER, BAD, rest, "toThrow()"));
    }
    rows.push((
        "const c = (n: number) => {\n  throw new RangeError(\"bad size\");\n};\nconst alias = c;",
        BAD,
        "return alias(n);",
        "toThrow(\"bad size\")",
    ));
    // The helper's own built-in can hold the text too.
    rows.push((
        "function room(n: number) {\n  return new Array(9 - n);\n}",
        SIZE,
        "return room(n);",
        "toThrow(\"Invalid\")",
    ));
    rows.push((EVEN, LIMIT, "return [n].map(even);", "toThrow(LimitError)"));
    expect_class(ExposureClass::WeaklyExposed, &rows)
}

/// #23391: everyday code after the guard that cannot throw at the input the
/// test passes, so a check of any error still tells the versions apart.
#[test]
fn everyday_code_after_the_guard_keeps_a_bare_check() -> Result<(), String> {
    let mut rows = Vec::new();
    for rest in [
        // The issue's lines.
        "return [n].map((x) => x);",
        "return JSON.stringify(n);",
        "return Object.keys({ n });",
        "return \"a\".repeat(n);",
        "return new Array(n);",
        "switch (n) { default: return n; }",
        "try { return n; } catch { return 0; }",
        "return n.toLocaleString();",
        "return [...[n]];",
        // Their relatives.
        "return [n, 2].filter((x) => x > 1).some(function (x) { return x === 2; });",
        "let total = 0;\n  [n].forEach((x) => { total += x; });\n  return total;",
        "return [1, n].reduce((sum, x) => sum + x, 0);",
        "return JSON.stringify({ n, tags: [\"a\", true, null] }, null, 2);",
        "return Object.entries({ a: n }).map((entry) => entry);",
        "switch (n) { case 1: { const a = 1; return a; } case 2: break; }\n  return 0;",
        "try { return n + 1; } catch (error) { return 0; } finally { console.log(n); }",
        "return Array(n).join(\"-\") + \"ab\".repeat(3);",
    ] {
        rows.push(("", BIG, rest, "toThrow()"));
        rows.push(("", BIG, rest, "toThrow(RangeError)"));
        rows.push(("", BIG, rest, "toThrow(\"too big\")"));
    }
    expect_class(ExposureClass::Exposed, &rows)?;
    let mut rows = vec![(
        // What an imported function does with the input is not read.
        "import { id } from \"./id\";",
        BIG,
        "return id(n);",
        "toThrow()",
    )];
    for rest in [
        "return \"a\".repeat(n - 11);",
        "return new Array(n - 11);",
        "n = -1;\n  return \"a\".repeat(n);",
        "[1].forEach(() => { n = -1; });\n  return new Array(n);",
        "for (let i = 0; i < 2; i++) { new Array(n); n = -1; }\n  return n;",
        "const s = \"ab\";\n  return s.repeat(n);",
        "return [n].map((x) => new Array(x - 11));",
        "return [n].map((n) => \"a\".repeat(n));",
        "return [n].reduce((a, b) => a);",
        "return (n as any).map((x: number) => x);",
        "const a: any[] = [];\n  a.push(a);\n  return JSON.stringify(a);",
        "return JSON.stringify({ toJSON: () => new Array(-1) });",
        "return JSON.stringify(1n);",
        "return JSON.stringify(n, () => new Array(-1));",
        "return Object.keys(null as any);",
        "return [...(n as any)];",
        "try { return new Array(-1); } finally { console.log(n); }",
        "try { return n; } catch { return 0; } finally { new Array(-1); }",
        "switch (n) { case 10: return new Array(-1); default: return n; }",
        "switch (n) { case 1: const a = 1; return a; default: return a; }",
        "return n.toLocaleString(\"x\" + n);",
    ] {
        rows.push(("", BIG, rest, "toThrow()"));
    }
    expect_class(ExposureClass::WeaklyExposed, &rows)
}

/// A function that a helper only makes and hands back may still be run.
#[test]
fn a_thrower_that_a_helper_of_the_file_hands_back_withdraws_the_check() -> Result<(), String> {
    const ERROR: &str = "Error(\"big\")";
    const SNAPSHOT: &str = "toThrowErrorMatchingInlineSnapshot(`[Error: big]`)";
    let mut rows = Vec::new();
    for (made, call) in [
        (
            "function make() {\n  return (x: number) => {\n    if (x % 2 === 0) throw new LimitError(\"odd\");\n    return x;\n  };\n}",
            "return make()(n);",
        ),
        (
            "const make = () => function (x: number) {\n  throw new LimitError(\"odd\");\n};",
            "return make()(n);",
        ),
        (
            "function make() {\n  return {\n    run(x: number) {\n      throw new LimitError(\"odd\");\n    },\n  };\n}",
            "return make().run(n);",
        ),
        (
            "function make() {\n  return [(x: number) => {\n    throw new LimitError(\"odd\");\n  }];\n}",
            "return make()[0](n);",
        ),
        (
            "function make() {\n  function inner(x: number) {\n    throw new LimitError(\"odd\");\n  }\n  return inner;\n}",
            "return make()(n);",
        ),
        (
            "function make() {\n  return function (x: number) {\n    throw new LimitError(\"odd\");\n  };\n}",
            "return new (make() as any)(n);",
        ),
        (
            "const table: any = {};\ntable.run = (x: number) => {\n  throw new LimitError(\"odd\");\n};",
            "return table.run(n);",
        ),
    ] {
        let beside = format!("export class LimitError extends Error {{}}\n{made}");
        rows.push((beside.clone(), LIMIT, call, "toThrow(LimitError)"));
        let plain = beside.replace("new LimitError(\"odd\")", "new Error(\"big\")");
        rows.push((plain, ERROR, call, SNAPSHOT));
    }
    let rows = rows
        .iter()
        .map(|(beside, thrown, rest, check)| (beside.as_str(), *thrown, *rest, *check))
        .collect::<Vec<_>>();
    expect_class(ExposureClass::WeaklyExposed, &rows)?;
    // What it hands back cannot throw.
    let beside = "export class LimitError extends Error {}\nfunction make() {\n  return (x: number) => x * 2;\n}";
    expect_class(
        ExposureClass::Exposed,
        &[
            (beside, LIMIT, "return make()(n);", "toThrow(LimitError)"),
            (beside, ERROR, "return make()(n);", SNAPSHOT),
        ],
    )
}

#[test]
fn a_check_that_the_following_code_cannot_satisfy_keeps_the_credit() -> Result<(), String> {
    expect_class(
        ExposureClass::Exposed,
        &[
            // No built-in throws a class of the project or a plain `Error`.
            (
                "export class LimitError extends Error {}",
                LIMIT,
                "return new Array(9 - n);",
                "toThrow(LimitError)",
            ),
            (
                "",
                "Error(\"too big\")",
                "return new Array(9 - n);",
                "toThrowErrorMatchingInlineSnapshot(`[Error: too big]`)",
            ),
            // Another file of the project.
            (
                "import { load } from \"./load\";",
                BIG,
                "return load(n);",
                "toThrow(\"too big\")",
            ),
            (
                "import * as store from \"./store\";\nexport class LimitError extends Error {}",
                LIMIT,
                "return store.read(n);",
                "toThrow(LimitError)",
            ),
            // A helper of the file with another literal message.
            (CHECK, BIG, "return check(n);", "toThrow(\"too big\")"),
            // Data of the file cannot throw by being named.
            (
                "export class LimitError extends Error {}\nconst NAMES = [\"a\", \"b\"];",
                LIMIT,
                "return NAMES[n];",
                "toThrow(LimitError)",
            ),
            // Plain values: a member read throws a `TypeError` at most.
            ("", BIG, "return (n as any).size;", "toThrow(RangeError)"),
        ],
    )?;
    // A package or a built-in module is not a file of the project.
    expect_class(
        ExposureClass::WeaklyExposed,
        &[(
            "import { load } from \"node:fs\";",
            BIG,
            "return load(n);",
            "toThrow(\"too big\")",
        )],
    )
}
