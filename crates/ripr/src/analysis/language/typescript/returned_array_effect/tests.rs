use super::guards::{TestFile, edit_stays_in_code, module_text_is_plain};
use super::*;

const FLAT: &str = "export function build(a: string): string[] {\n  const result: string[] = [];\n  result.push(a);\n  return result;\n}\n";

fn module_is_plain(source: &str) -> bool {
    module_text_is_plain(Path::new("src/m.ts"), source, "build", 3)
}

/// Whether the owner body of `source` is read, and what it returns for `"x"`.
fn run(source: &str) -> Option<Value> {
    let source = source.to_string();
    parse_on_worker(Path::new("src/m.ts"), "", move |file, _, allocator| {
        let source = allocator.alloc_str(&source);
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        let function = owner_function(&parsed.program, "build")?;
        run_owner(&function, "build", &[Value::Text("x".to_string())])
    })
    .ok()
    .flatten()
}

fn owner(body: &str) -> String {
    format!(
        "export function build(a: string): string[] {{\n  const result: string[] = [];\n{body}\n  return result;\n}}\n"
    )
}

fn list(items: &[&str]) -> Value {
    Value::List(
        items
            .iter()
            .map(|item| Value::Text(item.to_string()))
            .collect(),
    )
}

#[test]
fn block_scoped_bindings_are_evaluated() {
    assert_eq!(run(FLAT), Some(list(&["x"])));
    let looped = owner("  for (const c of [\"z\"]) {\n    result.push(c);\n  }\n  result.push(a);");
    assert_eq!(run(&looped), Some(list(&["z", "x"])));
}

#[test]
fn bindings_javascript_scopes_differently_are_refused() {
    for body in [
        "  for (var a of [\"z\"]) {\n  }\n  result.push(a);",
        "  if (a === \"q\") {\n    var a = \"z\";\n  }\n  result.push(a);",
        "  for (let a of [\"z\"]) {\n  }\n  result.push(a);",
        "  {\n    result.push(a);\n    const a = \"z\";\n  }",
        "  const build = \"z\";\n  result.push(a);",
        "  const [b] = [a];\n  result.push(b);",
        "  result.push(a);\n  if (a === \"q\") {\n    function other() {}\n  }",
        "  result.push(a);\n  if (a === \"q\") {\n    a = \"z\";\n  }",
        "  outer: for (const c of [a]) {\n    result.push(c);\n  }",
        "  result.push(arguments[0]);",
        "  result.push(eval(\"a\"));",
    ] {
        assert_eq!(run(&owner(body)), None, "{body}");
    }
    let defaulted = FLAT.replace("a: string)", "a: string = \"q\")");
    assert_eq!(run(&defaulted), None);
    let hoisted = FLAT.replace(
        "  return result;\n",
        "  return result;\n  function build(b: string): string[] {\n    return [b];\n  }\n",
    );
    assert_eq!(run(&hoisted), None);
}

#[test]
fn pushed_text_counts_against_the_allocation_budget() {
    // Every `t` stores ten copies of 1000 bytes, far inside the step budget.
    let grown = |rounds: usize| {
        owner(&format!(
            "  const big = \"{}\";\n  for (const c of \"{}\".split(\",\")) {{\n    const t: string[] = [];\n    t.push(big, big, big, big, big, big, big, big, big, big);\n  }}\n  result.push(a);",
            "y".repeat(1_000),
            vec!["c"; rounds].join(",")
        ))
    };
    assert_eq!(run(&grown(100)), Some(list(&["x"])));
    assert_eq!(run(&grown(500)), None);
    let doubled = owner(&format!(
        "  const s0 = [\"{}\"];\n  const s1 = [...s0, ...s0];\n  for (const c of result) {{\n  }}\n  result.push(a);\n  for (const c of result) {{\n    result.push(c, c);\n  }}",
        "y".repeat(1_000)
    ));
    assert_eq!(run(&doubled), None);
}

#[test]
fn a_module_that_writes_the_owner_or_reaches_hidden_code_is_refused() {
    assert!(module_is_plain(FLAT));
    for tail in [
        "build = (() => [\"x\"]) as typeof build;\n",
        "build ||= (() => [\"x\"]) as typeof build;\n",
        "[build] = [(() => [\"x\"]) as typeof build];\n",
        "({ build } = { build: (() => [\"x\"]) as typeof build });\n",
        "for (build of [] as (typeof build)[]) {}\n",
        "String[\"prototype\"].trim = () => \"\";\n",
        "eval(\"build = null\");\n",
        "new Function(\"return 1\")();\n",
        "exports.build = () => [\"x\"];\n",
        "module.exports = { build: () => [\"x\"] };\n",
    ] {
        assert!(!module_is_plain(&format!("{FLAT}{tail}")), "{tail}");
    }
    let assigned = "function build(a: string): string[] { return [a]; }\nexports.build =\n(a: string): string[] => {\n  return build(a);\n};\n";
    assert!(!module_text_is_plain(
        Path::new("src/m.ts"),
        assigned,
        "build",
        4
    ));
}

/// The first test of a test file and its first assertion.
fn extracted(body: &str) -> Option<(TypeScriptTest, TypeScriptAssertion, Option<TestFile>)> {
    let source =
        format!("import {{ build }} from \"../src/m\";\ntest(\"t\", () => {{\n{body}\n}});\n");
    let file = Path::new("test/m.test.ts");
    let test = super::super::tests_extract::extract_tests(file, &source)
        .into_iter()
        .next()?;
    let assertion = test.assertions.first()?.clone();
    Some((test, assertion, TestFile::parse(file, &source)))
}

const ASSERT: &str = "expect(build(\"x\")).toStrictEqual([\"x\"]);";

fn always_runs(body: &str) -> Option<bool> {
    let (test, assertion, file) = extracted(body)?;
    Some(file?.always_runs(&test, &assertion))
}

#[test]
fn only_a_direct_statement_of_the_test_body_always_runs() {
    assert_eq!(always_runs(ASSERT), Some(true));
    for body in [
        format!("const slow = false;\nif (slow) {{\n  {ASSERT}\n}}"),
        format!("for (const v of []) {{\n  {ASSERT}\n}}"),
        format!("if (process.env.NOPE) return;\n{ASSERT}"),
        format!("try {{\n  {ASSERT}\n}} catch {{}}"),
        format!("[].forEach(() => {{\n  {ASSERT}\n}});"),
        format!("false && {ASSERT}"),
    ] {
        assert_ne!(always_runs(&body), Some(true), "{body}");
    }
}

#[test]
fn a_test_file_that_redefines_equality_is_not_read() {
    for head in [
        "expect.extend({});",
        "expect[\"extend\"]({});",
        "expect.addEqualityTesters([]);",
        "expect.addSnapshotSerializer({});",
        "Array.prototype.push = () => 0;",
    ] {
        let source = format!("{head}\ntest(\"t\", () => {{\n  {ASSERT}\n}});\n");
        assert!(
            TestFile::parse(Path::new("test/m.test.ts"), &source).is_none(),
            "{head}"
        );
    }
}

#[test]
fn a_local_the_test_mentions_a_third_time_is_not_the_owner_result() {
    let untouched = |mutation: &str| {
        let body =
            format!("const got = build(\"x\");\n{mutation}\nexpect(got).toStrictEqual([\"x\"]);");
        extracted(&body).map(|(test, assertion, _)| call_or_untouched_local(&test, &assertion))
    };
    assert_eq!(untouched(""), Some(true));
    for mutation in ["got.length = 0;", "got[1] = \"x\";", "got.pop();"] {
        assert_eq!(untouched(mutation), Some(false), "{mutation}");
    }
}

#[test]
fn a_shared_array_is_charged_for_every_copy_of_it() {
    // Four levels of 200 references: 1.6e9 leaves from 800 stored items.
    let mut body = "  const a0 = a;\n".to_string();
    for level in 1..=4 {
        let below = format!("a{}", level - 1);
        body.push_str(&format!(
            "  const a{level} = [{}];\n",
            vec![below; 200].join(", ")
        ));
    }
    body.push_str("  result.push(a4);");
    let started = std::time::Instant::now();
    assert_eq!(run(&owner(&body)), None);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn an_edit_of_a_line_inside_a_string_or_comment_is_refused() {
    let edit = |source: &str, line: usize, old: &str| {
        edit_stays_in_code(Path::new("src/m.ts"), source, line, old)
    };
    assert!(edit(FLAT, 3, "  result.push(a.slice(0));"));
    let template = owner("  result.push(`p\n   q`); result.push(a);");
    assert!(!edit(&template, 4, "   q`); result.push(a.slice(0));"));
    assert!(!edit(&template, 3, "  result.push(`P"));
    let comment = owner("  /* p\n  */ result.push(a);");
    assert!(!edit(&comment, 4, "  */ result.push(a.slice(0));"));
    // The old module does not parse, or its old line opens a string.
    assert!(!edit(FLAT, 3, "  result.push(a;"));
    assert!(!edit(FLAT, 3, "  result.push(a); `"));
}
