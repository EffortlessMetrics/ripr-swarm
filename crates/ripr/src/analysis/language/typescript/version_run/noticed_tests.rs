//! Which equality of a test passes on the changed owner alone (#22921), and
//! the tests in which none is sure to.

use super::*;

const SIZE: &str =
    "export function f(n: number): any {\n  return n > @@ ? \"big\" : \"small\";\n}\n";

/// Whether the equality of `body` notices that
/// `10` became `11` in `owner`. The one `expect(..).matcher(..)` whose
/// observed side starts at `seen` is read.
fn notices(owner: &str, body: &str, seen: &str) -> Option<bool> {
    let test = format!("import {{ f }} from \"./m\";\n{body}\n");
    let start = test.find(&format!("expect({seen}"))? + "expect(".len();
    let (observed, rest) = test.get(start..)?.split_once(").to")?;
    let (matcher, rest) = rest.split_once('(')?;
    let expected = rest.split_once(");")?.0;
    let line = |limit: &str| -> Option<(String, Range<u32>)> {
        let source = owner.replace("@@", limit);
        let from = source.find("  return")?;
        let to = from + source.get(from..)?.find('\n')?;
        Some((source, u32::try_from(from).ok()?..u32::try_from(to).ok()?))
    };
    let ((old_source, old_line), (new_source, new_line)) = (line("10")?, line("11")?);
    let found = assertion_that_notices(
        OwnerVersions {
            file: PathBuf::from("m.ts"),
            name: "f".to_string(),
            class: None,
            old_source,
            new_source,
            before_edit: None,
            old_line,
            new_line,
            load: Box::new(|_, _| None),
        },
        vec![ObservingFile {
            path: PathBuf::from("m.test.ts"),
            source: test.clone(),
            receivers: Vec::new(),
            observed: vec![Observed {
                text: observed.to_string(),
                start: Some(u32::try_from(start).ok()?),
                by_content: matcher != "Be",
                expected: None,
                computed: Some(expected.to_string()),
                throws: false,
            }],
        }],
    );
    Some(found.is_some())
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
fn an_equality_that_holds_on_both_versions_or_on_neither_notices_nothing() {
    for (body, seen) in [
        ("expect(f(20)).toBe(\"big\");", "f"),
        ("expect(f(11)).toBe(\"other\");", "f"),
        // It holds on the old version alone.
        ("expect(f(11)).toBe(\"big\");", "f"),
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
        "vi.mock(\"./m\");\nit(\"t\", () => {\n expect(f(11)).toBe(\"small\");\n});",
    ] {
        assert_eq!(notices(SIZE, test, "f"), Some(false), "{test}");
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
