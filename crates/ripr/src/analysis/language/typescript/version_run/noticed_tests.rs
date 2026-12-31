//! Which equality of a test passes on one version of the owner alone (#22921,
//! #23586), and the tests in which none is sure to. Then the ones that pass on
//! both versions although the two values differ (#22932).

use super::*;

const SIZE: &str =
    "export function f(n: number): any {\n  return n > @@ ? \"big\" : \"small\";\n}\n";

/// `owner` with `10` and with `11` in place of `@@`, and the one
/// `expect(..).matcher(..)` of `body` whose observed side starts with `seen`.
fn versions(owner: &str, body: &str, seen: &str) -> Option<(OwnerVersions, Vec<ObservingFile>)> {
    let test = format!("import {{ f }} from \"./m\";\n{body}\n");
    let start = test.find(&format!("expect({seen}"))? + "expect(".len();
    let (observed, rest) = test.get(start..)?.split_once(").to")?;
    let (matcher, rest) = rest.split_once('(')?;
    let expected = rest.split_once(");")?.0.to_string();
    let equality = match matcher {
        "Be" => Equality::Same,
        "Equal" => Equality::Content,
        "StrictEqual" => Equality::StrictContent,
        _ => return None,
    };
    let line = |limit: &str| -> Option<(String, Range<u32>)> {
        let source = owner.replace("@@", limit);
        let from = source.find("  return")?;
        let to = from + source.get(from..)?.find('\n')?;
        Some((source, u32::try_from(from).ok()?..u32::try_from(to).ok()?))
    };
    let ((old_source, old_line), (new_source, new_line)) = (line("10")?, line("11")?);
    let versions = OwnerVersions {
        file: PathBuf::from("m.ts"),
        name: "f".to_string(),
        class: None,
        old_source,
        new_source,
        before_edit: None,
        old_line,
        new_line,
        load: Box::new(|_, _| None),
    };
    let observed = Observed {
        text: observed.to_string(),
        start: Some(u32::try_from(start).ok()?),
        by_content: equality != Equality::Same,
        expected: None,
        computed: Some(expected.clone()),
        throws: false,
        equality: Some((equality, expected)),
    };
    let file = ObservingFile {
        path: PathBuf::from("m.test.ts"),
        source: test,
        receivers: Vec::new(),
        observed: vec![observed],
    };
    Some((versions, vec![file]))
}

/// Whether that equality holds on the version with `11` alone.
fn notices(owner: &str, body: &str, seen: &str) -> Option<bool> {
    let (owner, files) = versions(owner, body, seen)?;
    Some(assertion_that_notices(owner, files).is_some())
}

/// Whether the test passes on both versions as far as that equality goes, and
/// which other parts of the test the answer rests on.
fn unseen(owner: &str, body: &str, seen: &str) -> Option<Option<Vec<String>>> {
    let (owner, files) = versions(owner, body, seen)?;
    let source = files.first()?.source.clone();
    let parts = |unseen: Unseen| -> Option<Vec<String>> {
        let ran = unseen.ran.first()?.iter();
        ran.map(|part| {
            Some(
                source
                    .get(part.start as usize..part.end as usize)?
                    .to_string(),
            )
        })
        .collect()
    };
    Some(change_is_unseen(owner, files).and_then(parts))
}

fn in_a_test(body: &str) -> String {
    format!("it(\"t\", async () => {{\n  {body}\n}});")
}

#[test]
fn an_equality_that_holds_on_the_new_version_alone_notices_the_edit() {
    for (body, seen) in [
        ("expect(f(11)).toBe(\"small\");", "f"),
        (
            "for (const n of [10, 11]) {\n expect(f(n)).toBe(\"small\");\n }",
            "f",
        ),
        (
            "[10, 11].forEach((n) => {\n expect(f(n)).toBe(\"small\");\n });",
            "f",
        ),
        (
            "expect([11, 20].map((n) => f(n))).toEqual([\"small\", \"big\"]);",
            "[",
        ),
        (
            "const r = f(11);\n const long = r + \"!\";\n expect(long).toBe(\"small!\");",
            "long",
        ),
        (
            "let r = \"\";\n r = f(11);\n expect(r).toBe(\"small\");",
            "r",
        ),
        (
            "const { length } = f(11);\n expect(length).toBe(5);",
            "length",
        ),
        (
            "const { s: { length: n } } = { s: f(11) };\n expect(n).toBe(5);",
            "n",
        ),
        (
            "const [first, second = f(11)] = [f(1)];\n expect(second).toBe(\"small\");",
            "second",
        ),
        ("expect(f(11).length).toBe(5);", "f"),
        (
            "if (f(1) === \"small\") {\n expect(f(11)).toBe(\"small\");\n }",
            "f(11)",
        ),
        ("expect({ size: f(11) }).toEqual({ size: \"small\" });", "{"),
        ("const want = \"small\";\n expect(f(11)).toBe(want);", "f"),
    ] {
        assert_eq!(notices(SIZE, &in_a_test(body), seen), Some(true), "{body}");
    }
    for test in [
        "describe(\"s\", () => {\n it.only(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n });\n});",
        "it.each([[10], [11]])(\"%i\", (n) => {\n expect(f(n)).toBe(\"small\");\n});",
        "describe.each([[11]])(\"%i\", (n) => {\n test(\"t\", () => {\n expect(f(n)).toBe(\"small\");\n });\n});",
    ] {
        assert_eq!(notices(SIZE, test, "f"), Some(true), "{test}");
    }
}

#[test]
fn an_equality_that_holds_on_the_old_version_alone_notices_the_edit() {
    for (body, seen) in [
        ("expect(f(11)).toBe(\"big\");", "f"),
        (
            "for (const n of [11, 12]) {\n expect(f(n)).toBe(\"big\");\n }",
            "f",
        ),
        (
            "expect([10, 11].map((n) => f(n))).toEqual([\"small\", \"big\"]);",
            "[",
        ),
    ] {
        assert_eq!(notices(SIZE, &in_a_test(body), seen), Some(true), "{body}");
    }
    for body in [
        // Its other row fails on both versions.
        "for (const n of [10, 11]) {\n expect(f(n)).toBe(\"big\");\n }",
        "try {\n expect(f(11)).toBe(\"big\");\n } catch {}",
        "if (f(11) === \"small\") {\n expect(f(11)).toBe(\"big\");\n }",
    ] {
        assert_eq!(notices(SIZE, &in_a_test(body), "f"), Some(false), "{body}");
    }
}

#[test]
fn an_equality_that_holds_on_both_versions_or_on_neither_notices_nothing() {
    for (body, seen) in [
        ("expect(f(20)).toBe(\"big\");", "f"),
        ("expect(f(11)).toBe(\"other\");", "f"),
        ("expect(typeof f(11)).toBe(\"string\");", "typeof"),
        ("expect(f(11)).toBe(f(11));", "f"),
        (
            "const { length } = f(20);\n expect(length).toBe(3);",
            "length",
        ),
        (
            "let { length } = f(11);\n length = 5;\n expect(length).toBe(5);",
            "length",
        ),
        ("const f2 = f(11);\n expect(1).toBe(1);", "1"),
        (
            "for (const n of [11, 12]) {\n expect(f(n)).toBe(\"small\");\n }",
            "f",
        ),
        (
            "for (const n of [11].filter((n) => n > 50)) {\n expect(f(n)).toBe(\"small\");\n }",
            "f",
        ),
    ] {
        assert_eq!(notices(SIZE, &in_a_test(body), seen), Some(false), "{body}");
    }
}

#[test]
fn an_equality_that_may_not_run_or_not_fail_the_test_grants_nothing() {
    for body in [
        "try {\n expect(f(11)).toBe(\"small\");\n } catch {}",
        "later(() => {\n expect(f(11)).toBe(\"small\");\n });",
        "const check = () => {\n expect(f(11)).toBe(\"small\");\n };",
        "function check() {\n expect(f(11)).toBe(\"small\");\n }",
        "return;\n expect(f(11)).toBe(\"small\");",
        "for (const n of [1]) {\n if (n) return;\n }\n expect(f(11)).toBe(\"small\");",
        "if (process.env.CI) {\n expect(f(11)).toBe(\"small\");\n }",
        "for (const n of load()) {\n expect(f(11)).toBe(\"small\");\n }",
        "if (f(11) === \"big\") {\n expect(f(11)).toBe(\"small\");\n }",
    ] {
        assert_eq!(notices(SIZE, &in_a_test(body), "f"), Some(false), "{body}");
    }
    for test in [
        "it.fails(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n});",
        "it.skipIf(slow)(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n});",
        "vi.mock(\"./other\");\nit(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n});",
        "beforeEach((ctx) => ctx[\"sk\" + \"ip\"]());\nit(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n});",
        "beforeEach(function () { arguments[0].n = 3; });\nit(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n});",
        "vi.mock(\"./m\");\nit(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n});",
    ] {
        assert_eq!(notices(SIZE, test, "f"), Some(false), "{test}");
    }
}

#[test]
fn setup_that_may_end_the_run_or_replace_a_matcher_grants_nothing() {
    let test = "it(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n});";
    for (setup, expected) in [
        ("expect.extend({ toBeFee() { return ok; } });", true),
        ("beforeAll(() => { expect.assertions(1); });", true),
        ("const ci = process.env.CI;", true),
        ("import \"@testing-library/jest-dom\";", true),
        ("expect.extend({ toBe() { return ok; } });", false),
        ("expect.extend({ [name]() { return ok; } });", false),
        ("expect.extend({ ...matchers });", false),
        ("expect.extend(matchers);", false),
        ("expect[\"ex\" + \"tend\"]({ toBe });", false),
        ("vitest.expect.extend({ toBe });", false),
        ("const e = expect;\ne.extend({ toBe });", false),
        ("const { extend } = expect;\nextend({ toBe });", false),
        (
            "import { expect as e } from \"vitest\";\ne.extend({ toBe });",
            false,
        ),
        ("process.exit(0);", false),
        ("const { exit } = process;\nexit(0);", false),
        ("import { exit } from \"node:process\";\nexit(0);", false),
        ("it(\"o\", () => {\n process.abort();\n});", false),
        ("import \"./setup\";", false),
    ] {
        let read = notices(SIZE, &format!("{setup}\n{test}"), "f");
        assert_eq!(read, Some(expected), "{setup}");
    }
}

#[test]
fn a_test_that_may_skip_itself_grants_nothing() {
    for (params, before, expected) in [
        ("", "", true),
        ("context", "context.task;", true),
        ("context", "leave(context);", false),
        ("context", "const held = { context };", false),
        ("context", "const { skip } = context;", false),
        ("{ skip }", "", false),
        ("...all", "", false),
    ] {
        let test =
            format!("it(\"t\", ({params}) => {{\n {before}\n expect(f(11)).toBe(\"small\");\n}});");
        let read = notices(SIZE, &test, "f");
        assert_eq!(read, Some(expected), "({params}) {before}");
    }
}

#[test]
fn values_that_equalities_compare_in_ways_of_their_own_grant_nothing() {
    let owner = |old: &str, new: &str| {
        format!("export function f(n: number): any {{\n  return n > @@ ? {old} : {new};\n}}\n")
    };
    for (old, new, matcher, expected) in [
        // `toEqual` passes on both versions.
        (
            "{ a: 1 }",
            "{ a: 1, b: undefined }",
            "Equal",
            "{ a: 1, b: undefined }",
        ),
        ("0", "-0", "Equal", "-0"),
        ("[undefined]", "new Array(1)", "Equal", "[undefined]"),
        ("(() => 1)", "(() => 2)", "Equal", "expect.any(Function)"),
        ("new Date(1)", "new Date(2)", "Equal", "new Date(2)"),
        ("{ a: 1 }", "{ a: 2 }", "Be", "{ a: 2 }"),
        ("Promise.resolve(1)", "Promise.resolve(2)", "Equal", "2"),
    ] {
        let body = in_a_test(&format!("expect(f(11)).to{matcher}({expected});"));
        assert_eq!(notices(&owner(old, new), &body, "f"), Some(false), "{new}");
    }
    let body = in_a_test("expect(f(11)).toEqual({ b: [2], a: null });");
    let plain = owner("{ a: null, b: [1] }", "{ a: null, b: [2] }");
    assert_eq!(notices(&plain, &body, "f"), Some(true));
}

#[test]
fn a_condition_that_passes_over_the_assertion_hides_the_edit() {
    for (body, condition) in [
        (
            "const r = f(11);\n if (r === \"small\") {\n expect(r).toBe(\"small\");\n }",
            "r === \"small\"",
        ),
        (
            "const r = f(11);\n if (r === \"big\") return;\n expect(r).toBe(\"small\");",
            "r === \"big\"",
        ),
        (
            "if (f(20) === \"small\") expect(f(11)).toBe(\"small\");",
            "f(20) === \"small\"",
        ),
    ] {
        let seen = if body.contains("const r") { "r" } else { "f" };
        let read = unseen(SIZE, &in_a_test(body), seen);
        assert_eq!(read, Some(Some(vec![condition.to_string()])), "{body}");
    }
}

#[test]
fn a_condition_whose_other_way_may_fail_the_test_is_not_passed_over() {
    let r = "const r = f(11);\n";
    for body in [
        "if (r === \"big\") throw new Error(r);\n expect(r).toBe(\"small\");",
        "if (r === \"big\") {\n throw new Error(r);\n }\n expect(r).toBe(\"small\");",
    ] {
        assert_eq!(
            unseen(SIZE, &in_a_test(&format!("{r} {body}")), "r"),
            Some(None),
            "{body}"
        );
    }
    // The other way is not read, so the caller sees a use of `r` left over.
    for body in [
        "if (r === \"small\") {\n expect(r).toBe(\"small\");\n } else {\n fail();\n }",
        "if (r === \"small\") {\n note(r);\n expect(r).toBe(\"small\");\n }",
        "if (r === \"big\") {\n fail();\n return;\n }\n expect(r).toBe(\"small\");",
        "if (r === \"big\") return fail();\n expect(r).toBe(\"small\");",
    ] {
        let read = unseen(SIZE, &in_a_test(&format!("{r} {body}")), "r");
        assert_eq!(read, Some(Some(Vec::new())), "{body}");
    }
    let counted =
        "expect.assertions(1);\n if (f(11) === \"small\") {\n expect(f(11)).toBe(\"small\");\n }";
    assert_eq!(unseen(SIZE, &in_a_test(counted), "f"), Some(None));
}

#[test]
fn to_equal_passes_over_classes_and_undefined_members() {
    let owner = |old: &str, new: &str| {
        format!(
            "class Box {{\n  constructor(public a: number) {{}}\n}}\nexport function f(n: number): any {{\n  return n > @@ ? {old} : {new};\n}}\n"
        )
    };
    for (old, new, matcher, expected, hides) in [
        ("{ a: 1 }", "new Box(1)", "Equal", "{ a: 1 }", true),
        ("{ a: 1 }", "new Box(1)", "StrictEqual", "{ a: 1 }", false),
        ("{ a: 1 }", "new Box(2)", "Equal", "{ a: 2 }", false),
        (
            "{ a: 1 }",
            "{ a: 1, b: undefined }",
            "Equal",
            "{ a: 1 }",
            true,
        ),
        (
            "{ a: 1, c: undefined }",
            "{ a: 1, b: undefined }",
            "Equal",
            "{ a: 1, b: undefined }",
            true,
        ),
        (
            "{ a: 1 }",
            "{ a: 1, b: undefined }",
            "StrictEqual",
            "{ a: 1, b: undefined }",
            false,
        ),
        (
            "{ a: 1 }",
            "{ a: 1, b: null }",
            "Equal",
            "{ a: 1, b: null }",
            false,
        ),
        (
            "[{ a: 1 }]",
            "[{ a: 1, b: undefined }]",
            "Equal",
            "[{ a: 1 }]",
            true,
        ),
        ("0", "-0", "Equal", "-0", false),
    ] {
        let body = in_a_test(&format!("expect(f(11)).to{matcher}({expected});"));
        let read = unseen(&owner(old, new), &body, "f").map(|read| read.is_some());
        assert_eq!(read, Some(hides), "{old} {new} {matcher}");
    }
}
