//! The reader against the results JavaScript gives (Node 22), and the inputs
//! it must refuse.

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
        (r#""abc"[1]"#, r#""b""#),
        (r#""abc"[5]"#, "undefined"),
        ("+true", "1"),
        (r#"-"3""#, "-3"),
        ("(0.1 + 0.2)", "0.30000000000000004"),
        ("1 / 3", "0.3333333333333333"),
        ("1e21 > 1", "true"),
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
        ("7 % -3", "1"),
        ("-7 % 3", "-1"),
        (r#"1 + "2""#, r#""12""#),
        ("`a${1 + 1}-${null}`", r#""a2-null""#),
        ("1 + true", "2"),
        ("1 + null", "1"),
        (r#""a" + undefined"#, r#""aundefined""#),
        ("({ a: { b: 1 } })?.a?.b", "1"),
        ("(null)?.a.b.c", "undefined"),
        ("({ a: null }).a?.b", "undefined"),
        ("((a, b = a + 1) => b)(1, undefined)", "2"),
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
        "((n) => { while (n < 1) { n = n + 1; } return n; })(0)",
        "\"a\".trim()",
        "[1].map((x) => x)",
        "Math.max(1, 2)",
        "/a/.test(\"a\")",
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
            old_source: source.replace("@@", old),
            new_source: source.replace("@@", new),
            old_line: span(old)?,
            new_line: span(new)?,
        },
        vec![ObservingFile {
            path: PathBuf::from("m.test.ts"),
            source: test.to_string(),
            receivers: Vec::new(),
            defaults: Vec::new(),
            observed: observations,
        }],
    )
}

#[test]
fn an_unseen_edit_comes_with_a_call_that_tells_the_versions_apart() -> Result<(), String> {
    let unseen = unseen(
        "export function f(s: string) {\n  return @@;\n}\n",
        "s === \"a\" || s === \"b\"",
        "s === \"a\" || s === \"b\" || s === \"c\"",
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

/// `Boolean(..)` reads like `!!(..)`, unless a file gives the name another
/// meaning (#21991).
#[test]
fn a_boolean_call_is_read_like_a_double_negation() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let blind = |source: &str, top: &str, observed: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\n{top}it(\"t\", () => {{ expect({observed}).toBe(true); }});\n"
        );
        unseen(source, "n + 1", "n * 2", &test, &[observed]).is_some()
    };
    assert!(blind(source, "", "!!(f(1) === 2)"));
    assert!(blind(source, "", "Boolean(f(1) === 2)"));
    assert!(blind(source, "", "Boolean(f(1) === 2 && f(1) < 3)"));
    assert!(blind(source, "", "!Boolean(f(1) === 9)"));
    assert!(!blind(source, "", "Boolean(f(2) === 3)"));
    assert!(!blind(
        source,
        "const Boolean = (v: any) => log(v);\n",
        "Boolean(f(1) === 2)"
    ));
    let own = format!("import {{ Boolean }} from \"./own\";\n{source}");
    // The test file's `Boolean` is still the built-in; the owner's is not.
    assert!(blind(&own, "", "Boolean(f(1) === 2)"));
    let calls_own = own.replace("@@", "Boolean(n) ? @@ : 0");
    assert!(!blind(&calls_own, "", "!!(f(1) === 2)"));
    let calls = source.replace("@@", "Boolean(n) ? @@ : 0");
    assert!(blind(&calls, "", "!!(f(1) === 2)"));
    // The name in another scope does not stop a check that never calls it.
    let echo = "function echo(Boolean: any) { return Boolean; }\n";
    let beside = format!("{echo}{source}");
    assert!(blind(&beside, "", "!!(f(1) === 2)"));
    assert!(blind(source, echo, "!!(f(1) === 2)"));
    assert!(blind(&beside, "", "Boolean(f(1) === 2)"));
    assert!(!blind(source, echo, "Boolean(f(1) === 2)"));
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

/// Calls that never end, or whose values grow without end, over the tested
/// input or one near it. Each reading must stop by itself, with no answer.
const RUNAWAY: [(&str, &str); 5] = [
    (
        "const g = (n: number): number => g(n + 1); g(0);",
        "calls itself",
    ),
    (
        "const g = (n: number): number => (n < 2 ? n : g(n - 1) + g(n - 2)); g(60);",
        "calls itself twice",
    ),
    (
        "const g = (a: any, n: number): any => (n > 0 ? g([a, a], n - 1) : [a] === [a]); g([], 60);",
        "nests a list in itself twice",
    ),
    (
        "const g = (s: string): any => g(s + s); g('ab');",
        "doubles a text",
    ),
    (
        "const g = (n: number): any => (n > 0 ? [g(n - 1), { MANY }, g(n - 1)] : 0); g(20);",
        "builds wide objects",
    ),
];

#[test]
fn a_runaway_call_ends_the_reading() {
    for (body, name) in RUNAWAY {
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
fn two_returned_functions_are_not_read_as_a_difference() {
    let differ = |old: &str, new: &str| {
        results_differ(
            OwnerVersions {
                file: PathBuf::from("m.ts"),
                name: "f".to_string(),
                old_source: old.to_string(),
                new_source: new.to_string(),
                old_line: 0..old.len() as u32,
                new_line: 0..new.len() as u32,
            },
            &["11".to_string()],
        )
    };
    let source = |operator: &str, value: &str| {
        format!("export function f(x: number) {{ return x {operator} 10 ? {value} : 0; }}")
    };
    let versions = |value: &str| differ(&source(">", value), &source(">=", value));
    assert_eq!(versions("1"), Some(false));
    assert_eq!(versions("(() => 1)"), None);
    // Chai's `equal(0)` passes for `-0`.
    let signed = differ(&source("===", "-0"), &source(">=", "-0"));
    assert_eq!(signed, Some(false));
    assert_eq!(versions("{ run: () => 1 }"), None);
    assert_eq!(differ(&source("===", "1"), &source(">=", "1")), Some(true));
    // `toEqual` passes for both results.
    let arms = |first: &str, second: &str| {
        let source = |operator: &str| {
            format!(
                "export function f(x: number) {{ return x {operator} 11 ? {first} : {second}; }}"
            )
        };
        differ(&source(">"), &source(">="))
    };
    assert_eq!(arms("{ a: 1, b: 2 }", "{ b: 2, a: 1 }"), Some(false));
    assert_eq!(arms("{ a: 1, b: undefined }", "{ a: 1 }"), Some(false));
    assert_eq!(arms("{ a: 1, b: null }", "{ a: 1 }"), Some(true));
    assert_eq!(arms("[1, { a: 1 }]", "[1, { a: 2 }]"), Some(true));
    // Another function of the file can hand out the inner object.
    let limits = |held: &str, read: &str| {
        let source = |operator: &str| {
            format!(
                "const c = {held}; export function f(x: number) {{ return x {operator} c.{read}; }}"
            )
        };
        differ(&source(">"), &source(">="))
    };
    assert_eq!(limits("{ lim: 11 }", "lim"), Some(true));
    assert_eq!(limits("{ inner: { lim: 11 } }", "inner.lim"), None);
}
