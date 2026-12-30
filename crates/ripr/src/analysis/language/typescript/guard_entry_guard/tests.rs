#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

const SOURCE: &str = "export function price(qty: number, coupon?: string) {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = total / 3;\n  } else if (qty > 100) {\n    total = 0;\n  } else {\n    total += 1;\n  }\n  return total;\n}\n";

fn at(line: usize, text: &str) -> Option<Vec<GuardCondition>> {
    enclosing_conditions(SOURCE, 1, line, text)
}

#[test]
fn reads_then_else_if_and_else_arms() {
    let then = at(4, "total = total / 3;")
        .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
    assert_eq!(then, Some(vec!["coupon === 'HALF'".to_string()]));
    let else_if =
        at(6, "total = 0;").map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
    assert_eq!(
        else_if,
        Some(vec![
            "!(coupon === 'HALF')".to_string(),
            "qty > 100".to_string()
        ])
    );
    let else_arm =
        at(8, "total += 1;").map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
    assert_eq!(
        else_arm,
        Some(vec![
            "!(coupon === 'HALF')".to_string(),
            "!(qty > 100)".to_string()
        ])
    );
    // Unguarded lines have no conditions.
    assert_eq!(at(2, "let total = qty * 10;"), None);
    assert_eq!(at(10, "return total;"), None);
}

fn inputs<'a>(
    arguments: &'a [String],
    params: &'a [String],
    defaults: &'a [bool],
) -> CallInputs<'a> {
    CallInputs {
        owner_source: SOURCE,
        params,
        defaults,
        options: &[],
        arguments,
        test_file: Path::new("f.test.ts"),
    }
}

#[test]
fn evaluates_literal_calls_against_guards() {
    let params = vec!["qty".to_string(), "coupon".to_string()];
    let defaults = parameter_defaults(SOURCE, &params).unwrap_or_default();
    assert_eq!(defaults, vec![false, false]);
    let then = at(4, "total = total / 3;").unwrap_or_default();
    let missing = vec!["2".to_string()];
    assert!(call_excludes_arm(
        &inputs(&missing, &params, &defaults),
        &then
    ));
    let wrong = vec!["2".to_string(), "'NONE'".to_string()];
    assert!(call_excludes_arm(
        &inputs(&wrong, &params, &defaults),
        &then
    ));
    let entering = vec!["2".to_string(), "'HALF'".to_string()];
    assert!(!call_excludes_arm(
        &inputs(&entering, &params, &defaults),
        &then
    ));
    let computed = vec!["2".to_string(), "pick()".to_string()];
    assert!(!call_excludes_arm(
        &inputs(&computed, &params, &defaults),
        &then
    ));
    // The else arm is excluded by the entering call and not the other.
    let else_arm = at(8, "total += 1;").unwrap_or_default();
    assert!(call_excludes_arm(
        &inputs(&entering, &params, &defaults),
        &else_arm
    ));
    assert!(!call_excludes_arm(
        &inputs(&wrong, &params, &defaults),
        &else_arm
    ));
}

#[test]
fn a_defaulted_parameter_is_not_assumed_undefined() {
    let source =
        "function f(a: number, b = 'X') {\n  if (b === 'Y') {\n    a = 1;\n  }\n  return a;\n}\n";
    let params = vec!["a".to_string(), "b".to_string()];
    let defaults = parameter_defaults(source, &params).unwrap_or_default();
    assert_eq!(defaults, vec![false, true]);
    let arms = enclosing_conditions(source, 1, 3, "a = 1;").unwrap_or_default();
    let call = vec!["1".to_string()];
    let inputs = CallInputs {
        owner_source: source,
        params: &params,
        defaults: &defaults,
        options: &[],
        arguments: &call,
        test_file: Path::new("f.test.ts"),
    };
    assert!(!call_excludes_arm(&inputs, &arms));
}

#[test]
fn loose_coercion_and_unreadable_syntax_never_exclude() {
    let params = vec!["x".to_string()];
    let defaults = vec![false];
    for (guard, argument) in [
        ("x == 1", "'1'"),
        ("x.length > 2", "other"),
        ("check(x)", "1"),
        ("x === other", "1"),
        ("x > 'a'", "1"),
        ("x === 1 || x.y", "2"),
    ] {
        let source = "function f(x) {\n  return x;\n}\n";
        let arguments = vec![argument.to_string()];
        let call = CallInputs {
            owner_source: source,
            params: &params,
            defaults: &defaults,
            options: &[],
            arguments: &arguments,
            test_file: Path::new("f.test.ts"),
        };
        let arms = vec![GuardCondition {
            text: guard.to_string(),
            want: true,
            entry_prefix: None,
            early_exit: false,
            ..GuardCondition::default()
        }];
        assert!(!call_excludes_arm(&call, &arms), "{guard} with {argument}");
    }
    // Definite exclusions.
    for (guard, argument) in [
        ("x === 1", "2"),
        ("x > 5", "3"),
        ("!x", "1"),
        ("x === 'a' && y", "'b'"),
        // The length of a text literal argument is read (#17978).
        ("x.length > 2", "'a'"),
    ] {
        let source = "function f(x) {\n  return x;\n}\n";
        let arguments = vec![argument.to_string()];
        let call = CallInputs {
            owner_source: source,
            params: &params,
            defaults: &defaults,
            options: &[],
            arguments: &arguments,
            test_file: Path::new("f.test.ts"),
        };
        let arms = vec![GuardCondition {
            text: guard.to_string(),
            want: true,
            entry_prefix: None,
            early_exit: false,
            ..GuardCondition::default()
        }];
        assert!(call_excludes_arm(&call, &arms), "{guard} with {argument}");
    }
}

/// Like `excludes` for a plain `(x)` parameter list.
fn excludes_plain(source: &str, line: usize, text: &str, arguments: &[&str]) -> bool {
    excludes_plain_in("f.test.ts", source, line, text, arguments)
}

fn excludes_plain_in(
    file: &str,
    source: &str,
    line: usize,
    text: &str,
    arguments: &[&str],
) -> bool {
    let params = vec!["x".to_string()];
    let Some(defaults) = parameter_defaults(source, &params) else {
        return false;
    };
    let Some(arms) = enclosing_conditions(source, 1, line, text) else {
        return false;
    };
    let arguments: Vec<String> = arguments.iter().map(|a| a.to_string()).collect();
    let call = CallInputs {
        owner_source: source,
        params: &params,
        defaults: &defaults,
        options: &[],
        arguments: &arguments,
        test_file: Path::new(file),
    };
    call_excludes_arm(&call, &arms)
}

#[test]
fn typeof_and_array_is_array_read_literal_argument_shapes() {
    let array = "function f(x) {\n  if (Array.isArray(x)) {\n    a();\n  }\n  if (typeof x === 'number') {\n    b();\n  }\n  if (typeof x !== 'object') {\n    c();\n  }\n  if ('number' === typeof x) {\n    d();\n  }\n  if (typeof x == 'number') {\n    e();\n  }\n  if (!Array.isArray(x)) {\n    g();\n  }\n}\n";
    // (line, text, argument, excluded)
    for (line, text, argument, expected) in [
        (3, "a();", "5", true),
        (3, "a();", "'s'", true),
        (3, "a();", "{ a: 1 }", true),
        (3, "a();", "null", true),
        (3, "a();", "undefined", true),
        (3, "a();", "() => 1", true),
        (3, "a();", "[1]", false),
        (3, "a();", "[]", false),
        (3, "a();", "make()", false),
        (3, "a();", "[1][0]", false),
        (3, "a();", "[1].concat(y)", false),
        (3, "a();", "y", false),
        (6, "b();", "{}", true),
        (6, "b();", "[1]", true),
        (6, "b();", "'5'", true),
        (6, "b();", "5", false),
        (6, "b();", "make()", false),
        (9, "c();", "{}", true),
        (9, "c();", "null", true),
        (9, "c();", "5", false),
        (9, "c();", "x => x", false),
        (9, "c();", "async (a) => a", false),
        (9, "c();", "(a, b) => a + b", false),
        (9, "c();", "x ? a : (b) => c", false),
        (12, "d();", "{}", true),
        (12, "d();", "5", false),
        // Loose `==` against `typeof` stays unreadable.
        (15, "e();", "{}", false),
        (18, "g();", "[1]", true),
        (18, "g();", "5", false),
        // A non-literal argument must not read as an array: a wrong
        // `Shape::Array` would exclude `g()` here.
        (18, "g();", "[1][0]", false),
        (18, "g();", "[1].concat(y)", false),
        (18, "g();", "[1] as any", false),
        (18, "g();", "{}.a", false),
        (18, "g();", "make()", false),
        (18, "g();", "y", false),
        // A non-literal must not read as an object or a function: a
        // wrong shape would exclude `b()` (`typeof x === 'number'`).
        (6, "b();", "{}.a", false),
        (6, "b();", "{}[0]", false),
        (6, "b();", "(x) + 1", false),
        (6, "b();", "x ? a : (b) => c", false),
        (6, "b();", "foo(x => x)", false),
    ] {
        assert_eq!(
            excludes_plain(array, line, text, &[argument]),
            expected,
            "{text} on line {line} with {argument}"
        );
    }
    // A local that may shadow `Array` makes `Array.isArray` unreadable.
    for shadow in [
        "const Array = makeArray();",
        "const { Array } = o;",
        "Array.isArray = Boolean;",
        "Array.isArray ??= Boolean;",
        "delete Array.isArray;",
    ] {
        let shadowed = format!(
            "function f(x) {{\n  {shadow}\n  if (Array.isArray(x)) {{\n    a();\n  }}\n}}\n"
        );
        assert!(!excludes_plain(&shadowed, 4, "a();", &["5"]), "{shadow}");
    }
    // The same body without the shadow excludes, so the row above
    // discriminates the shadow check.
    for read in [
        "const y = makeArray();",
        "const y = Array.isArray == f;",
        "const y = Array.from(z);",
    ] {
        let unshadowed =
            format!("function f(x) {{\n  {read}\n  if (Array.isArray(x)) {{\n    a();\n  }}\n}}\n");
        assert!(excludes_plain(&unshadowed, 4, "a();", &["5"]), "{read}");
    }
    let typed =
        "function f(x: Array<number> | number) {\n  if (Array.isArray(x)) {\n    a();\n  }\n}\n";
    assert!(excludes_plain(typed, 3, "a();", &["5"]));
    // A body that rebinds the parameter is not read.
    let rebound = "function f(x) {\n  x = [1];\n  if (Array.isArray(x)) {\n    a();\n  }\n}\n";
    assert!(!excludes_plain(rebound, 4, "a();", &["5"]));
    // A missing argument is `undefined`; a defaulted one is unknown.
    let plain = "function f(x) {\n  if (typeof x === 'number') {\n    a();\n  }\n}\n";
    assert!(excludes_plain(plain, 3, "a();", &[]));
    let defaulted = "function f(x = 1) {\n  if (typeof x === 'string') {\n    a();\n  }\n}\n";
    assert!(!excludes_plain(defaulted, 3, "a();", &[]));
    assert!(!excludes_plain(defaulted, 3, "a();", &["undefined"]));
}

#[test]
fn grouped_typeof_keeps_strict_comparison_only_at_operand_depth_limit() {
    for depth in [0, 1, 2, MAX_DEPTH, MAX_DEPTH + 1] {
        let grouped = format!("{}typeof x{}", "(".repeat(depth), ")".repeat(depth));
        for (expression, expected) in [
            (format!("{grouped} == 'number'"), false),
            (format!("'object' != {grouped}"), false),
            (format!("{grouped} === 'number'"), depth <= MAX_DEPTH),
            (format!("'object' !== {grouped}"), depth <= MAX_DEPTH),
        ] {
            let source = format!("function f(x) {{\n  if ({expression}) {{\n    a();\n  }}\n}}\n");
            assert_eq!(
                excludes_plain(&source, 3, "a();", &["{}"]),
                expected,
                "depth {depth}, expression {expression}"
            );
        }
    }
}

#[test]
fn spread_undefined_default_precedence_and_crlf_never_exclude() {
    let params = vec!["qty".to_string(), "coupon".to_string()];
    let defaults = parameter_defaults(SOURCE, &params).unwrap_or_default();
    let then = at(4, "total = total / 3;").unwrap_or_default();
    // A spread shifts positions: `price(...a)` may carry the coupon.
    let spread = vec!["...a".to_string()];
    assert!(!call_excludes_arm(
        &inputs(&spread, &params, &defaults),
        &then
    ));
    // An explicit `undefined` applies a default.
    let source = "function price(qty, coupon = 'HALF') {\n  if (coupon === 'HALF') {\n    qty = 1;\n  }\n}\n";
    let defaulted = parameter_defaults(source, &params).unwrap_or_default();
    assert_eq!(defaulted, vec![false, true]);
    let arms = enclosing_conditions(source, 1, 3, "qty = 1;").unwrap_or_default();
    let explicit = vec!["2".to_string(), "undefined".to_string()];
    let call = CallInputs {
        owner_source: source,
        params: &params,
        defaults: &defaulted,
        options: &[],
        arguments: &explicit,
        test_file: Path::new("f.test.ts"),
    };
    assert!(!call_excludes_arm(&call, &arms));
    // Precedence and ternaries are unreadable.
    for guard in [
        "!x === false",
        "x === 1 && y ? 1 : 2",
        "x === 1 ? true : false",
    ] {
        let arguments = vec!["2".to_string()];
        let p = vec!["x".to_string()];
        let d = vec![false];
        let call = CallInputs {
            owner_source: "function f(x) {\n  return x;\n}\n",
            params: &p,
            defaults: &d,
            options: &[],
            arguments: &arguments,
            test_file: Path::new("f.test.ts"),
        };
        assert!(
            !call_excludes_arm(
                &call,
                &[GuardCondition {
                    text: guard.to_string(),
                    want: true,
                    entry_prefix: None,
                    early_exit: false,
                    ..GuardCondition::default()
                }]
            ),
            "{guard}"
        );
    }
    // CRLF text and a line that opens with `}` are refused.
    let crlf = SOURCE.replace('\n', "\r\n");
    assert_eq!(
        enclosing_conditions(&crlf, 1, 4, "total = total / 3;"),
        None
    );
    assert_eq!(
        enclosing_conditions(SOURCE, 1, 5, "} else if (qty > 100) {"),
        None
    );
    // `Array<string>= []` is a default.
    let generic = vec!["a".to_string()];
    assert_eq!(
        parameter_defaults("function f(a: Array<string>= []) {}", &generic),
        Some(vec![true])
    );
}

#[test]
fn braces_and_ifs_in_strings_and_comments_do_not_open_blocks() {
    let source = "function f(x: number) {\n  const s = \"if (x === 1) {\"; // }\n  /* if (x === 2) { */\n  total = 1;\n  if (x === 3) {\n    total = 2;\n  }\n}\n";
    assert_eq!(enclosing_conditions(source, 1, 4, "total = 1;"), None);
    let arms = enclosing_conditions(source, 1, 6, "total = 2;").unwrap_or_default();
    assert_eq!(arms.len(), 1);
    assert_eq!(arms[0].text, "x === 3");
}

#[test]
fn only_framework_and_owner_calls_are_readable() {
    let allowed = ["price", "expect"];
    let ns = vec!["pricing".to_string()];
    assert!(calls_only_allowed(
        "expect(price(2)).not.toBe(20); await price(3, 'A'); pricing.price(1);",
        &allowed,
        &ns
    ));
    for refused in [
        "expect(price(2)).toBe(20); expect(check('HALF')).toBe(1);",
        "run(price);",
        "expect(price(2)).toBe(20); h.check('HALF');",
        "cart.checkout('HALF');",
        "a.b.checkout('HALF');",
    ] {
        assert!(!calls_only_allowed(refused, &allowed, &ns), "{refused}");
    }
}

#[test]
fn a_string_test_on_a_literal_argument_is_read() {
    // #20152: `startsWith` / `endsWith` / `includes` with a literal needle on a
    // parameter bound to a literal string. `Some(true)` means the call
    // provably leaves the guarded arm closed.
    let params = vec!["input".to_string(), "other".to_string()];
    let excluded = |condition: &str, arguments: &[&str]| {
        let source = format!(
            "function f(input: string, other: string) {{\n  if ({condition}) {{\n    return input;\n  }}\n}}\n"
        );
        let defaults = parameter_defaults(&source, &params).unwrap_or_default();
        let arguments: Vec<String> = arguments.iter().map(|a| (*a).to_string()).collect();
        let arms = enclosing_conditions(&source, 1, 3, "    return input;").unwrap_or_default();
        assert_eq!(arms.len(), 1, "{condition}");
        call_excludes_arm(
            &CallInputs {
                owner_source: &source,
                params: &params,
                defaults: &defaults,
                options: &[],
                arguments: &arguments,
                test_file: Path::new("f.test.ts"),
            },
            &arms,
        )
    };
    let http = ["\"http://a.com\"", "\"\""];
    let data = ["\"data:x\"", "\"\""];
    for (condition, closed, open) in [
        ("input.startsWith(\"data:\")", http, data),
        ("input.startsWith('data:')", http, data),
        ("input.endsWith(\":x\")", http, data),
        ("input.includes(\"ta:\")", http, data),
        ("!input.startsWith(\"http\")", http, data),
        ("input.startsWith(\"data:\") === true", http, data),
        (
            "input.startsWith(\"data:\") || input.startsWith(\"blob:\")",
            http,
            data,
        ),
        // One false conjunct closes the arm whatever the other holds.
        ("input.startsWith(\"data:\") && isOk(other)", http, data),
    ] {
        assert!(excluded(condition, &closed), "{condition}");
        assert!(!excluded(condition, &open), "{condition}");
    }
    // Nothing here is provably closed, so the verdict is left alone.
    for condition in [
        "input.startsWith(\"data:\", 5)",
        "input.startsWith(other)",
        "input.includes(1)",
        "input.startsWith(`${other}:`)",
        "input.startsWith(\"\\x64ata:\")",
        "input.startsWith(\"data\" + \":\")",
        "input?.startsWith(\"data:\")",
        "input!.startsWith(\"data:\")",
        "input.toLowerCase().startsWith(\"data:\")",
        "input.startsWith(\"data:\").valueOf()",
        "input.indexOf(\"data:\") === 0",
        "/^data:/.test(input)",
        "isData(input)",
        "other.value.startsWith(\"data:\")",
        "input.startsWith(\"data:\") || isOk(other)",
    ] {
        assert!(!excluded(condition, &http), "{condition}");
    }
    // Arguments the reader cannot bind to a string.
    for argument in [
        "url",
        "`${scheme}://a`",
        "\"http\" + \"://a\"",
        "\"\\x64ata:x\"",
        "[\"http://a\"]",
        "null",
        "7",
        "...args",
    ] {
        assert!(
            !excluded("input.startsWith(\"data:\")", &[argument, "\"\""]),
            "{argument}"
        );
    }
}

#[test]
fn a_string_test_on_a_rewritten_parameter_is_not_read() {
    let source = "function f(input: string) {\n  input += \",\";\n  if (input.endsWith(\",\")) {\n    return input;\n  }\n}\n";
    let params = vec!["input".to_string()];
    let defaults = parameter_defaults(source, &params).unwrap_or_default();
    let arms = enclosing_conditions(source, 1, 4, "    return input;").unwrap_or_default();
    assert_eq!(arms.len(), 1);
    let arguments = vec!["\"a\"".to_string()];
    assert!(!call_excludes_arm(
        &CallInputs {
            owner_source: source,
            params: &params,
            defaults: &defaults,
            options: &[],
            arguments: &arguments,
            test_file: Path::new("f.test.ts"),
        },
        &arms,
    ));
}

#[test]
fn comparison_boundaries_precedence_nullish_and_octal() {
    let params = vec!["a".to_string()];
    let defaults = vec![false];
    let src = "function f(a) {\n  return a;\n}\n";
    let excludes = |guard: &str, argument: &str| {
        let arguments = vec![argument.to_string()];
        let call = CallInputs {
            owner_source: src,
            params: &params,
            defaults: &defaults,
            options: &[],
            arguments: &arguments,
            test_file: Path::new("f.test.ts"),
        };
        call_excludes_arm(
            &call,
            &[GuardCondition {
                text: guard.to_string(),
                want: true,
                entry_prefix: None,
                early_exit: false,
                ..GuardCondition::default()
            }],
        )
    };
    assert!(!excludes("a >= 5", "5"));
    assert!(excludes("a > 5", "5"));
    assert!(!excludes("a <= 5", "5"));
    assert!(excludes("a < 5", "5"));
    // `&&` binds tighter than `||`: `a===1 || (a===2 && a===3)` holds for 1.
    assert!(!excludes("a === 1 || a === 2 && a === 3", "1"));
    assert!(excludes("a === 1 || a === 2 && a === 3", "2"));
    // `??` is unreadable.
    assert!(!excludes("a ?? 1", "undefined"));
    assert!(!excludes("a === 10", "010"));
}

#[test]
fn indexed_and_parenthesized_receivers_are_not_readable() {
    let allowed = ["price", "expect"];
    let ns: Vec<String> = Vec::new();
    for refused in [
        "helpers[0].run('HALF');",
        "(cart).checkout('HALF');",
        "other(1).run('HALF');",
    ] {
        assert!(!calls_only_allowed(refused, &allowed, &ns), "{refused}");
    }
    assert!(calls_only_allowed(
        "expect(price(2)).resolves.toBe(1);",
        &allowed,
        &ns
    ));
}

#[test]
fn comments_before_if_do_not_shift_the_condition_text() {
    let cond = |source: &str, line: usize, text: &str| {
        enclosing_conditions(source, 1, line, text)
            .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
    };
    for lead in [
        "// 0",
        "// note: 0",
        "// legacy note",
        "/* 0 */",
        "/* a\n b */",
    ] {
        let source =
            format!("function f(x) {{\n  {lead}\n  if (x === 'HALF') {{\n    x = 2;\n  }}\n}}\n");
        let line = source
            .lines()
            .position(|l| l.trim() == "x = 2;")
            .map_or(0, |p| p + 1);
        assert_eq!(
            cond(&source, line, "x = 2;"),
            Some(vec!["x === 'HALF'".to_string()]),
            "{lead}"
        );
        let chain = format!(
            "function f(x) {{\n  if (x === 1) {{\n    x = 5;\n  }} {lead}\n  else if (x === 'B') {{\n    x = 2;\n  }}\n}}\n"
        );
        let line = chain
            .lines()
            .position(|l| l.trim() == "x = 2;")
            .map_or(0, |p| p + 1);
        assert_eq!(
            cond(&chain, line, "x = 2;"),
            Some(vec!["!(x === 1)".to_string(), "x === 'B'".to_string()]),
            "{lead}"
        );
    }
}

#[test]
fn mock_module_loaders_and_call_result_chains_are_unreadable() {
    let allowed = ["price", "expect"];
    let ns: Vec<String> = Vec::new();
    for refused in [
        "expect(jest.requireActual('../src/checkout').half()).toBe(15);",
        "expect(vi.requireMock('x').half()).toBe(1);",
        "jest.createMockFromModule('x').run();",
        "jest.requireActual('x').run('HALF');",
        "price(2).toFixed(2);",
    ] {
        assert!(!calls_only_allowed(refused, &allowed, &ns), "{refused}");
    }
    for readable in [
        "jest.fn().mockReturnValue(1);",
        "jest.spyOn(console, 'log');",
        "vi.useFakeTimers();",
        "expect(price(2)).toBe(20);",
    ] {
        assert!(calls_only_allowed(readable, &allowed, &ns), "{readable}");
    }
}

#[test]
fn deeply_nested_conditions_give_up() {
    let params = vec!["a".to_string()];
    let defaults = vec![false];
    let src = "function f(a) {\n  return a;\n}\n";
    let nested = format!("{}a === 2{}", "(".repeat(200), ")".repeat(200));
    let arguments = vec!["1".to_string()];
    let call = CallInputs {
        owner_source: src,
        params: &params,
        defaults: &defaults,
        options: &[],
        arguments: &arguments,
        test_file: Path::new("f.test.ts"),
    };
    assert!(!call_excludes_arm(
        &call,
        &[GuardCondition {
            text: nested,
            want: true,
            entry_prefix: None,
            early_exit: false,
            ..GuardCondition::default()
        }]
    ));
}

#[test]
fn bracket_indexed_calls_are_unreadable() {
    let allowed = ["price", "expect"];
    let ns = vec!["pricing".to_string()];
    for refused in [
        "expect(pricing['price'](3, 'HALF')).toBe(15);",
        "const k = 'price'; pricing[k](3, 'HALF');",
        "pricing [ 'price' ] (3);",
    ] {
        assert!(!calls_only_allowed(refused, &allowed, &ns), "{refused}");
    }
    assert!(calls_only_allowed(
        "expect([1, 2]).toEqual([1, 2]);",
        &allowed,
        &ns
    ));
}

#[test]
fn owner_references_count_only_code_words() {
    let masked = ts_mask_literals_and_comments(
        "expect(price(2)).toBe(20); price /* c */ (3); priced(1); \"price(9)\";",
    );
    assert_eq!(owner_reference_count(&masked, "price"), 2);
    assert_eq!(owner_reference_count(&masked, ""), 0);
}

#[test]
fn only_the_outer_registration_root_reads_as_test() {
    let allowed = ["price", "expect", "test"];
    let ns: Vec<String> = Vec::new();
    for (registration, readable) in [
        ("t('p', () => { expect(price(2)).toBe(20); });", true),
        ("t.only('p', () => { expect(price(2)).toBe(20); });", true),
        ("t('p', () => { t('inner', () => {}); });", false),
        ("t('p', () => { helper(2); });", false),
    ] {
        let rewritten = registration_root_as_test(registration);
        assert!(rewritten.starts_with("test"), "{rewritten}");
        assert_eq!(
            calls_only_allowed(&rewritten, &allowed, &ns),
            readable,
            "{registration}"
        );
    }
    assert_eq!(registration_root_as_test("(x)"), "(x)");
}

#[test]
fn nested_methods_and_comments_inside_conditions() {
    // An object-method shorthand has its own `coupon` parameter.
    let shadow = "function price(qty, coupon) {\n  const o = {\n    run(coupon) {\n      if (coupon === 'HALF') {\n        qty = 1;\n      }\n    },\n  };\n  return qty;\n}\n";
    assert_eq!(enclosing_conditions(shadow, 1, 5, "qty = 1;"), None);
    // `if` / `for` / `while` headers are not methods.
    assert!(!body_declares_methods(SOURCE));
    // Comments inside the parentheses do not reach the condition text.
    let source = "function f(x) {\n  if (x === 1 /* one */ || // two\n      x === 2) {\n    x = 0;\n  }\n}\n";
    let arms = enclosing_conditions(source, 1, 4, "x = 0;").unwrap_or_default();
    assert_eq!(arms.len(), 1);
    assert!(
        !arms[0].text.contains("/*") && !arms[0].text.contains("//"),
        "{}",
        arms[0].text
    );
    assert!(arms[0].text.contains("x === 1") && arms[0].text.contains("x === 2"));
}

#[test]
fn annotated_methods_getters_and_async_methods_shadow_parameters() {
    let check = |method: &str| {
        let source = format!(
            "function price(qty: number, coupon?: string): number {{\n  const o = {{\n    {method}\n      if (coupon === 'HALF') {{\n        qty = 1;\n      }}\n    }},\n  }};\n  return qty;\n}}\n"
        );
        assert!(body_declares_methods(&source), "{method}");
        assert_eq!(
            enclosing_conditions(&source, 1, 5, "qty = 1;"),
            None,
            "{method}"
        );
    };
    for method in [
        "run(coupon: string): void {",
        "get v(): number {",
        "async run(coupon: string): Promise<void> {",
        "run(coupon: string): Map<string, number> {",
        "run(coupon: string): () => void {",
        "get v(): (() => void) {",
        "async run(c: string): Promise<(x: number) => void> {",
        "run(c: string): (A | B)[] {",
        "run(c: string): [number, () => void] {",
    ] {
        check(method);
    }
    // No length cap on the annotation.
    check(&format!("run(c: string): {}B {{", "A | ".repeat(120)));
}

const OPTIONS: &str = "export function run(items, { preserveOrder = true, limit = Infinity, mode: kind = 'fast' } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n  if (kind === 'slow') {\n    c();\n  }\n  if (limit > 3) {\n    d();\n  }\n}\n";

/// Whether a call with `arguments` provably keeps the arm that holds
/// `text` (on `line` of `source`) closed.
fn excludes(source: &str, line: usize, text: &str, arguments: &[&str]) -> bool {
    let Some(shapes) = parameter_shapes(source) else {
        return false;
    };
    let Some(arms) = enclosing_conditions(source, 1, line, text) else {
        return false;
    };
    let arguments: Vec<String> = arguments.iter().map(|a| a.to_string()).collect();
    let call = CallInputs {
        owner_source: source,
        params: &shapes.names,
        defaults: &shapes.defaults,
        options: &shapes.options,
        arguments: &arguments,
        test_file: Path::new("f.test.ts"),
    };
    call_excludes_arm(&call, &arms)
}

/// #21149: code written without semicolons reads the same conditions.
#[test]
fn semicolon_free_statements_read_the_same_conditions() {
    let conditions = |source: &str, line: usize, text: &str| {
        enclosing_conditions(source, 1, line, text)
            .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
    };
    let sources = [
        SOURCE,
        "function run(qty, coupon) {\n  let total = qty * 10;\n  if (coupon === 'HALF')\n    total = total / 3;\n  return total;\n}\n",
        "function run(qty, coupon) {\n  let total = qty * 10;\n  log(qty);\n  if (coupon === 'HALF') {\n    total = 1;\n  } else if (qty > 100)\n    total = 2;\n  else\n    total = 3;\n  return total;\n}\n",
        "function run(a, b) {\n  const names = [a, b];\n  const text = 'x';\n  if (a &&\n    b) {\n    a = 1;\n  }\n  return a;\n}\n",
        "function run(qty, s) {\n  let total = qty * 10;\n  if (s === 'H' && qty > 1) {\n    log(total);\n    total = total / 2;\n  }\n  return total;\n}\n",
        "function run(items, flag) {\n  let n = 0;\n  for (const item of items) {\n    n += item;\n  }\n  if (flag) {\n    n = 0;\n  }\n  return n;\n}\n",
        // A braced arm that ends in a return after another statement.
        "function run(a, skip) {\n  let t = 0;\n  if (skip) {\n    log(skip);\n    return 0;\n  }\n  if (a === 1) {\n    t = 2;\n  }\n  return t;\n}\n",
        // An early return and a loop that is a braceless arm's body.
        "function run(xs, skip) {\n  let t = 0;\n  if (skip) return 0;\n  if (xs.length > 0)\n    for (const x of xs) {\n      t += x;\n    }\n  return t;\n}\n",
        "function run(a, skip) {\n  let t = 0;\n  log(a);\n  if (skip) return 0;\n  if (a === 1) {\n    t = 2;\n  }\n  return t;\n}\n",
    ];
    let mut guarded = 0;
    for source in sources {
        let bare = source.replace(";\n", "\n");
        assert_ne!(bare, source);
        for (index, line) in source.lines().enumerate() {
            let with = conditions(source, index + 1, line);
            let without = conditions(&bare, index + 1, line.trim_end_matches(';'));
            assert_eq!(without, with, "line {} of {source}", index + 1);
            guarded += usize::from(with.is_some());
        }
    }
    assert!(guarded >= 10, "{guarded} guarded lines compared");
}

/// #21961: a bare `return` ends its statement at the line break, so the guard
/// it closes is one early exit and not the head of the `if` below it.
#[test]
fn a_bare_return_ends_its_statement_at_the_line_break() {
    let conditions = |guard: &str| {
        let source = format!(
            "function pick(a, opts) {{\n  {guard}\n  if (a === 1) {{\n    a = 2\n  }}\n  return a\n}}\n"
        );
        let line = source.lines().position(|line| line.trim() == "a = 2")?;
        enclosing_conditions(&source, 1, line + 1, "a = 2")
            .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
    };
    let guarded = Some(vec!["!(!opts)".to_string(), "a === 1".to_string()]);
    for guard in [
        "if (!opts) return",
        "if (!opts)\n    return",
        "if (!opts) return // done",
        "if (!opts) return /* a */",
        // The comment's line break ends the statement: `0` is not returned.
        "if (!opts) return /*\n  */ 0",
        "if (!opts) return\n  `t`.trim()",
        "if (!opts) return\n  [a].pop()",
        "if (!opts) return\n  ;[a].pop()",
        "if (!opts) {\n    log(a)\n    return\n  }",
        "log(a.return)\n  if (!opts) return",
        // Text after the bare `return` is never reached; the arm still exits.
        "if (!opts) {\n    return\n    null\n  }",
        "if (!opts) {\n    return\n    cleanup()\n  }",
        "if (!opts) {\n    return\n    `t`\n  }",
        "if (!opts) {\n    return\n    (a)\n  }",
    ] {
        assert_eq!(conditions(guard), guarded, "{guard}");
    }
    // A member or a longer name that ends in `return` is not the keyword, so
    // the `(` line below it continues its statement.
    for name in [
        "a.return",
        "a?.return",
        "a.\n  return",
        "doreturn",
        "$return",
    ] {
        assert!(!ends_in_bare_return(name), "{name}");
    }
    for name in ["return", "if (a) return", "x\n  return"] {
        assert!(ends_in_bare_return(name), "{name}");
    }
    // A `return` under a nested head or in a callback does not leave the arm.
    for arm in [
        "if (a)\n      return\n    log(a)",
        "if (a) log(a)\n    else\n      return\n    log(a)",
        "xs.map(() => {\n      return\n    })\n    log(a)",
        // The word on its own line of JSX text is not a statement.
        "a = <p>Items you may\n      return\n      within 30 days</p>",
    ] {
        let guard = format!("if (!opts) {{\n    {arm}\n  }}");
        assert_eq!(
            conditions(&guard),
            Some(vec!["a === 1".to_string()]),
            "{arm}"
        );
    }
    // An `if` arm that ends in `++`, `--` or a regex does not hide the guard
    // above it.
    for arm in ["a++", "a--", "s = /x/", "s = /x/g"] {
        for exit in ["return", "return;", "throw opts"] {
            let guard = format!("if (!opts) {exit}\n  if (a > 5) {arm}");
            assert_eq!(
                conditions(&guard),
                Some(vec!["!(!opts)".to_string()]),
                "{guard}"
            );
        }
    }
}

/// #21149: a line break ends a statement only where the text before it is
/// complete; anything else keeps the whole segment, which reads no condition.
#[test]
fn a_line_break_that_leaves_a_statement_open_reads_nothing() {
    let conditions = |source: &str, line: usize, text: &str| {
        enclosing_conditions(source, 1, line, text)
            .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
    };
    for open in [
        "if (a)",
        "for (const x of xs)",
        "while (a)",
        "do",
        "x = a +",
        "x = a,",
        "typeof",
        "const f = () =>",
        "x = /re/",
        "(a, b)",
        "i++",
    ] {
        let source = format!(
            "function run(a, b, xs, x, i) {{\n  {open}\n  if (b === 1) {{\n    a = 1\n  }}\n  return a\n}}\n"
        );
        assert_eq!(conditions(&source, 4, "a = 1"), None, "{open}");
    }
    // Complete statements before the head: a name, a call, a member call, a
    // literal, an index, and a member named like a keyword.
    for closed in [
        "let t = a",
        "log(a)",
        "a.b.c(1, (2))",
        "const s = 'x'",
        "const s = `x`",
        "const y = xs[0]",
        "const y = a.in",
        "if (a) log(a)",
    ] {
        let source = format!(
            "function run(a, b, xs, x, i) {{\n  {closed}\n  if (b === 1) {{\n    a = 1\n  }}\n  return a\n}}\n"
        );
        assert_eq!(
            conditions(&source, 4, "a = 1"),
            Some(vec!["b === 1".to_string()]),
            "{closed}"
        );
    }
    // Inside a switch clause the statements still share a segment, so the
    // inner guard is left out and only the clause is read.
    let clause = "function run(m, b) {\n  switch (m) {\n    case 'a':\n      foo()\n      if (b) {\n        bar()\n      }\n  }\n}\n";
    assert_eq!(
        conditions(clause, 6, "bar()"),
        Some(vec!["m === 'a'".to_string()])
    );
}

#[test]
fn reads_destructured_options_parameters() {
    let shapes = parameter_shapes(OPTIONS).map(|s| (s.names, s.defaults, s.options.len()));
    assert_eq!(
        shapes,
        Some((
            vec!["items".to_string(), String::new()],
            vec![false, true],
            1
        ))
    );
    // Annotated by name, arrow, and async forms read the same list.
    for source in [
        "function f(a, { x = 1 }: Opts = {}) {\n  if (x) {\n    y();\n  }\n}\n",
        "const f = ({ x = 1 } = {}) => {\n  if (x) {\n    y();\n  }\n};\n",
        "export default async function f({ x = 1 } = {}) {\n  if (x) {\n    y();\n  }\n}\n",
    ] {
        assert!(parameter_shapes(source).is_some(), "{source}");
    }
    // Rest, decorators, type-literal annotations, other defaults and a
    // plain list are not options shapes.
    for source in [
        "function f({ x }, ...rest) {\n  if (x) {\n    y();\n  }\n}\n",
        "@Dec() f({ x } = {}) {\n  if (x) {\n    y();\n  }\n}\n",
        "function f({ x }: { x: number } = {}) {\n  if (x) {\n    y();\n  }\n}\n",
        "function f({ x } = defaults) {\n  if (x) {\n    y();\n  }\n}\n",
        "function f({ [k]: x } = {}) {\n  if (x) {\n    y();\n  }\n}\n",
        "function f(a, b) {\n  if (a) {\n    y();\n  }\n}\n",
    ] {
        assert!(parameter_shapes(source).is_none(), "{source}");
    }
}

#[test]
fn option_defaults_and_literal_objects_decide_the_guard() {
    // `else` arm of `if (preserveOrder)`: closed whenever preserveOrder
    // is truthy, which is the default.
    let else_arm = |args: &[&str]| excludes(OPTIONS, 5, "b();", args);
    assert!(else_arm(&["[]"]));
    assert!(else_arm(&["[]", "undefined"]));
    assert!(else_arm(&["[]", "{}"]));
    assert!(else_arm(&["[]", "{ limit: 2 }"]));
    assert!(else_arm(&["[]", "{ preserveOrder: true }"]));
    assert!(else_arm(&["[]", "{ preserveOrder: undefined }"]));
    assert!(else_arm(&["[]", "{ 'preserveOrder': 1 }"]));
    assert!(!else_arm(&["[]", "{ preserveOrder: false }"]));
    assert!(!else_arm(&["[]", "{ preserveOrder: 0 }"]));
    assert!(!else_arm(&["[]", "{ preserveOrder: null }"]));
    // Unreadable objects may set the key.
    assert!(!else_arm(&["[]", "opts"]));
    assert!(!else_arm(&["[]", "null"]));
    assert!(!else_arm(&["[]", "{ preserveOrder }"]));
    assert!(!else_arm(&["[]", "{ preserveOrder: pick() }"]));
    assert!(!else_arm(&["[]", "{ ...base }"]));
    assert!(!else_arm(&["[]", "{ limit: 1, ...base }"]));
    assert!(!else_arm(&["[]", "{ ['preserve' + 'Order']: false }"]));
    assert!(!else_arm(&[
        "[]",
        "{ get preserveOrder() { return false; } }"
    ]));
    assert!(!else_arm(&["[]", "{ preserveOrder() { return false; } }"]));
    assert!(!else_arm(&[
        "[]",
        "{ preserveOrder: true, preserveOrder: false }"
    ]));
    assert!(!else_arm(&[
        "[]",
        "{ limit: 2 } + { preserveOrder: false }"
    ]));
    // `then` arm: closed only when the call turns the option off.
    let then_arm = |args: &[&str]| excludes(OPTIONS, 3, "a();", args);
    assert!(then_arm(&["[]", "{ preserveOrder: false }"]));
    assert!(!then_arm(&["[]"]));
    assert!(!then_arm(&["[]", "{}"]));
    // A renamed property reads through its local name.
    let slow = |args: &[&str]| excludes(OPTIONS, 8, "c();", args);
    assert!(slow(&["[]"]));
    assert!(slow(&["[]", "{ mode: 'fast' }"]));
    assert!(!slow(&["[]", "{ mode: 'slow' }"]));
    assert!(!slow(&["[]", "{ mode: pick() }"]));
    // A default the reader cannot evaluate is unknown when omitted.
    let large = |args: &[&str]| excludes(OPTIONS, 11, "d();", args);
    assert!(large(&["[]", "{ limit: 1 }"]));
    assert!(!large(&["[]"]));
    assert!(!large(&["[]", "{ limit: 9 }"]));
    // Without `= {}` an omitted options argument throws, so nothing is
    // known about the arm.
    let strict = "function run(items, { preserveOrder = true }) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(!excludes(strict, 5, "b();", &["[]"]));
    assert!(excludes(strict, 5, "b();", &["[]", "{}"]));
}

#[test]
fn signature_and_literal_shapes_that_misplace_the_options_position_are_refused() {
    let generic = "function run(cb: Array<(x: number) => void>, { preserveOrder = true } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    let shapes =
        parameter_shapes(generic).map(|s| s.options.iter().map(|o| o.index).collect::<Vec<_>>());
    assert_eq!(shapes, Some(vec![1]));
    assert!(
        parameter_shapes("function run(a: Array<number, { x = 1 } = {}) {\n  a();\n}\n").is_none()
    );
    let this_param = "function run(this: void, { preserveOrder = true } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(parameter_shapes(this_param).is_none());
    let this_arg = "function run(thisArg, { preserveOrder = true } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(parameter_shapes(this_arg).is_some());
    let flag = "function run(items, { preserveOrder = true } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(excludes(
        flag,
        5,
        "b();",
        &["[]", "{ preserveOrder: true }"]
    ));
    assert!(!excludes(
        flag,
        5,
        "a();",
        &["[]", "{ preserveOrder: true }"]
    ));
    assert!(!excludes(
        flag,
        5,
        "a();",
        &["[]", "{ 'preserve\\x4Frder': false }"]
    ));
    assert!(!excludes(
        flag,
        5,
        "a();",
        &["[]", "{ __proto__: { preserveOrder: false } }"]
    ));
    assert!(excludes(
        flag,
        5,
        "b();",
        &["[]", "{ nested: { preserveOrder: false } }"]
    ));
    // Inherited members and later defaults that assign are not read.
    let inherited = "function run(items, { toString = false } = {}) {\n  if (toString) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(!excludes(inherited, 5, "a();", &["[]", "{}"]));
    let assigning = "function run(items, { flag = true, other = (flag = false) } = {}) {\n  if (flag) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(!excludes(assigning, 5, "b();", &["[]", "{}"]));
    assert!(parameter_shapes(assigning).is_none());
}

#[test]
fn braceless_arms_read_their_head_and_nothing_else() {
    let conditions = |source: &str, line: usize, text: &str| {
        enclosing_conditions(source, 1, line, text)
            .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
    };
    let plain = "function run(qty, coupon) {\n  let total = qty * 10;\n  if (coupon === 'HALF')\n    total = total / 3;\n  return total;\n}\n";
    assert_eq!(
        conditions(plain, 4, "total = total / 3;"),
        Some(vec!["coupon === 'HALF'".to_string()])
    );
    // The statement after the arm is no longer under it.
    assert_eq!(conditions(plain, 5, "return total;"), None);
    let chain = "function run(qty, coupon) {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = 1;\n  } else if (qty > 100)\n    total = 2;\n  else\n    total = 3;\n  return total;\n}\n";
    assert_eq!(
        conditions(chain, 6, "total = 2;"),
        Some(vec![
            "!(coupon === 'HALF')".to_string(),
            "qty > 100".to_string()
        ])
    );
    // An `else` after a braceless arm has no known head to invert, so it
    // keeps only the enclosing conditions.
    let bare_else = "function run(qty, coupon) {\n  if (coupon === 'HALF')\n    qty = 1;\n  else\n    qty = 2;\n  return qty;\n}\n";
    assert_eq!(conditions(bare_else, 5, "qty = 2;"), None);
    // A loop head or nested braceless `if` reads no condition of its own.
    let looped = "function run(items, flag) {\n  for (const item of items)\n    flag = item;\n  return flag;\n}\n";
    assert_eq!(conditions(looped, 3, "flag = item;"), None);
    let nested = "function run(a, b) {\n  if (a)\n    if (b)\n      a = 1;\n  return a;\n}\n";
    assert_eq!(conditions(nested, 4, "a = 1;"), None);
    // A second statement on the line is not the arm's body.
    let two = "function run(qty, coupon) {\n  let total = qty * 10;\n  if (coupon === 'HALF')\n    total = total / 2; total += 2;\n  return total;\n}\n";
    assert_eq!(conditions(two, 4, "total = total / 2; total += 2;"), None);
    // A continued condition is not a head.
    let continued = "function run(a, b) {\n  if (a &&\n    b)\n    a = 1;\n  return a;\n}\n";
    assert_eq!(
        conditions(continued, 4, "a = 1;"),
        Some(vec!["a &&\n    b".to_string()])
    );
}

#[test]
fn switch_clauses_read_a_lone_case_label_and_nothing_else() {
    let conditions = |source: &str, line: usize, text: &str| {
        enclosing_conditions(source, 1, line, text)
            .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
    };
    let source = "function run(mode, qty) {\n  let total = qty;\n  switch (mode) {\n    case 'half':\n      total = total / 2;\n      break;\n    case 'double':\n      total = total * 2;\n      break;\n    case 'a':\n    case 'b':\n      total = 0;\n      break;\n    case 'c':\n      qty = 1;\n    case 'd':\n      total = 9;\n      break;\n    default:\n      total = 7;\n  }\n  return total;\n}\n";
    assert_eq!(
        conditions(source, 5, "total = total / 2;"),
        Some(vec!["mode === 'half'".to_string()])
    );
    // The second clause follows a `break`.
    assert_eq!(
        conditions(source, 8, "total = total * 2;"),
        Some(vec!["mode === 'double'".to_string()])
    );
    // Stacked labels are an OR, a fall-through clause is entered from the
    // clause above, and `default` is the complement: none is read.
    assert_eq!(conditions(source, 12, "total = 0;"), None);
    assert_eq!(conditions(source, 17, "total = 9;"), None);
    assert_eq!(conditions(source, 20, "total = 7;"), None);
    // A label on the changed line opens a clause the scan has not seen.
    assert_eq!(conditions(source, 7, "case 'double':"), None);
    // A braced clause and a clause nested in an `if` keep both conditions.
    let braced = "function run(mode, flag) {\n  let total = 1;\n  switch (mode) {\n    case 1: {\n      if (flag) {\n        total = 2;\n      }\n      break;\n    }\n    case 2:\n      total = 3;\n      break;\n  }\n  return total;\n}\n";
    assert_eq!(
        conditions(braced, 6, "total = 2;"),
        Some(vec!["mode === 1".to_string(), "flag".to_string()])
    );
    // A clause after a braced clause may be entered by falling through.
    assert_eq!(conditions(braced, 11, "total = 3;"), None);
    // A computed discriminant or non-literal label reads nothing.
    let computed = "function run(mode, other) {\n  let total = 1;\n  switch (mode + 1) {\n    case 'x':\n      total = 2;\n      break;\n  }\n  switch (mode) {\n    case other:\n      total = 3;\n      break;\n  }\n  return total;\n}\n";
    assert_eq!(conditions(computed, 5, "total = 2;"), None);
    assert_eq!(conditions(computed, 10, "total = 3;"), None);
}

#[test]
fn semicolon_free_clauses_share_a_segment_and_read_nothing() {
    let body = |text: &str, line: usize, changed: &str| {
        let source = format!("function run(m, t) {{\n  switch (m) {{\n{text}  }}\n}}\n");
        enclosing_conditions(&source, 1, line, changed)
    };
    assert_eq!(
        body(
            "    case 'a':\n      foo()\n    case 'b':\n      bar()\n",
            6,
            "bar()"
        ),
        None
    );
    assert_eq!(
        body(
            "    case 'a':\n      break\n    case 'b':\n      bar()\n",
            6,
            "bar()"
        ),
        None
    );
    assert_eq!(
        body(
            "    case 'a':\n      break;\n    case 'b':\n      foo()\n    case 'c':\n      bar();\n",
            8,
            "bar();"
        ),
        None
    );
    assert_eq!(
        body(
            "    case 'a':\n      break\n    default:\n      t = 3;\n",
            6,
            "t = 3;"
        ),
        None
    );
    // One semicolon-free clause with a single label is still read.
    let single = body("    case 'a':\n      bar()\n", 4, "bar()")
        .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
    assert_eq!(single, Some(vec!["m === 'a'".to_string()]));
}

#[test]
fn a_reassigned_or_shadowed_option_local_is_not_read() {
    let reassigned = "function run(items, { preserveOrder = true } = {}) {\n  preserveOrder = !items;\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(!excludes(reassigned, 5, "b();", &["[]"]));
    let shadowed = "function run(items, { preserveOrder = true } = {}) {\n  const preserveOrder = items.length;\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(!excludes(shadowed, 5, "b();", &["[]"]));
}

/// The evaluator reads `undefined` as a literal before it looks up a binding,
/// so a parameter of that name leaves every guard unread (#17978).
#[test]
fn a_parameter_named_like_a_literal_word_never_excludes() {
    let source = "function f(undefined) {\n  if (undefined !== 0) return undefined;\n  throw new Error('nope');\n}\n";
    let defaults = vec![false];
    let arguments = vec!["0".to_string()];
    for name in ["undefined", "NaN", "Infinity"] {
        let params = vec![name.to_string()];
        let call = CallInputs {
            owner_source: source,
            params: &params,
            defaults: &defaults,
            options: &[],
            arguments: &arguments,
            test_file: Path::new("f.test.ts"),
        };
        let arms = vec![GuardCondition {
            text: format!("{name} !== 0"),
            want: false,
            entry_prefix: None,
            early_exit: true,
            ..GuardCondition::default()
        }];
        assert!(!call_excludes_arm(&call, &arms), "{name}");
    }
    // A guard on an ordinary name is read: `0 !== 1` holds, so the call takes
    // the early exit.
    let params = vec!["b".to_string()];
    let call = CallInputs {
        owner_source: "function f(b) {\n  if (b !== 0) return b;\n  throw new Error('nope');\n}\n",
        params: &params,
        defaults: &defaults,
        options: &[],
        arguments: &arguments,
        test_file: Path::new("f.test.ts"),
    };
    let arms = vec![GuardCondition {
        text: "b !== 1".to_string(),
        want: false,
        entry_prefix: None,
        early_exit: true,
        ..GuardCondition::default()
    }];
    assert!(call_excludes_arm(&call, &arms));
}

#[test]
fn a_for_of_head_over_one_identifier_reads_as_a_length_test() {
    for (head, iterated) in [
        ("for (const x of xs)", Some("xs")),
        ("for (let x of xs)", Some("xs")),
        ("for  ( const  x  of  xs )", Some("xs")),
        ("for (const [a, b] of xs)", None),
        ("for (const x of xs.items)", None),
        ("for (const x of load())", None),
        ("for (const x in xs)", None),
        ("for (const x of x)", None),
        ("for (x of xs)", None),
        ("for await (const x of xs)", None),
        ("for (let i = 0; i < xs.length; i++)", None),
        ("forEach (const x of xs)", None),
        ("if (xs)", None),
    ] {
        assert_eq!(for_of_parameter(head), iterated, "{head}");
    }
    let source = "function f(xs) {\n  let t = 0;\n  for (const x of xs) {\n    t += x;\n  }\n  return t;\n}\n";
    let conditions = enclosing_conditions(source, 1, 4, "    t += x;").unwrap_or_default();
    let [head] = conditions.as_slice() else {
        assert_eq!(conditions.len(), 1, "one loop head: {conditions:?}");
        return;
    };
    assert_eq!(head.text, "xs.length > 0");
    assert_eq!(head.display(), "for (const x of xs)");
}

#[test]
fn a_braced_loop_under_a_braceless_if_reads_both_conditions() {
    // #20152 case 3: the loop is the one statement of a braceless `if`, so
    // the changed line needs the `if` to hold and the array to be non-empty.
    for (source, line) in [
        (
            "function sum(xs) {\n  let t = 0;\n  if (xs) for (const x of xs) {\n    t += x * 2;\n  }\n  return t;\n}\n",
            4,
        ),
        (
            "function sum(xs) {\n  let t = 0;\n  if (xs)\n    for (const x of xs) {\n      t += x * 2;\n    }\n  return t;\n}\n",
            5,
        ),
    ] {
        let text = source.lines().nth(line - 1).unwrap_or_default();
        let conditions = enclosing_conditions(source, 1, line, text).unwrap_or_default();
        let texts: Vec<&str> = conditions.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["xs", "xs.length > 0"], "{source}");
        let params = vec!["xs".to_string()];
        let defaults = vec![false];
        for (argument, excluded) in [("[]", true), ("[1]", false)] {
            let arguments = vec![argument.to_string()];
            let call = CallInputs {
                owner_source: source,
                params: &params,
                defaults: &defaults,
                options: &[],
                arguments: &arguments,
                test_file: Path::new("f.test.ts"),
            };
            assert_eq!(
                call_excludes_arm(&call, &conditions),
                excluded,
                "{argument}"
            );
        }
    }
    // A non-loop statement after the `if` head is still not read.
    let source = "function sum(xs) {\n  let t = 0;\n  if (xs) t = 1;\n  return t;\n}\n";
    let conditions = enclosing_conditions(source, 1, 3, "  if (xs) t = 1;").unwrap_or_default();
    assert!(conditions.is_empty(), "{conditions:?}");
}

#[test]
fn only_object_keys_in_value_position_are_blanked() {
    for (text, references) in [
        ("price({ price: 4 })", 1),
        ("price({ a: 1, price: 4 })", 1),
        ("price([{ price: 4 }])", 1),
        ("const o = { price: 4 }; price(o)", 1),
        ("price({ nested: { price: 4 } })", 1),
        // A shorthand, a value, a ternary arm, a typed parameter and a
        // label keep their mention.
        ("price({ price })", 2),
        ("price({ f: price })", 2),
        ("price(c ? price : other)", 2),
        ("each((a, price: number) => price(a))", 2),
        ("() => { price: for (;;) { break price; } }", 2),
        ("c ? { price: 1 } : 2", 1),
    ] {
        let blanked = blank_object_keys(text, "price");
        assert_eq!(blanked.len(), text.len(), "{text}");
        assert_eq!(
            owner_reference_count(&blanked, "price"),
            references,
            "{text}"
        );
    }
}

#[test]
fn a_labeled_if_head_reads_its_condition() {
    // #20152 case 4: `out: if (vip) { return "vip"; }` guards its arm like
    // the unlabeled `if`.
    let source = "export function tier(p: number, vip: boolean): string {\n  out: if (vip) {\n    return \"vip\";\n  }\n  return \"base\" + p;\n}\n";
    let conditions = enclosing_conditions(source, 1, 3, "    return \"vip\";")
        .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
    assert_eq!(conditions, Some(vec!["vip".to_string()]));
    // A label on a plain block names no guard.
    let blocked = "export function tier(p: number, vip: boolean): string {\n  out: {\n    return \"vip\";\n  }\n}\n";
    assert_eq!(
        enclosing_conditions(blocked, 1, 3, "    return \"vip\";"),
        None
    );
}

#[test]
fn only_a_plain_member_read_off_a_parameter_is_blanked() {
    for (text, references) in [
        ("return item.price;", 0),
        ("return item.price * item.count;", 0),
        ("return other.price;", 1),
        ("return item.price(null);", 1),
        ("return a.item.price;", 1),
        ("return item?.price;", 1),
        ("return item.prices;", 0),
        ("return price(item);", 1),
    ] {
        let blanked = blank_parameter_members(text, "price", &["item"]);
        assert_eq!(
            owner_reference_count(&blanked, "price"),
            references,
            "{text}"
        );
    }
}

/// #18637: an array literal whose commas the splitter cannot place takes its
/// length from the parser, so a length guard on it reads the real count.
#[test]
fn an_array_length_counts_elements_and_not_commas() {
    let source = "function f(x) {\n  if (x.length > 2) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    // (argument, then arm excluded, else arm excluded). A counted array
    // excludes exactly one arm; an unread one excludes neither. A plain
    // comma split miscounts the generic, regex, comment, escaped quote and
    // nested template rows.
    let rows = [
        ("[1, 2]", true, false),
        ("['a,b', 2]", true, false),
        ("[[1, 2, 3], 4]", true, false),
        ("[f(1, 2), 4]", true, false),
        ("[{ a: 1, b: 2 }, 4]", true, false),
        ("[]", true, false),
        ("[1, 2, 3]", false, true),
        ("[new Map<string, number>(), 1]", true, false),
        ("[new Map<string, number>(), 1, 2]", false, true),
        ("[/,/, 1]", true, false),
        ("[/'/, 1]", true, false),
        ("[/,/, 1, 2]", false, true),
        ("[a / b, c / d]", true, false),
        ("[1 /* , */, 2]", true, false),
        ("[1, // one, two\n 2]", true, false),
        ("['a\\',b', 'c']", true, false),
        ("['a\\',b', 'c', 2]", false, true),
        ("[`${`a,b`}`, 2]", true, false),
        ("[<T,>(x: T) => x, 1]", true, false),
        ("[await ready, new Set<string>(), 'a\\n']", false, true),
        ("[...a, /,/]", false, false),
        ("[/,/, , 2]", false, false),
        ("[/,/, 1", false, false),
        ("[...a, 2]", false, false),
        ("[1, , 2]", false, false),
    ];
    let wrong: Vec<String> = rows
        .iter()
        .filter_map(|(argument, then_arm, else_arm)| {
            let read = (
                excludes_plain(source, 3, "a();", &[argument]),
                excludes_plain(source, 5, "b();", &[argument]),
            );
            (read != (*then_arm, *else_arm)).then(|| format!("{argument}: {read:?}"))
        })
        .collect();
    assert_eq!(wrong, Vec::<String>::new());
    // The file decides what `<` opens: a type argument list in TypeScript, a
    // comparison in JavaScript, an element in JSX.
    for (file, argument, then_arm, else_arm) in [
        ("f.test.ts", "[make<a, b>(c), 1]", true, false),
        ("f.test.js", "[make<a, b>(c), 1]", false, true),
        ("f.test.tsx", "[<li>a, b</li>, <br />]", true, false),
        ("f.test.ts", "[<li>a, b</li>, <br />]", false, false),
    ] {
        assert_eq!(
            (
                excludes_plain_in(file, source, 3, "a();", &[argument]),
                excludes_plain_in(file, source, 5, "b();", &[argument]),
            ),
            (then_arm, else_arm),
            "{argument} in {file}"
        );
    }
}

/// #18637: a template literal holding a raw CRLF is one character shorter
/// in JS than its source text, so it is not a readable literal.
#[test]
fn a_template_literal_holding_a_carriage_return_is_not_read() {
    assert_eq!(parse_literal("`a\nb`"), Some(Lit::Str("a\nb".to_string())));
    assert_eq!(parse_literal("`a\r\nb`"), None);
    // `a\nb` has length 3, so `x.length > 3` is closed; counting the
    // CRLF spelling as 4 would wrongly close the `else` arm instead.
    let source = "function f(x) {\n  if (x.length > 3) {\n    a();\n  } else {\n    b();\n  }\n}\n";
    assert!(excludes_plain(source, 3, "a();", &["`a\nb`"]));
    assert!(!excludes_plain(source, 5, "b();", &["`a\nb`"]));
    assert!(!excludes_plain(source, 3, "a();", &["`a\r\nb`"]));
    assert!(!excludes_plain(source, 5, "b();", &["`a\r\nb`"]));
}

/// #18637: the throw after `if (n !== 0) return n;` is read through the
/// prior exit's condition, which the line needs false.
#[test]
fn a_throw_after_a_nonzero_return_reads_the_prior_exit() {
    let source = "function f(x) {\n  if (x !== 0) return x;\n  throw new Error('zero');\n}\n";
    let conditions = enclosing_conditions(source, 1, 3, "throw new Error('zero');");
    let read = conditions.as_ref().map(|conditions| {
        conditions
            .iter()
            .map(|condition| (condition.display(), condition.early_exit))
            .collect::<Vec<_>>()
    });
    assert_eq!(read, Some(vec![("!(x !== 0)".to_string(), true)]));
    // A nonzero call returns before the throw; a zero call reaches it.
    assert!(excludes_plain(
        source,
        3,
        "throw new Error('zero');",
        &["5"]
    ));
    assert!(!excludes_plain(
        source,
        3,
        "throw new Error('zero');",
        &["0"]
    ));
}

#[test]
fn string_index_reads_one_known_utf16_code_unit_of_a_stable_argument() {
    for (index, argument, excluded) in [
        ("0", "'NO'", true),
        ("0", "'HALF'", false),
        ("1", "'éH'", false),
        ("2", "'😀N'", true),
        ("2", "'😀H'", false),
        ("1", "'😀H'", false),
        ("0", "''", false),
        ("1", "'N'", false),
        ("0", "['N']", false),
        ("0", "{ 0: 'N' }", false),
        ("0", "other", false),
        ("0", r"'\x4e'", false),
        ("0", "`${name}`", false),
        ("00", "'NO'", false),
        ("+0", "'NO'", false),
        ("i", "'NO'", false),
        ("0 + 1", "'NO'", false),
        ("0", "'NO' + 'N'", false),
    ] {
        let source =
            format!("function f(x) {{\n  if (x[{index}] === 'H') {{\n    a();\n  }}\n}}\n");
        assert_eq!(
            excludes_plain(&source, 3, "a();", &[argument]),
            excluded,
            "x[{index}] with {argument}"
        );
    }
    let rebound = "function f(x) {\n  x = 'HALF';\n  if (x[0] === 'H') {\n    a();\n  }\n}\n";
    assert!(!excludes_plain(rebound, 4, "a();", &["'NO'"]));
}

#[test]
fn a_mapped_arguments_write_can_replace_the_string_before_the_guard() {
    let source =
        "function f(x) {\n  arguments[0] = 'HALF';\n  if (x[0] === 'H') {\n    a();\n  }\n}\n";
    assert!(!excludes_plain(source, 4, "a();", &["'NO'"]));
}
