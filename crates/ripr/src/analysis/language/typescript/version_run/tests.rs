//! The reader against the results JavaScript gives (Node 22), and the inputs
//! it must refuse.

use super::pattern::Pattern;
use super::*;

/// The value of `expression` as text, `None` when it is not read.
fn read(expression: &str) -> Option<String> {
    let source = format!("({expression});");
    parse_on_worker(Path::new("m.ts"), &source, |path, source, allocator| {
        let program = parsed(path, source, allocator)?;
        let [Statement::ExpressionStatement(only)] = program.body.as_slice() else {
            return None;
        };
        budget::start();
        let mut run = Run::new();
        let frame = run.frame(None, true, Vec::new());
        run.value(&only.expression, frame)?.written()
    })
    .ok()
    .flatten()
}

#[test]
fn an_expression_has_the_value_javascript_gives_it() {
    let cases = [
        (
            r#""Hello, World!".replace(/[^a-z0-9]+/gi, "-")"#,
            r#""Hello-World-""#,
        ),
        (r#""  a b ".replace(/^\s+|\s+$/g, "")"#, r#""a b""#),
        (r#""a~b~".replace(/~/g, "$&$&")"#, r#""a~~b~~""#),
        (r#""a~b~".replace("~", "$$")"#, r#""a$b~""#),
        (r#""a-b-c".replaceAll("-", "")"#, r#""abc""#),
        (
            r#""abcabc".replace(/b/g, (m, at) => m.toUpperCase() + at)"#,
            r#""aB1caB4c""#,
        ),
        (r#""a,b;c".split(/[,;]/)"#, r#"["a", "b", "c"]"#),
        (r#""abc".split("")"#, r#"["a", "b", "c"]"#),
        (r#""a.b".split(".")"#, r#"["a", "b"]"#),
        (r#""".split(",")"#, r#"[""]"#),
        (r#""abc".slice(-2)"#, r#""bc""#),
        (r#""abc".slice(2, 1)"#, r#""""#),
        (r#""abc".substring(2, 0)"#, r#""ab""#),
        (r#""abc".substring(-1, 2)"#, r#""ab""#),
        (r#""abc".at(-1)"#, r#""c""#),
        (r#""abc".charAt(9)"#, r#""""#),
        (r#""abc".charCodeAt(1)"#, "98"),
        (r#""abc".charCodeAt(9)"#, "NaN"),
        (r#""abc"[1]"#, r#""b""#),
        (r#""abc"[5]"#, "undefined"),
        (r#""abcb".indexOf("b")"#, "1"),
        (r#""abcb".lastIndexOf("b")"#, "3"),
        (r#""ab".padStart(5, "xy")"#, r#""xyxab""#),
        (r#""ab".padEnd(1)"#, r#""ab""#),
        (r#""ab".repeat(3)"#, r#""ababab""#),
        (r#""a".concat(1, true, null)"#, r#""a1truenull""#),
        (r#"/^x/.test("xa") && /a$/i.test("xA")"#, "true"),
        ("[1, 2, 3].map((x) => x * 2).filter((x) => x > 2)", "[4, 6]"),
        ("[1, 2, 3].reduce((sum, x) => sum + x)", "6"),
        (r#"[1, 2, 3].reduce((sum, x) => sum + x, "")"#, r#""123""#),
        ("[[1], [2, 3]].flatMap((x) => x)", "[1, 2, 3]"),
        (r#"["b", "a", "C"].slice().sort()"#, r#"["C", "a", "b"]"#),
        ("[10, 9, 1].slice().sort()", "[1, 10, 9]"),
        ("[10, 9, 1].slice().sort((a, b) => a - b)", "[1, 9, 10]"),
        ("[1, 2, 3].slice().reverse()", "[3, 2, 1]"),
        ("[1, NaN].includes(NaN)", "true"),
        ("[1, NaN].indexOf(NaN)", "-1"),
        (r#"[1, null, undefined, "a"].join("-")"#, r#""1---a""#),
        ("[1, 2, 3].slice(-2, -1)", "[2]"),
        ("[1, 2].concat([3], 4)", "[1, 2, 3, 4]"),
        ("[1, 2].find((x) => x > 5)", "undefined"),
        ("[1, 2].findIndex((x) => x > 5)", "-1"),
        ("[].every((x) => x)", "true"),
        ("[].some((x) => x)", "false"),
        ("[1, 2].at(-3)", "undefined"),
        ("Math.round(2.5)", "3"),
        ("Math.round(-2.5)", "-2"),
        ("Math.round(-0.4)", "0"),
        ("Math.round(0.49999999999999994)", "0"),
        ("Math.max(1, 3, 2)", "3"),
        ("Math.min(1, 3, -2)", "-2"),
        ("Math.sign(-3)", "-1"),
        ("Math.trunc(-1.5)", "-1"),
        (r#"Number("12.5")"#, "12.5"),
        (r#"Number("")"#, "0"),
        (r#"Number("abc")"#, "NaN"),
        ("Number(null)", "0"),
        ("Number(undefined)", "NaN"),
        ("+true", "1"),
        (r#"-"3""#, "-3"),
        (r#"parseInt("12px")"#, "12"),
        (r#"parseInt("-7", 10)"#, "-7"),
        (r#"parseInt("x")"#, "NaN"),
        ("Number.isInteger(5.5)", "false"),
        (r#"Number.isInteger("5")"#, "false"),
        (r#"Number.isNaN("a")"#, "false"),
        (r#"isNaN("a")"#, "true"),
        ("(1.005).toFixed(1)", r#""1.0""#),
        ("(1234.5678).toFixed(2)", r#""1234.57""#),
        ("(0.1 + 0.2)", "0.30000000000000004"),
        ("1 / 3", "0.3333333333333333"),
        ("1e21 > 1", "true"),
        ("(100).toString()", r#""100""#),
        ("String(1.50)", r#""1.5""#),
        ("String([1].length)", r#""1""#),
        (r#"Boolean("")"#, "false"),
        ("typeof null", r#""object""#),
        ("typeof undefined", r#""undefined""#),
        ("typeof (() => 1)", r#""function""#),
        ("typeof [1]", r#""object""#),
        ("null == undefined", "true"),
        ("null == 0", "false"),
        (r#"null ?? "x""#, r#""x""#),
        (r#"0 ?? "x""#, "0"),
        (r#"0 || "x""#, r#""x""#),
        (r#""" && "x""#, r#""""#),
        (r#""a" < "b""#, "true"),
        (r#""10" < "9""#, "true"),
        (r#""10" < 9"#, "false"),
        ("null >= 0", "true"),
        ("undefined > 0", "false"),
        ("2 ** 10", "1024"),
        ("7 % -3", "1"),
        ("-7 % 3", "-1"),
        (r#"1 + "2""#, r#""12""#),
        ("1 + true", "2"),
        ("1 + null", "1"),
        (r#""a" + undefined"#, r#""aundefined""#),
        ("({ a: 1, ...{ b: 2 }, a: 3 })", "{ a: 3, b: 2 }"),
        ("Object.keys({ b: 1, a: 2 })", r#"["b", "a"]"#),
        ("Object.values({ b: 1, a: 2 })", "[1, 2]"),
        ("Object.entries({ b: 1 })", r#"[["b", 1]]"#),
        ("({ a: { b: 1 } })?.a?.b", "1"),
        ("(null)?.a.b.c", "undefined"),
        ("({ a: null }).a?.b", "undefined"),
        (r#""a" in { a: 1 }"#, "true"),
        (
            "(({ a = 5, ...rest }) => [a, rest])({ b: 1 })",
            "[5, { b: 1 }]",
        ),
        ("(([a, , b = 9]) => a + b)([1, 2])", "10"),
        ("((a, ...rest) => rest)(1, 2, 3)", "[2, 3]"),
        ("((a, b = a + 1) => b)(1, undefined)", "2"),
        ("Array.isArray([])", "true"),
        (r#"[..."abc"]"#, r#"["a", "b", "c"]"#),
        (r#"[1, 2, 3].length > 2 ? "many" : "few""#, r#""many""#),
    ];
    let misses: Vec<String> = cases
        .iter()
        .filter_map(|(expression, expected)| {
            let found = read(expression);
            (found.as_deref() != Some(*expected))
                .then(|| format!("{expression}: expected {expected}, read {found:?}"))
        })
        .collect();
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

#[test]
fn an_expression_outside_the_model_is_not_read() {
    let cases = [
        "Date.now()",
        "Math.random()",
        "Math.sqrt(2)",
        "new Map()",
        "this",
        "\"\u{e9}\".length",
        "[1] === [1]",
        "(0.5).toFixed(0)",
        "[2, 1].sort",
        "\"a\".localeCompare(\"b\")",
        "({ a: 1 }).toString()",
        "(null).a",
        "\"ab\".replace(/(a)/, \"$1\")",
        "\"a1b\".split(/(\\d)/)",
        "/a/g.test(\"a\")",
        "/(?=a)/.test(\"a\")",
        "(() => { throw 1; })()",
        "(function f() { return f; })()",
        "((n) => { while (true) { n = n + 1; } })(0)",
        "((f) => f(f))((f) => f(f))",
        "Object.keys({ 2: 1, 1: 2 })",
        "1 << 2",
        "\"1\" == 1",
    ];
    let read: Vec<&str> = cases
        .into_iter()
        .filter(|expression| read(expression).is_some())
        .collect();
    assert!(read.is_empty(), "read: {read:?}");
}

#[test]
fn a_pattern_finds_what_javascript_finds() {
    budget::start();
    type Case<'t> = (&'t str, &'t str, &'t str, &'t [(usize, usize)]);
    let cases: [Case<'_>; 9] = [
        ("~", "g", "a~b~", &[(1, 2), (3, 4)]),
        ("[^a-z0-9]+", "gi", "Hello, World!x", &[(5, 7), (12, 13)]),
        ("a*?b", "", "aaab", &[(0, 4)]),
        ("(a|ab)(c|bcd)", "", "abcd", &[(0, 4)]),
        ("\\bfoo\\b", "g", "foo food foo", &[(0, 3), (9, 12)]),
        ("(?:x|y){2,3}", "g", "xyxyxx", &[(0, 3), (3, 6)]),
        ("a*", "g", "baac", &[(0, 0), (1, 3), (3, 3), (4, 4)]),
        ("[\\w.-]+", "g", "a.b-c d", &[(0, 5), (6, 7)]),
        (".", "g", "a\nb", &[(0, 1), (2, 3)]),
    ];
    for (source, flags, text, expected) in cases {
        let found =
            Pattern::parse(source, flags).and_then(|pattern| pattern.matches(text, pattern.global));
        assert_eq!(found.as_deref(), Some(expected), "/{source}/{flags}");
    }
    // More backtracking than allowed is no answer, not "no match".
    let slow = Pattern::parse("(a+)+$", "")
        .map(|pattern| pattern.find("aaaaaaaaaaaaaaaaaaaaaaaaaaaaab", 0));
    assert_eq!(slow, Some(None));
}

/// The reading of one edit: `@@` in `source` stands for `old`, then `new`.
fn unseen(source: &str, old: &str, new: &str, test: &str, observed: &[&str]) -> Option<Unseen> {
    let line = source.lines().position(|line| line.contains("@@"))?;
    let start: usize = source.split_inclusive('\n').take(line).map(str::len).sum();
    let text = source.lines().nth(line)?;
    let span = |with: &str| -> Option<Range<u32>> {
        let end = start + text.replace("@@", with).len();
        Some(u32::try_from(start).ok()?..u32::try_from(end).ok()?)
    };
    let mut observations = Vec::new();
    for text in observed {
        observations.push(Observed {
            text: (*text).to_string(),
            start: test
                .find(&format!("expect({text}"))
                .and_then(|at| u32::try_from(at + "expect(".len()).ok()),
            by_content: true,
        });
    }
    change_is_unseen(
        OwnerVersions {
            file: PathBuf::from("m.ts"),
            name: "f".to_string(),
            entry: None,
            old_source: source.replace("@@", old),
            new_source: source.replace("@@", new),
            old_line: span(old)?,
            new_line: span(new)?,
        },
        vec![ObservingFile {
            path: PathBuf::from("m.test.ts"),
            source: test.to_string(),
            receivers: Vec::new(),
            observed: observations,
        }],
        false,
    )
}

#[test]
fn an_unseen_edit_comes_with_a_call_that_tells_the_versions_apart() -> Result<(), String> {
    let unseen = unseen(
        "export function f(s: string) {\n  return @@;\n}\n",
        "[\"a\", \"b\"].includes(s)",
        "[\"a\", \"b\", \"c\"].includes(s)",
        "import { f } from \"./m\";\nit(\"c\", () => {\n  expect(f('abc')).toBe(false);\n});\n",
        &["f('abc')"],
    )
    .ok_or("the edit was not read as unseen")?;
    assert_eq!(
        unseen.example,
        Some(Example {
            call: "f(\"c\")".to_string(),
            before: "false".to_string(),
            after: "true".to_string(),
        })
    );
    Ok(())
}

#[test]
fn a_name_the_test_binds_itself_is_not_the_owner() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let read = |test: &str| unseen(source, "n * 2", "n * 3", test, &["f(0)"]).is_some();
    assert!(read(
        "import { f } from \"./m\";\nit(\"c\", () => { expect(f(0)).toBe(0); });\n"
    ));
    // Shadowed, mocked, or never imported.
    assert!(!read(
        "import { f } from \"./m\";\nit(\"c\", () => { const f = (n: number) => n; expect(f(0)).toBe(0); });\n"
    ));
    assert!(!read(
        "import { f } from \"./m\";\nvi.mock(\"./m\");\nit(\"c\", () => { expect(f(0)).toBe(0); });\n"
    ));
    assert!(!read("it(\"c\", () => { expect(f(0)).toBe(0); });\n"));
}

#[test]
fn a_table_row_reads_only_the_imported_owner() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let row = "import { f } from \"./m\";\nit.each([[0, 0]])(\"%i\", (n, want) => { expect(f(n)).toBe(want); });\n";
    let read =
        |test: &str, observed: &str| unseen(source, "n * 2", "n * 3", test, &[observed]).is_some();
    // The extractor hands over the text with the row's values in it.
    assert!(read(row, "f(0)"));
    assert!(!read(row, "f(zero)"));
    // `f` also names something else in the file.
    let shadowed = format!("{row}it(\"d\", () => {{ const f = () => 1; f(); }});\n");
    assert!(!read(&shadowed, "f(0)"));
}

#[test]
fn state_outside_the_call_ends_the_reading() {
    let test = "import { f } from \"./m\";\nit(\"c\", () => { expect(f(0)).toBe(0); });\n";
    let read = |source: &str| unseen(source, "n * 2", "n * 3", test, &["f(0)"]).is_some();
    // A constant table only read here is fine.
    assert!(read(
        "const T = [0];\nexport function f(n: number) {\n  return @@ + T[0];\n}\n"
    ));
    for source in [
        "let seen = 0;\nexport function f(n: number) {\n  seen += 1;\n  return @@;\n}\n",
        "const T: number[] = [0];\nexport function f(n: number) {\n  T.push(n);\n  return @@ + T[0];\n}\n",
        "export const T: number[] = [0];\nexport function f(n: number) {\n  return @@ + T[0];\n}\n",
        "import { T } from \"./t\";\nexport function f(n: number) {\n  return @@ + T;\n}\n",
        "export function f(n: number) {\n  return @@ + Date.now() * 0;\n}\n",
    ] {
        assert!(!read(source), "{source}");
    }
}

#[test]
fn an_edit_that_changes_nothing_is_not_called_unseen() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let test = "import { f } from \"./m\";\nit(\"c\", () => { expect(f(3)).toBe(6); });\n";
    assert!(unseen(source, "n + n", "n * 2", test, &["f(3)"]).is_none());
}

#[test]
fn a_fallback_no_input_uses_is_unseen() {
    let read = |source: &str, old: &str, new: &str, observed: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"t\", () => {{ expect({observed}).toBe(3); }});\n"
        );
        unseen(source, old, new, &test, &[observed])
            .and_then(|unseen| unseen.example)
            .map(|example| example.call)
    };
    let source = "export function f(a?: number) {\n  return @@;\n}\n";
    assert_eq!(
        read(source, "a ?? 7", "a ?? 8", "f(3)").as_deref(),
        Some("f()")
    );
    assert_eq!(
        read(source, "(a ?? 7) + 1", "(a ?? 8) + 1", "f(3)").as_deref(),
        Some("f()")
    );
    assert_eq!(
        read(
            source,
            "a === undefined ? 7 : a",
            "a === undefined ? 8 : a",
            "f(3)"
        )
        .as_deref(),
        Some("f()")
    );
    let member = "export function f(o: { a?: number }) {\n  return @@;\n}\n";
    assert_eq!(
        read(member, "o.a ?? 7", "o.a ?? 8", "f({ a: 3 })").as_deref(),
        Some("f({})")
    );
    assert_eq!(read(source, "a ?? 7", "a ?? 8", "f()"), None);
}

#[test]
fn a_change_of_the_sign_of_zero_alone_has_no_example() {
    let source = "export function f(a: number, b: number) {\n  return @@;\n}\n";
    let test = "import { f } from \"./m\";\nit(\"t\", () => { expect(f(8, 2)).toBe(4); });\n";
    assert!(unseen(source, "a / b + 0", "a / b", test, &["f(8, 2)"]).is_none());
    assert!(unseen(source, "a / b + 1", "a / b", test, &["f(8, 2)"]).is_none());
}

#[test]
fn state_that_a_returned_closure_keeps_ends_the_reading() {
    let source = "export function f(n: number) {\n  let i = n;\n  return { get: () => (@@ ? 9 : i++), at: () => i };\n}\n";
    let test = "import { f } from \"./m\";\nconst k = f(1);\nit(\"a\", () => { expect(k.get()).toBe(1); });\nit(\"b\", () => { expect(k.get()).toBe(2); });\n";
    assert!(unseen(source, "i > 2", "i > 1", test, &["k.get()"]).is_none());
}

/// The reading of one edit against one exact assertion on line 3 of `test`.
fn witnessed(source: &str, old: &str, new: &str, observed: &str, test: &str) -> Option<Witness> {
    let line = source.lines().position(|line| line.contains("@@"))?;
    let start: usize = source.split_inclusive('\n').take(line).map(str::len).sum();
    let text = source.lines().nth(line)?;
    let span = |with: &str| -> Option<Range<u32>> {
        let end = start + text.replace("@@", with).len();
        Some(u32::try_from(start).ok()?..u32::try_from(end).ok()?)
    };
    let head = format!("expect({observed}).toBe(");
    let at = test.find(&head)?;
    let expected = test.get(at + head.len()..)?;
    let expected = expected.get(..expected.find(");")?)?;
    change_is_witnessed(
        OwnerVersions {
            file: PathBuf::from("m.ts"),
            name: "f".to_string(),
            entry: None,
            old_source: source.replace("@@", old),
            new_source: source.replace("@@", new),
            old_line: span(old)?,
            new_line: span(new)?,
        },
        vec![PinnedFile {
            file: ObservingFile {
                path: PathBuf::from("m.test.ts"),
                source: test.to_string(),
                receivers: Vec::new(),
                observed: Vec::new(),
            },
            pins: vec![Pin {
                observed: Observed {
                    text: observed.to_string(),
                    start: Some(u32::try_from(at + "expect(".len()).ok()?),
                    by_content: false,
                },
                expected: Some(expected.to_string()),
                line: 3,
            }],
        }],
        false,
    )
}

const LOCAL: &str = "export function f(s: string) {\n  const text = s.trim();\n  return @@ ? \"short\" : text;\n}\n";

fn pinned(value: &str) -> String {
    format!(
        "import {{ f }} from \"./m\";\nit(\"c\", () => {{\n  expect(f(\" abc \")).toBe({value});\n}});\n"
    )
}

#[test]
fn an_assertion_that_states_either_result_is_a_witness() {
    for value in ["\"short\"", "\"abc\""] {
        let found = witnessed(
            LOCAL,
            "text.length <= 3",
            "text.length < 3",
            "f(\" abc \")",
            &pinned(value),
        );
        assert_eq!(
            found.map(|witness| (witness.line, witness.results)),
            Some((3, Some(("\"short\"".to_string(), "\"abc\"".to_string())))),
            "{value}"
        );
    }
}

#[test]
fn a_third_value_equal_results_and_a_loop_are_no_witness() {
    let call = "f(\" abc \")";
    let read = |source: &str, new: &str, value: &str| {
        witnessed(source, "text.length <= 3", new, call, &pinned(value)).is_some()
    };
    assert!(read(LOCAL, "text.length < 3", "\"abc\""));
    // Neither result: the reader and the test disagree about the owner.
    assert!(!read(LOCAL, "text.length < 3", "\"ABC\""));
    // The input is away from the boundary the edit moves.
    assert!(!read(LOCAL, "text.length <= 4", "\"short\""));
    // A loop ran.
    let looped = LOCAL.replace(
        "s.trim();",
        "s.trim(); let n = 0; for (const c of s) { n += 1; }",
    );
    assert!(!read(&looped, "text.length < 3", "\"abc\""));
}

#[test]
fn an_assertion_its_test_can_skip_is_no_witness() {
    let read = |head: &str, tail: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\n{head}\n  expect(f(\" abc \")).toBe(\"abc\");\n{tail}\n"
        );
        witnessed(
            LOCAL,
            "text.length <= 3",
            "text.length < 3",
            "f(\" abc \")",
            &test,
        )
        .is_some()
    };
    assert!(read("it(\"c\", () => {", "});"));
    assert!(read(
        "describe(\"d\", () => { it(\"c\", async () => {",
        "}); });"
    ));
    assert!(read("it(\"c\", { timeout: 9 }, () => {", "});"));
    for (head, tail) in [
        ("it.skip(\"c\", () => {", "});"),
        ("it.fails(\"c\", () => {", "});"),
        ("it(\"c\", { skip: true }, () => {", "});"),
        ("it(\"c\", () => { if (process.env.X) {", "} });"),
        ("it(\"c\", () => { if (process.env.X) return;", "});"),
        ("it(\"c\", (ctx) => { ctx.skip();", "});"),
        ("it(\"c\", () => { try {", "} catch {} });"),
        ("it(\"c\", () => { later(() => {", "}); });"),
        ("describe.skip(\"d\", () => { it(\"c\", () => {", "}); });"),
    ] {
        assert!(!read(head, tail), "{head}");
    }
}

/// Loops that never end, or whose values grow without end, over the tested
/// input or one near it. Each reading must stop by itself, with no answer.
const RUNAWAY: [(&str, &str); 28] = [
    ("while (true) {}", "nothing"),
    ("for (;;) {}", "an empty loop"),
    (
        "let a: number[] = [1]; for (let i = 0; i < 1e9; i++) a = [...a, ...a];",
        "doubles a list",
    ),
    (
        "let a: number[] = [1]; for (;;) a = a.concat(a);",
        "joins a list to itself",
    ),
    (
        "let a: number[] = []; for (let i = 0; i < 1e9; i++) a = [...a, i];",
        "copies a list to add to it",
    ),
    (
        "const a: number[] = []; for (;;) a.push(1);",
        "adds to a list",
    ),
    (
        "const a: number[] = []; for (;;) a.unshift(1);",
        "adds to the front of a list",
    ),
    (
        "const a: number[] = []; for (;;) a.push(...a);",
        "adds a list to itself",
    ),
    (
        "let a: any = []; for (;;) a = [a, a];",
        "nests a list in itself twice",
    ),
    ("let a: any = []; for (;;) a = { a };", "nests an object"),
    (
        "let a: any = []; for (let i = 0; i < 60; i++) a = [a, a]; a.map((b: any) => b); if ([a] === [a]) {}",
        "shares one list many times",
    ),
    ("let s = 'ab'; for (;;) s = s + s;", "doubles a text"),
    (
        "let s = 'ab'; for (;;) s = `${s}${s}`;",
        "doubles a text in a template",
    ),
    (
        "let s = 'ab'; for (;;) s = s.replace(/b/g, 'bbbb');",
        "grows a text by replacing",
    ),
    (
        "for (;;) 'abcdefghi'.repeat(200).split('');",
        "splits a text",
    ),
    (
        "for (;;) 'abcdefghi'.repeat(200).toUpperCase();",
        "copies a text",
    ),
    (
        "for (;;) /(a|aa)+$/.test('aaaaaaaaaaaab');",
        "searches with a slow pattern",
    ),
    (
        "/(a*)*(a*)*b/.test('a'.repeat(1000));",
        "searches with a pattern that never ends",
    ),
    (
        "const o: any = {}; for (let i = 0; ; i++) o[`k${i}`] = i;",
        "adds members",
    ),
    (
        "let o: any = {}; for (let i = 0; ; i++) o = { ...o, [`k${i}`]: i };",
        "copies members",
    ),
    (
        "const g = (n: number): number => g(n + 1); g(0);",
        "calls itself",
    ),
    (
        "const g = (n: number): number => (n < 2 ? n : g(n - 1) + g(n - 2)); g(60);",
        "calls itself twice",
    ),
    (
        "const fs: any[] = []; for (let i = 0; ; i++) fs.push(() => i);",
        "makes functions",
    ),
    (
        "const a = 'a'.repeat(500).split(''); for (;;) a.map((x) => a.filter((y) => x === y));",
        "searches a list for each item",
    ),
    (
        "const t = '1'.repeat(8000); for (;;) Number(t);",
        "reads a long number",
    ),
    (
        "for (;;) /(?:LONG)/.test('');",
        "reads a long pattern again",
    ),
    (
        "const t = 'a'.repeat(1900); for (;;) /[LONG]z/.test(t);",
        "searches with a long class",
    ),
    ("for (;;) ({ MANY });", "builds a wide object"),
];

#[test]
fn a_runaway_loop_ends_the_reading() {
    for (body, name) in RUNAWAY {
        let body = body.replace("LONG", &"bcdefghijklmn".repeat(600));
        let many: String = (0..2_000).map(|at| format!("k{at}: 1, ")).collect();
        let body = body.replace("MANY", &many);
        let source = format!(
            "export function f(x: number, on = true): any {{\n  {body}\n  return @@ && on;\n}}\n"
        );
        // The work is the same each time; a busy machine may stretch one try.
        let mut quickest = std::time::Duration::MAX;
        for _ in 0..3 {
            let begin = std::time::Instant::now();
            let read = unseen(
                &source,
                "x > 5",
                "x >= 5",
                "import { f } from \"./m\";\nit(\"c\", () => {\n  expect(f(3)).toBe(false);\n});\n",
                &["f(3)"],
            );
            quickest = quickest.min(begin.elapsed());
            assert!(read.is_none(), "{name}");
            if quickest.as_secs() < 1 {
                break;
            }
        }
        assert!(quickest.as_secs() < 1, "{name}: {quickest:?}");
    }
}

#[test]
fn each_round_of_a_loop_has_its_own_variable() {
    let source = "export function f(n: number): number[] {\n  const fs: (() => number)[] = [];\n  for (let i = 0; i < n; i++) fs.push(() => i);\n  return fs.map((g) => @@);\n}\n";
    let reads = |new: &str, test: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"c\", () => {{\n  expect({test}).toEqual([]);\n}});\n"
        );
        unseen(source, "g()", new, &test, &["f(2)"]).is_some()
    };
    // `f(2)` gives [0, 1], which no constant gives.
    assert!(!reads("2", "f(2)"));
    assert!(!reads("0", "f(2)"));
    // 0 and 1 are their own squares.
    assert!(reads("g() * g()", "f(2)"));
}

/// A file that can get hold of a prototype may have replaced a method the
/// reader stands in for. Asking about a name is not that.
#[test]
fn only_code_that_reaches_a_prototype_may_replace_a_method() -> Result<(), String> {
    let reads = |source: &str| {
        parse_on_worker(Path::new("m.ts"), source, |path, text, allocator| {
            parsed(path, text, allocator)
                .map(|program| facts::may_replace_builtins(text, &program.body))
        })
        .ok()
        .flatten()
        .ok_or_else(|| format!("not read: {source}"))
    };
    for harmless in [
        "// prototype pollution\nexport const f = (s: string) => s.trim();",
        "const none = Object.getPrototypeOf({}) as object;\nexport const f = (s: string) => s in none;",
        "export const f = (k: string) => k === \"__proto__\";",
        "it(\"drops __proto__ keys\", () => { f(\"__proto__=1; Path=/\"); });",
    ] {
        assert!(!reads(harmless)?, "{harmless}");
    }
    for reaching in [
        "String.prototype.trim = () => \"\";",
        "String[\"prototype\"].trim = () => \"\";",
        "const key = \"prototype\";\nString[key].trim = () => \"\";",
        "const { prototype } = String;\nprototype.trim = () => \"\";",
        "const p = Object.getPrototypeOf(\"\");\np.trim = () => \"\";",
        "const p = Object.getPrototypeOf({});\np.toString = () => \"\";",
        "const p = Object.getPrototypeOf({});\npatch(p);\nexport const f = (s: string) => s in p;",
        "export const p = Object.getPrototypeOf({});",
        "const p = Object.getPrototypeOf({});\nexport { p };",
        "let p = Object.getPrototypeOf({});\nexport const f = (s: string) => s in p;",
        "const o: any = \"\";\no.__proto__.trim = () => \"\";",
        "eval(\"String.prototype.trim = () => 1\");",
        "eval(`String['prototype'].trim = () => 1`);",
    ] {
        assert!(reads(reaching)?, "{reaching}");
    }
    Ok(())
}
