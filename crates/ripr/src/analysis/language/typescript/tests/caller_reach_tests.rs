//! A changed function that tests run only through other functions (#21293).
//! Each positive is cut down from a real pull request whose tests fail when
//! the line is broken; each negative changes one part of it.

use super::*;

type Files<'a> = &'a [(&'a str, &'a str)];

const CHANGED: &str = "export function width(n: number): number {\n  return n + 1;\n}\n";
const TEST_PERSIST: &str = "import { expect, it } from \"vitest\";\nimport { persist } from \"../src/persist\";\nit(\"persists\", () => {\n  expect(persist(1)).toBe(2);\n});\n";

/// The finding on `return n + 1;` of `file`.
fn finding(label: &str, file: &str, files: Files<'_>) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let mut line = None;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
        if *path == file {
            line = source
                .lines()
                .position(|line| line.contains("return n + 1;"));
        }
    }
    let line = line.ok_or_else(|| format!("{label}: no changed line"))? + 1;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(file, &[(line, "  return n + 1;")])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("{label}: expected a finding"))
}

fn reached(label: &str, file: &str, files: Files<'_>, says: &str) -> Result<(), String> {
    let finding = finding(label, file, files)?;
    let missing = finding.missing.first().cloned().unwrap_or_default();
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    assert!(missing.contains(says), "{label}: {missing}");
    assert!(finding.related_tests.is_empty(), "{label}");
    assert_eq!(
        finding.stop_reasons,
        vec![crate::domain::StopReason::TransitiveReachUnresolved],
        "{label}"
    );
    let step = finding.recommended_next_step.as_deref().unwrap_or_default();
    assert!(
        step.contains("No repair packet is emitted"),
        "{label}: {step}"
    );
    Ok(())
}

#[test]
fn a_test_of_code_that_leads_to_the_function_is_named() -> Result<(), String> {
    let persist = "`test/persist.test.ts` uses `persist`, whose code leads to it";
    // A curried factory, as in zustand `persist.ts`.
    reached(
        "reach-callback",
        "src/persist.ts",
        &[
            (
                "src/persist.ts",
                "const width = (n: number) => (extra: number) => {\n  return n + 1;\n};\nconst impl = (config: any) => [config].map(width)[0](0);\nexport const persist = impl as unknown as (n: number) => number;\n",
            ),
            ("test/persist.test.ts", TEST_PERSIST),
        ],
        persist,
    )?;
    // A longer chain over modules, a barrel and a renamed import, as in
    // redux-toolkit `buildInitiate.ts`.
    reached(
        "reach-chain",
        "src/width.ts",
        &[
            ("src/width.ts", CHANGED),
            (
                "src/module.ts",
                "import { width as measured } from \"./width\";\nexport const core = () => ({ init: (n: number) => ({ handlers: { measured }, n }) });\n",
            ),
            (
                "src/create.ts",
                "import { core } from \"./index\";\nconst modules = [core()];\nexport const create = () => (n: number) => modules.map((m) => m.init(n))[0].n;\n",
            ),
            (
                "src/index.ts",
                "export * from \"./module\";\nexport { create as persistWith } from \"./create\";\n",
            ),
            (
                "src/persist.ts",
                "import * as all from \"./index\";\nexport const persist = all.persistWith();\n",
            ),
            ("test/persist.test.ts", TEST_PERSIST),
        ],
        persist,
    )?;
    // A member of the default-exported object, as in axios `utils.js`.
    let object = [
        (
            "src/utils.js",
            "const width = (n) => {\n  return n + 1;\n};\nconst other = () => 0;\nexport default { width, other };\n",
        ),
        (
            "src/persist.js",
            "import utils from \"./utils.js\";\nexport class Report {\n  toJSON() {\n    return { size: utils.width(1) };\n  }\n}\nexport const zero = () => utils.other();\n",
        ),
        (
            "test/persist.test.js",
            "import { expect, it } from \"vitest\";\nimport { Report } from \"../src/persist.js\";\nit(\"reports\", () => {\n  expect(new Report().toJSON()).toEqual({ size: 2 });\n});\n",
        ),
    ];
    reached(
        "reach-object",
        "src/utils.js",
        &object,
        "`test/persist.test.js` uses `Report.toJSON`, whose code leads to it",
    )?;
    // Another member of the same object leads elsewhere.
    let mut zero = object;
    zero[2].1 = "import { expect, it } from \"vitest\";\nimport { zero } from \"../src/persist.js\";\nit(\"is zero\", () => {\n  expect(zero()).toBe(0);\n});\n";
    let other = finding("reach-other-member", "src/utils.js", &zero)?;
    assert_eq!(other.class, ExposureClass::NoStaticPath);
    Ok(())
}

/// A test takes the method from an object that the code around it makes.
#[test]
fn a_method_of_an_object_made_around_the_tests_counts() -> Result<(), String> {
    let source = "import { width } from \"./width\";\nexport class Service {\n  persist(n: number) { return [n].map(width)[0]; }\n  plain(n: number) { return n; }\n}\nexport const api = { persist: (n: number) => [n].map(width)[0] };\n";
    let hook = "let s: Service;\nbeforeEach(() => { s = new Service(); });\n";
    let called = "it(\"a\", () => { expect(s.persist(1)).toBe(2); });";
    let plain = "it(\"b\", () => { expect(s.plain(1)).toBe(1); });";
    let skipped = called.replace("it(", "it.skip(") + plain;
    let looked = format!("it(\"a\", () => {{ expect(s.persist).toBeDefined(); }});{plain}");
    let unknown = ExposureClass::StaticUnknown;
    let gap = ExposureClass::NoStaticPath;
    for (label, around, tests, expected) in [
        ("made-hook", hook, called, &unknown),
        ("made-file", "const s = new Service();\n", called, &unknown),
        (
            "made-by",
            "const make = () => new Service();\nlet s: Service;\nbeforeEach(() => { s = make(); });\n",
            called,
            &unknown,
        ),
        (
            "made-taken",
            "const { persist } = api;\n",
            "it(\"a\", () => { expect(persist(1)).toBe(2); });",
            &unknown,
        ),
        (
            "made-destructured",
            "const setup = () => { const s = new Service(); return { s }; };\n",
            "it(\"a\", () => { const { s } = setup(); expect(s.persist(1)).toBe(2); });",
            &unknown,
        ),
        (
            "made-asked-for",
            "let s: Service;\nbeforeEach(async () => { const m = await Test.create({ providers: [Service] }).compile(); s = m.get(Service); });\n",
            called,
            &unknown,
        ),
        (
            "made-inline",
            "",
            "it(\"a\", () => { expect(inject(Service).persist(1)).toBe(2); });",
            &unknown,
        ),
        (
            "made-context",
            "beforeEach(function () { this.s = new Service(); });\n",
            "it(\"a\", function () { expect(this.s.persist(1)).toBe(2); });",
            &unknown,
        ),
        (
            "made-rows",
            "",
            "it.each([[\"a\", api]])(\"%s\", (_, it) => { expect(it.persist(1)).toBe(2); });",
            &unknown,
        ),
        ("made-other", hook, plain, &gap),
        // The method of another object.
        (
            "made-mock",
            "let s: Service;\nconst repo = { persist: vi.fn() };\nbeforeEach(() => { repo.persist.mockReturnValue(1); s = new Service(repo); });\n",
            "it(\"a\", () => { expect(s.plain(1)).toBe(1); expect(repo.persist).toHaveBeenCalledWith(1); });",
            &gap,
        ),
        (
            "made-stand-in",
            "let s: any;\nbeforeEach(() => { s = m.get(Service); });\n",
            "it(\"a\", () => { go(); expect(s.persist).toHaveBeenCalled(); expect(vi.mocked(s.persist)).toHaveBeenCalledTimes(1); });",
            &gap,
        ),
        (
            "made-replaced",
            hook,
            "it(\"a\", () => { s.persist = vi.fn(() => 2); expect(s.persist(1)).toBe(2); });",
            &gap,
        ),
        (
            "made-other-suite",
            "describe(\"s\", () => { let s: Service; beforeEach(() => { s = new Service(); }); it(\"a\", () => { expect(s.plain(1)).toBe(1); }); });\n",
            "describe(\"o\", () => { let s: Other; beforeEach(() => { s = new Other(); }); it(\"a\", () => { expect(s.persist(1)).toBe(1); }); });",
            &gap,
        ),
        (
            "made-result",
            hook,
            "it(\"a\", async () => { const seen = await s.plain(1); expect(seen.persist(1)).toBe(1); });",
            &gap,
        ),
        ("made-skipped", hook, &skipped, &gap),
        ("made-looked", hook, &looked, &gap),
    ] {
        let test = format!(
            "import {{ beforeEach, describe, expect, it, vi }} from \"vitest\";\nimport {{ Service, api }} from \"../src/persist\";\n{around}{tests}\n"
        );
        let files = [
            ("src/width.ts", CHANGED),
            ("src/persist.ts", source),
            ("test/persist.test.ts", &test),
        ];
        assert_eq!(
            &finding(label, "src/width.ts", &files)?.class,
            expected,
            "{label}"
        );
    }
    Ok(())
}

/// A default export whose members ripr does not know leads to most of a
/// package: calling it says something, reading a member of it does not.
#[test]
fn a_whole_default_export_counts_only_when_the_test_uses_it_whole() -> Result<(), String> {
    let test = |uses: &str| {
        format!(
            "import {{ expect, it }} from \"vitest\";\nimport lib from \"../src/lib\";\nconst size = () => {uses};\nit(\"has a size\", () => {{\n  expect(size()).toBe(2);\n}});\n"
        )
    };
    let lib = "import { width } from \"./width\";\nconst create = (deps: any): any => Object.assign((n: number) => deps.width(n), { zero: () => 0 });\nconst lib = create({ width });\nexport default lib;\n";
    let class = |label: &str, uses: &str| {
        finding(
            label,
            "src/width.ts",
            &[
                ("src/width.ts", CHANGED),
                ("src/lib.ts", lib),
                ("test/lib.test.ts", &test(uses)),
            ],
        )
        .map(|finding| finding.class)
    };
    for (label, uses, expected) in [
        ("default-called", "lib(1)", ExposureClass::StaticUnknown),
        (
            "default-handed-on",
            "[1].map(lib)[0]",
            ExposureClass::StaticUnknown,
        ),
        ("default-member", "lib.zero()", ExposureClass::NoStaticPath),
        (
            "default-typeof",
            "typeof lib === \"function\" ? 2 : 0",
            ExposureClass::NoStaticPath,
        ),
        (
            "default-computed-member",
            "lib[\"zero\"]()",
            ExposureClass::NoStaticPath,
        ),
    ] {
        assert_eq!(class(label, uses)?, expected, "{label}");
    }
    Ok(())
}

/// Nearly every test of a package calls its entry, so that call says nothing
/// about a function deep inside; it does about one a single step below.
#[test]
fn a_package_entry_says_nothing_about_a_function_deep_inside() -> Result<(), String> {
    let inner = "import { width } from \"./width\";\nexport class Inner {\n  constructor(readonly n: number) {}\n  run() {\n    return width(this.n);\n  }\n}\n";
    let entry = "import { Inner } from \"./inner\";\nconst lib = (n: number) => new Inner(n).run();\nexport default lib;\n";
    let named = "import { Inner } from \"./inner\";\nexport const lib = (n: number) => new Inner(n).run();\n";
    let near = "import { width } from \"./width\";\nconst lib = (n: number) => width(n);\nexport default lib;\n";
    let test = |import: &str, module: &str| {
        format!(
            "import {{ expect, it }} from \"vitest\";\nimport {import} from \"../src/{module}\";\nit(\"runs\", () => {{\n  expect(lib(1)).toBe(2);\n}});\n"
        )
    };
    let user = "import lib from \"./tool\";\nexport const twice = (n: number) => lib(lib(n));\n";
    let unknown = ExposureClass::StaticUnknown;
    let gap = ExposureClass::NoStaticPath;
    for (label, module, source, import, other, expected) in [
        ("entry-index-deep", "index", entry, "lib", "", &gap),
        ("entry-only-tested-deep", "tool", entry, "lib", "", &gap),
        ("entry-near", "index", near, "lib", "", &unknown),
        ("entry-named", "index", named, "{ lib }", "", &unknown),
        ("inner-default-export", "tool", entry, "lib", user, &unknown),
    ] {
        let finding = finding(
            label,
            "src/width.ts",
            &[
                ("src/width.ts", CHANGED),
                ("src/inner.ts", inner),
                (&format!("src/{module}.ts"), source),
                ("src/user.ts", other),
                ("test/lib.test.ts", &test(import, module)),
            ],
        )?;
        assert_eq!(&finding.class, expected, "{label}");
    }
    Ok(())
}

#[test]
fn a_function_no_tested_code_leads_to_keeps_no_test_found() -> Result<(), String> {
    let caller = "import { width } from \"./width\";\nexport const persist = (n: number) => [n].map(width)[0];\nexport const plain = (n: number) => n;\n";
    let uses_plain = "import { expect, it } from \"vitest\";\nimport { plain } from \"../src/persist\";\nit(\"is plain\", () => {\n  expect(plain(1)).toBe(1);\n});\n";
    let asserts_nothing = "import { it } from \"vitest\";\nimport { persist } from \"../src/persist\";\nit(\"runs\", () => {\n  persist(1);\n});\n";
    let typed = "import type { width } from \"./width\";\nexport const persist = (n: number) => { const f: typeof width | undefined = undefined; return f ?? n + 1; };\n";
    let same_name = "const width = (n: number) => n;\nexport const persist = (n: number) => [n].map(width)[0] + 1;\n";
    let shadowed = "import { width } from \"./width\";\nexport const persist = (n: number, width = (m: number) => m) => width(n) + 1;\nexport const used = width;\n";
    let mocked = |module: &str| {
        format!(
            "{}vi.mock(\"{module}\", () => ({{ width: () => 2, persist: () => 2 }}));\n",
            TEST_PERSIST.replace("expect, it }", "expect, it, vi }")
        )
    };
    let spied = "import { expect, it, vi } from \"vitest\";\nimport * as sizes from \"../src/width\";\nimport { persist } from \"../src/persist\";\nit(\"persists\", () => {\n  vi.spyOn(sizes, \"width\").mockReturnValue(2);\n  expect(persist(1)).toBe(2);\n});\n";
    let twice = "const { width } = require(\"./width\");\nconst persist = (n) => [n].map(width)[0];\nmodule.exports = { persist };\nmodule.exports = { persist: (n) => n + 1 };\n";
    // As in zod's `core.util`.
    let whole = "export * as sizes from \"./width\";\n";
    let other_member = "import { expect, it } from \"vitest\";\nimport * as core from \"../src/persist\";\nconst { height } = core.sizes as any;\nit(\"has no height\", () => {\n  expect(height).toBe(undefined);\n});\n";
    for (label, persist, test) in [
        // A parameter hides the import.
        ("unreached-shadowed", shadowed, TEST_PERSIST),
        // The test replaces what lies between it and the function.
        ("unreached-mock", caller, mocked("../src/width").as_str()),
        (
            "unreached-mock-caller",
            caller,
            mocked("../src/persist").as_str(),
        ),
        ("unreached-spy", caller, spied),
        // Which of two exported objects the file ends with is not followed.
        ("unreached-exported-twice", twice, TEST_PERSIST),
        // The test uses something else of the caller's module.
        ("unreached-other-export", caller, uses_plain),
        ("unreached-other-member", whole, other_member),
        ("unreached-no-assertion", caller, asserts_nothing),
        // Only a type names the function.
        ("unreached-type", typed, TEST_PERSIST),
        ("unreached-same-name", same_name, TEST_PERSIST),
    ] {
        let finding = finding(
            label,
            "src/width.ts",
            &[
                ("src/width.ts", CHANGED),
                ("src/persist.ts", persist),
                ("test/persist.test.ts", test),
            ],
        )?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .all(|line| !line.contains("leads to it")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A test that never runs, or that only looks at the caller, runs none of its
/// code: the function keeps its gap (#21293).
#[test]
fn a_test_that_never_calls_the_caller_keeps_the_gap() -> Result<(), String> {
    let caller = "import { width } from \"./width\";\nexport const persist = (n: number) => [n].map(width)[0];\nexport const plain = (n: number) => n;\n";
    let other = "it(\"is plain\", () => {\n  expect(plain(1)).toBe(1);\n});\n";
    let unknown = ExposureClass::StaticUnknown;
    let gap = ExposureClass::NoStaticPath;
    for (label, statement, expected) in [
        ("looks-called", "it(\"a\", () => { expect(persist(1)).toBe(2); });", &unknown),
        ("looks-handed-on", "it(\"a\", () => { expect([1].map(persist)).toEqual([2]); });", &unknown),
        ("looks-throws", "it(\"a\", () => { expect(persist).not.toThrow(); });", &unknown),
        ("looks-skip-if", "it.skipIf(process.env.CI)(\"a\", () => { expect(persist(1)).toBe(2); });", &unknown),
        ("looks-skip", "it.skip(\"a\", () => { expect(persist(1)).toBe(2); });", &gap),
        ("looks-skip-each", "it.skip.each([1])(\"a\", (n) => { expect(persist(n)).toBe(2); });", &gap),
        ("looks-skip-suite", "describe.skip(\"s\", () => { it(\"a\", () => { expect(persist(1)).toBe(2); }); });", &gap),
        ("looks-defined", "it(\"a\", () => { expect(persist).toBeDefined(); });", &gap),
        ("looks-not-undefined", "it(\"a\", () => { expect(persist).not.toBeUndefined(); });", &gap),
        ("looks-type", "it(\"a\", () => { expect(persist).toBeTypeOf(\"function\"); });", &gap),
        // Only the other test of the file asserts.
        ("looks-asserts-nothing", "it(\"a\", () => { persist(1); });", &gap),
        ("looks-own-helper", "const run = (n: number) => { expect(persist(n)).toBe(2); };\nit(\"a\", () => { run(1); });", &unknown),
        ("looks-own-helper-asserts-nothing", "const run = (n: number) => { persist(n); };\nit(\"a\", () => { run(1); });", &gap),
        ("looks-global-helper", "it(\"a\", () => { mustBeTwo(persist(1)); });", &unknown),
        ("looks-hoisted-helper", "it(\"a\", () => { mustBeTwo(persist(1)); });\nfunction mustBeTwo(n: number) { if (n !== 2) throw 1; }", &unknown),
        ("looks-literal-object", "const opts = { n: 1 };\nit(\"a\", () => { persist(opts.n); });", &gap),
        ("looks-todo-first", "describe(\"s\", () => { it.todo(\"later\"); it(\"a\", () => { expect(persist(1)).toBe(2); }); });", &unknown),
        ("looks-other-skip", "it(\"a\", () => { reader.skip(); expect(persist(1)).toBe(2); });", &unknown),
        ("looks-test-describe", "test.describe(\"s\", () => { test(\"a\", () => { expect(persist(1)).toBe(2); }); });", &unknown),
        ("looks-test-hook", "let v = 0;\ntest.beforeEach(() => { v = persist(1); });\ntest(\"a\", () => { expect(v).toBe(2); });", &unknown),
        ("looks-shared-variable", "let v = 0;\nit(\"a\", () => { v = persist(1); });\nit(\"b\", () => { expect(v).toBe(2); });", &unknown),
        ("looks-stub", "it(\"a\", () => { sinon.stub(sizes, \"width\").returns(2); expect(persist(1)).toBe(2); });", &gap),
        ("looks-mock-method", "it(\"a\", (t) => { t.mock.method(sizes, \"width\", () => 2); expect(persist(1)).toBe(2); });", &gap),
        ("looks-other-spy", "describe(\"persist\", () => { it(\"a\", () => { vi.spyOn(console, \"warn\"); expect(persist(1)).toBe(2); }); });", &unknown),
        ("looks-suite-helper", "describe(\"s\", () => { const same = (n: number, m: number) => { expect(n).toBe(m); };\n it(\"a\", () => { same(persist(1), 2); }); });", &unknown),
        ("looks-context", "it(\"a\", (t) => { t.is(persist(1), 2); });", &unknown),
        ("looks-throws-itself", "it(\"a\", () => { if (persist(1) !== 2) throw new Error(\"bad\"); });", &unknown),
        ("looks-literal", "const ONE = 1;
it(\"a\", () => { persist(ONE); });", &gap),
        ("looks-suite-literal", "describe(\"s\", () => { const one = 1; it(\"a\", () => { persist(one); }); });", &gap),
        ("looks-specify", "specify(\"a\", () => { persist(1); });", &gap),
        ("looks-specify-asserts", "specify(\"a\", () => { expect(persist(1)).toBe(2); });", &unknown),
        ("looks-skip-option", "it(\"a\", { skip: true }, () => { expect(persist(1)).toBe(2); });", &gap),
        ("looks-skip-context", "it(\"a\", (t) => { t.skip(); expect(persist(1)).toBe(2); });", &gap),
        ("looks-skip-context-if", "it(\"a\", (t) => { t.skip(process.env.CI); expect(persist(1)).toBe(2); });", &unknown),
        ("looks-xspecify", "xspecify(\"a\", () => { expect(persist(1)).toBe(2); });", &gap),
        ("looks-namespace", "import * as api from \"../src/persist\";
it(\"a\", () => { expect(api.persist).toBeDefined(); expect(typeof api.persist).toBe(\"function\"); });", &gap),
        ("looks-namespace-called", "import * as api from \"../src/persist\";
it(\"a\", () => { expect(api.persist).toBeDefined(); expect(api.persist(1)).toBe(2); });", &unknown),
        ("looks-soft", "it(\"a\", () => { expect.soft(persist, \"exported\").toBeDefined(); expect(!!persist).toBe(true); });", &gap),
        ("looks-chai", "it(\"a\", () => { expect(persist).to.exist; expect(persist).to.be.a(\"function\"); });", &gap),
        ("looks-length", "it(\"a\", () => { expect(persist.length).toBe(1); });", &gap),
        ("looks-static-type", "it(\"a\", () => { expectTypeOf(persist(1)).toBeNumber(); });", &gap),
    ] {
        let test = format!(
            "import {{ describe, expect, expectTypeOf, it, test, vi }} from \"vitest\";\nimport {{ persist, plain }} from \"../src/persist\";\n{statement}\n{other}"
        );
        let finding = finding(
            label,
            "src/width.ts",
            &[
                ("src/width.ts", CHANGED),
                ("src/persist.ts", caller),
                ("test/persist.test.ts", &test),
            ],
        )?;
        assert_eq!(&finding.class, expected, "{label}");
    }
    // The same for a member of an object, spelled out or by name.
    for (label, object, statement, expected) in [
        (
            "looks-member",
            "{ persist: (n: number) => [n].map(width)[0], plain: (n: number) => n }",
            "expect(api.persist).toBeTypeOf(\"function\"); expect(api.plain(1)).toBe(1);",
            &gap,
        ),
        (
            "looks-member-by-name",
            "{ persist }",
            "expect(api.persist).toBeDefined();",
            &gap,
        ),
        (
            "looks-member-value",
            "{ persist: persist(1) }",
            "expect(api.persist).toBe(2);",
            &unknown,
        ),
        (
            "looks-member-called",
            "{ persist }",
            "expect(api.persist(1)).toBe(2);",
            &unknown,
        ),
    ] {
        let api = format!(
            "import {{ width }} from \"./width\";\nconst persist = (n: number) => [n].map(width)[0];\nexport const api = {object};\n"
        );
        let test = format!(
            "import {{ expect, it }} from \"vitest\";\nimport {{ api }} from \"../src/api\";\nit(\"a\", () => {{ {statement} }});\n"
        );
        let finding = finding(
            label,
            "src/width.ts",
            &[
                ("src/width.ts", CHANGED),
                ("src/api.ts", api.as_str()),
                ("test/api.test.ts", &test),
            ],
        )?;
        assert_eq!(&finding.class, expected, "{label}");
    }
    // A value is computed by the function, so a look at it says something.
    reached(
        "looks-value",
        "src/width.ts",
        &[
            ("src/width.ts", CHANGED),
            (
                "src/table.ts",
                "import { width } from \"./width\";\nexport const table = [1].map(width);\n",
            ),
            (
                "test/table.test.ts",
                "import { expect, it } from \"vitest\";\nimport { table } from \"../src/table\";\nit(\"a\", () => {\n  expect(table).toEqual([2]);\n});\n",
            ),
        ],
        "`test/table.test.ts` uses `table`",
    )
}

const CAUGHT: &str = "import { width } from \"./width\";\nconst refuse = (n: number) => { throw new RangeError(String([n].map(width)[0])); };\nexport const persist = (n: number) => {\n  try {\n    return refuse(n);\n  } catch (e: any) {\n    return e.message;\n  }\n};\n";

const WRAPPED: &str = "import { width } from \"./width\";\nimport { attempt } from \"attempt\";\nconst run = (n: number) => {\n  if (n > 9) {\n    throw new RangeError(String([n].map(width)[0]));\n  }\n  return n;\n};\nexport const persist = (n: number) => attempt(() => run(n));\n";

/// As in ufo's `toASCII`: what only a `throw` reads is noticed by a test that
/// looks for an error, not by one that checks a value.
#[test]
fn code_that_only_throws_takes_a_test_that_looks_for_an_error() -> Result<(), String> {
    let changed = "export const width = (n: number) => {\n  return n + 1;\n};\n";
    let thrown = "import { width } from \"./width\";\nfunction fail(n: number): never {\n  throw new RangeError(`too wide: ${[n].map(width)}`);\n}\nexport const persist = (n: number) => (n > 9 ? fail(n) : n);\n";
    let inline = "import { width } from \"./width\";\nexport const persist = (n: number) => {\n  if (n > 9) {\n    throw new RangeError([n].map(width).join());\n  }\n  return n;\n};\n";
    let both = "import { width } from \"./width\";\nexport const persist = (n: number) => {\n  const wide = [n].map(width)[0];\n  if (n > 9) {\n    throw new RangeError([n].map(width).join());\n  }\n  return wide;\n};\n";
    let value = "expect(persist(1)).toBe(1);";
    let unknown = ExposureClass::StaticUnknown;
    let gap = ExposureClass::NoStaticPath;
    for (label, persist, body, expected) in [
        ("throw-value", thrown, value, &gap),
        ("throw-inline-value", inline, value, &gap),
        ("throw-also-returned", both, value, &unknown),
        (
            "throw-looked-for",
            thrown,
            "expect(() => persist(10)).toThrow(\"11\");",
            &unknown,
        ),
        (
            "throw-inline-looked-for",
            inline,
            "expect(() => persist(10)).toThrow(\"11\");",
            &unknown,
        ),
        (
            "throw-caught",
            inline,
            "try { persist(10); } catch (e) { expect(String(e)).toBe(\"11\"); }",
            &unknown,
        ),
        // As in ufo's table of addresses: the rows look for no error.
        (
            "throw-rows",
            inline,
            "expect(1).toBe(1); });\n[[1]].forEach((row) => { it(\"b\", () => { expect(persist(row[0])).toBe(1); }); });\nit(\"c\", () => { expect(2).toBe(2);",
            &gap,
        ),
        // The caller hands the error on as a value.
        (
            "throw-caught-by-caller",
            CAUGHT,
            "expect(persist(10)).toBe(\"11\");",
            &unknown,
        ),
        // Or something else catches it.
        (
            "throw-wrapper",
            WRAPPED,
            "expect(persist(10)).toBe(\"11\");",
            &unknown,
        ),
        (
            "throw-then",
            inline,
            "const said = await Promise.resolve(10).then(persist).then(() => \"\", (e) => e.message); expect(said).toBe(\"11\");",
            &unknown,
        ),
        (
            "throw-named-body",
            inline,
            "expect(1).toBe(1); });\nfunction body() { expect(() => persist(10)).toThrow(\"11\"); }\nit(\"b\", body);\nit(\"c\", () => { expect(2).toBe(2);",
            &unknown,
        ),
        (
            "throw-hook",
            inline,
            "expect(got.message).toBe(\"11\"); });\nlet got: any;\nbeforeEach(() => { try { persist(10); } catch (e) { got = e; } });\nit(\"b\", () => { expect(1).toBe(1);",
            &unknown,
        ),
        (
            "throw-helper",
            inline,
            "refuses(() => persist(10)); });\nit(\"b\", () => { expect(1).toBe(1);",
            &unknown,
        ),
        // Another test looks for another error.
        (
            "throw-other-test",
            inline,
            "expect(persist(1)).toBe(1); });\nit(\"b\", () => { expect(() => JSON.parse(\"\")).toThrow();",
            &gap,
        ),
    ] {
        let test = format!(
            "import {{ expect, it }} from \"vitest\";\nimport {{ persist }} from \"../src/persist\";\nconst refuses = (run: () => unknown) => {{ expect(run).toThrow(\"11\"); }};\nit(\"a\", async () => {{ {body} }});\n"
        );
        let finding = finding(
            label,
            "src/width.ts",
            &[
                ("src/width.ts", changed),
                ("src/persist.ts", persist),
                ("test/persist.test.ts", &test),
            ],
        )?;
        assert_eq!(&finding.class, expected, "{label}");
    }
    Ok(())
}

/// `const { persist } = require(..)` takes a member of the object that
/// `module.exports` is set to; a named import of an ES module does not take
/// one of its default export.
#[test]
fn a_member_of_module_exports_is_read_by_name() -> Result<(), String> {
    let test = "const { persist } = require(\"../src/persist\");\nit(\"persists\", () => {\n  expect(persist(1)).toBe(2);\n});\n";
    let width = "function width(n) {\n  return n + 1;\n}\nmodule.exports = { width };\n";
    let persist = "const { width } = require(\"./width\");\nconst persist = (n) => [n].map(width)[0];\nmodule.exports = { persist };\n";
    reached(
        "cjs-destructured",
        "src/width.js",
        &[
            ("src/width.js", width),
            ("src/persist.js", persist),
            ("test/persist.test.js", test),
        ],
        "`test/persist.test.js` uses `persist`",
    )?;
    let other = "const { width } = require(\"./width\");\nconst persist = (n) => [n].map(width)[0];\nconst plain = (n) => n;\nmodule.exports = { persist: plain, wide: persist };\n";
    let module = "import { width } from \"./width\";\nconst wide = (n: number) => [n].map(width)[0];\nexport const persist = (n: number) => n + 1;\nexport default { persist: wide };\n";
    for (label, changed, file, source, test_file, test) in [
        (
            "cjs-other-member",
            ("src/width.js", width),
            "src/persist.js",
            other,
            "test/persist.test.js",
            test,
        ),
        (
            "esm-default-object",
            ("src/width.ts", CHANGED),
            "src/persist.ts",
            module,
            "test/persist.test.ts",
            TEST_PERSIST,
        ),
    ] {
        let finding = finding(
            label,
            changed.0,
            &[changed, (file, source), (test_file, test)],
        )?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

/// The suite named after the changed module is the one worth opening.
#[test]
fn the_test_named_after_the_module_is_preferred() -> Result<(), String> {
    let source = "const width = (n: number) => (extra: number) => {\n  return n + 1;\n};\nexport const persist = [width].map((make) => make(1))[0];\n";
    reached(
        "reach-named-suite",
        "src/persist.ts",
        &[
            ("src/persist.ts", source),
            ("test/devtools.test.ts", TEST_PERSIST),
            ("test/persist.async.test.ts", TEST_PERSIST),
        ],
        "`test/persist.async.test.ts` uses `persist`",
    )?;
    // Another test of the file has a local of the same name.
    let local = format!(
        "{TEST_PERSIST}it(\"is local\", () => {{\n  const persist = 1;\n  expect(persist).toBe(1);\n}});\n"
    );
    reached(
        "reach-prefixed-suite",
        "src/persist.ts",
        &[
            ("src/persist.ts", source),
            ("test/devtools.test.ts", TEST_PERSIST),
            ("test/persistAsync.test.ts", &local),
        ],
        "`test/persistAsync.test.ts` uses `persist`",
    )
}

const HOOK: &str =
    "export function useWidth(n: number) {\n  return n + 1;\n}\nexport const other = 1;\n";
const PROBE: &str = "function Probe() { const width = useWidth(1); return <p>{width}</p>; }";
const RENDERED: &str = "render(<Probe />)";

/// A test file that declares `declarations` and runs `body`.
fn renders(imports: &str, declarations: &str, body: &str) -> String {
    format!(
        "import {{ expect, it, vi }} from \"vitest\";\nimport {{ render }} from \"@testing-library/react\";\n{imports}\n{declarations}\nit(\"shows it\", () => {{\n  const view = {body};\n  expect(view.container.textContent).toBe(\"2\");\n}});\n"
    )
}

#[test]
fn a_component_of_the_test_file_leads_to_the_hook() -> Result<(), String> {
    let hook = "import { useWidth } from \"../src/hook\";";
    let nested = format!("{PROBE}\nconst App = () => <main><Probe /></main>;");
    let vue = "const Probe = defineComponent({\n  setup() {\n    const width = useWidth(1);\n    return () => width;\n  },\n});";
    for (label, declarations, body, says) in [
        ("probe-function", PROBE, RENDERED, "Probe"),
        ("probe-nested", nested.as_str(), "render(<App />)", "App"),
        ("probe-vue", vue, "mount(Probe)", "Probe"),
    ] {
        reached(
            label,
            "src/hook.ts",
            &[
                ("src/hook.ts", HOOK),
                ("test/hook.test.tsx", &renders(hook, declarations, body)),
            ],
            &format!("`test/hook.test.tsx` uses `{says}`, whose code leads to it"),
        )?;
    }
    let mocked = format!("vi.mock(\"../src/hook\");\n{PROBE}");
    let own = "(() => { const Probe = () => <p>2</p>; return render(<Probe />); })()";
    for (label, imports, declarations, body) in [
        ("probe-unused", hook, PROBE, "render(<p>2</p>)"),
        ("probe-own", hook, PROBE, own),
        ("probe-mocked", hook, mocked.as_str(), RENDERED),
        (
            "probe-parameter",
            hook,
            "function Probe({ useWidth }: any) { return <p>{useWidth(1)}</p>; }",
            RENDERED,
        ),
        (
            "probe-other-export",
            "import { other } from \"../src/hook\";",
            "function Probe() { return <p>{other}</p>; }",
            RENDERED,
        ),
    ] {
        let finding = finding(
            label,
            "src/hook.ts",
            &[
                ("src/hook.ts", HOOK),
                ("test/hook.test.tsx", &renders(imports, declarations, body)),
            ],
        )?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

#[test]
fn a_class_component_leads_to_what_its_methods_render() -> Result<(), String> {
    let leaf = "import { useWidth } from \"./hook\";\nconst Leaf = () => <p>{useWidth(1)}</p>;\nexport default Leaf;\n";
    let class = |superclass: &str, body: &str, rest: &str| {
        format!(
            "import React, {{ memo }} from \"react\";\nimport Leaf from \"./Leaf\";\nclass App extends {superclass} {{ {body} }}\n{rest}\n"
        )
    };
    let renders_leaf = "render() { return <Leaf />; }";
    let check = |label: &str, app: &str, import: &str, body: &str| {
        finding(
            label,
            "src/hook.ts",
            &[
                ("src/hook.ts", HOOK),
                ("src/Leaf.tsx", leaf),
                ("src/App.tsx", app),
                ("test/App.test.tsx", &renders(import, "", body)),
            ],
        )
    };
    let default = "import App from \"../src/App\";";
    let whole = "import { Whole } from \"../src/App\";";
    for (label, app, import, body) in [
        (
            "class-default",
            class("React.Component", renders_leaf, "export default App;"),
            default,
            "render(<App />)",
        ),
        (
            "class-generic",
            class(
                "Component<Props, State>",
                renders_leaf,
                "export default App;",
            ),
            default,
            "render(<App />)",
        ),
        (
            "class-own-base",
            class("Shell", renders_leaf, "export default App;"),
            default,
            "render(<App />)",
        ),
        (
            "class-memo",
            class(
                "React.PureComponent",
                "mounted() { return <Leaf />; }",
                "export const Whole = memo(App);",
            ),
            whole,
            "render(<Whole />)",
        ),
        (
            "class-wrapped",
            class(
                "React.Component",
                renders_leaf,
                "export const Whole = () => <main><App /></main>;",
            ),
            whole,
            "render(<Whole />)",
        ),
    ] {
        let finding = check(label, &app, import, body)?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    }
    let shadowed = "render() { const Leaf = () => <p>2</p>; return <Leaf />; }";
    for (label, app) in [
        (
            "class-other-export",
            class(
                "React.Component",
                "render() { return <p>2</p>; }",
                "export const Other = () => <Leaf />;\nexport default App;",
            ),
        ),
        (
            "class-shadowed",
            class("React.Component", shadowed, "export default App;"),
        ),
        // No framework calls a method of a plain class.
        (
            "class-plain",
            class(
                "Shell",
                "draw() { return <Leaf />; }",
                "export default App;",
            ),
        ),
    ] {
        let finding = check(label, &app, default, "render(<App />)")?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}
