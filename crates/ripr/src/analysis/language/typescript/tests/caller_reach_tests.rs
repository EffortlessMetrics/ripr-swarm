//! A changed function that tests run only through other functions (#21293).
//! Each positive is cut down from a real pull request whose tests fail when
//! the line is broken; each negative changes one part of it.

use super::*;

type Files<'a> = &'a [(&'a str, &'a str)];

const UNKNOWN: ExposureClass = ExposureClass::StaticUnknown;
const GAP: ExposureClass = ExposureClass::NoStaticPath;
const CODE: &str = "return n + 1;";
const CHANGED: &str = "export function width(n: number): number {\n  return n + 1;\n}\n";
const TEST_PERSIST: &str = "import { expect, it } from \"vitest\";\nimport { persist } from \"../src/persist\";\nit(\"persists\", () => {\n  expect(persist(1)).toBe(2);\n});\n";

/// The finding on `return n + 1;` of `file`.
fn finding(label: &str, file: &str, files: Files<'_>) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
    }
    let changed = files.iter().find(|(path, _)| *path == file);
    let line = changed.and_then(|(_, source)| source.lines().position(|line| line.contains(CODE)));
    let line = line.ok_or_else(|| format!("{label}: no changed line"))? + 1;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(file, &[(line, &format!("  {CODE}"))])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let found = result?.findings.into_iter().next();
    found.ok_or_else(|| format!("{label}: expected a finding"))
}

/// The verdict on `width` of `src/width.ts` where `persist` is the module
/// that uses it and `test` the only test file.
#[rustfmt::skip] // one file per line
fn class_of(label: &str, persist: &str, test: &str) -> Result<ExposureClass, String> {
    let files = [
        ("src/width.ts", CHANGED),
        ("src/persist.ts", persist),
        ("src/named.ts", "import { width } from \"./width\";\nexport default (n: number) => [n].map(width)[0];\nexport const none = (n: number) => n;\n"),
        ("test/persist.test.ts", test),
    ];
    let finding = finding(label, "src/width.ts", &files)?;
    let says = finding.missing.iter().any(|line| line.contains("leads to it"));
    assert_eq!(says, finding.class == UNKNOWN, "{label}");
    Ok(finding.class)
}

fn reached(label: &str, file: &str, files: Files<'_>, says: &str) -> Result<(), String> {
    let finding = finding(label, file, files)?;
    let missing = finding.missing.first().cloned().unwrap_or_default();
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    assert!(missing.contains(says), "{label}: {missing}");
    assert!(finding.related_tests.is_empty(), "{label}");
    let stop = crate::domain::StopReason::TransitiveReachUnresolved;
    assert_eq!(finding.stop_reasons, [stop], "{label}");
    let step = finding.recommended_next_step.unwrap_or_default();
    assert!(step.contains("No repair packet is emitted"), "{step}");
    Ok(())
}

#[test]
#[rustfmt::skip] // one file or row per line
fn a_test_of_code_that_leads_to_the_function_is_named() -> Result<(), String> {
    let persist = "`test/persist.test.ts` uses `persist`, whose code leads to it";
    // A curried factory, as in zustand `persist.ts`.
    reached("reach-callback", "src/persist.ts", &[
            ("src/persist.ts", "const width = (n: number) => (extra: number) => {\n  return n + 1;\n};\nconst impl = (config: any) => [config].map(width)[0](0);\nexport const persist = impl as unknown as (n: number) => number;\n"),
            ("test/persist.test.ts", TEST_PERSIST),
        ], persist)?;
    // A longer chain over modules, a barrel and a renamed import, as in
    // redux-toolkit `buildInitiate.ts`.
    reached("reach-chain", "src/width.ts", &[
            ("src/width.ts", CHANGED),
            ("src/module.ts", "import { width as measured } from \"./width\";\nexport const core = () => ({ init: (n: number) => ({ handlers: { measured }, n }) });\n"),
            ("src/create.ts", "import { core } from \"./index\";\nconst modules = [core()];\nexport const create = () => (n: number) => modules.map((m) => m.init(n))[0].n;\n"),
            ("src/index.ts", "export * from \"./module\";\nexport { create as persistWith } from \"./create\";\n"),
            ("src/persist.ts", "import * as all from \"./index\";\nexport const persist = all.persistWith();\n"),
            ("test/persist.test.ts", TEST_PERSIST),
        ], persist)?;
    // A member of the default-exported object, as in axios `utils.js`.
    let object = [
        ("src/utils.js", "const width = (n) => {\n  return n + 1;\n};\nconst other = () => 0;\nexport default { width, other };\n"),
        ("src/persist.js", "import utils from \"./utils.js\";\nexport class Report {\n  toJSON() {\n    return { size: utils.width(1) };\n  }\n}\nexport const zero = () => utils.other();\n"),
        ("test/persist.test.js", "import { expect, it } from \"vitest\";\nimport { Report } from \"../src/persist.js\";\nit(\"reports\", () => {\n  expect(new Report().toJSON()).toEqual({ size: 2 });\n});\n"),
    ];
    reached("reach-object", "src/utils.js", &object, "`test/persist.test.js` uses `Report.toJSON`, whose code leads to it")?;
    // Another member of the same object leads elsewhere.
    let mut zero = object;
    zero[2].1 = "import { expect, it } from \"vitest\";\nimport { zero } from \"../src/persist.js\";\nit(\"is zero\", () => {\n  expect(zero()).toBe(0);\n});\n";
    assert_eq!(finding("reach-other-member", "src/utils.js", &zero)?.class, GAP);
    Ok(())
}

/// A test takes the method from an object that the code around it makes.
#[test]
#[rustfmt::skip] // one row per line
fn a_method_of_an_object_made_around_the_tests_counts() -> Result<(), String> {
    let source = "import { width } from \"./width\";\nexport class Service {\n  persist(n: number) { return [n].map(width)[0]; }\n  plain(n: number) { return n; }\n  #own(n: number) { return [n].map(width)[0]; }\n  big(n: number) { return this.#own(n); }\n  other(s: Service) { return s.#own(1); }\n  calledCount(n: number) { return [n].map(width)[0]; }\n  get ready() { return [1].map(width)[0] > 0; }\n  checked(n: number) { assert(this.ready); return n; }\n}\nexport const api = { persist: (n: number) => [n].map(width)[0] };\n";
    let called = [
        "let s: Service;\nbeforeEach(() => { s = new Service(); });\nit(\"a\", () => { expect(s.persist(1)).toBe(2); });",
        "const s = new Service();\nit(\"a\", () => { expect(s.persist(1)).toBe(2); });",
        "const make = () => new Service();\nlet s: Service;\nbeforeEach(() => { s = make(); });\nit(\"a\", () => { expect(s.persist(1)).toBe(2); });",
        "const { persist } = api;\nit(\"a\", () => { expect(persist(1)).toBe(2); });",
        "describe(\"s\", () => { class Own extends Service {}\nlet s: Own; beforeEach(() => { s = new Own(); }); it(\"a\", () => { expect(s.persist(1)).toBe(2); }); });",
        "const setup = () => { const s = new Service(); return { s }; };\nit(\"a\", () => { const { s } = setup(); expect(s.persist(1)).toBe(2); });",
        "let s: Service;\nbeforeEach(async () => { const m = await Test.create({ providers: [Service] }).compile(); s = m.get(Service); });\nit(\"a\", () => { expect(s.persist(1)).toBe(2); });",
        "it(\"a\", () => { const at = { s: new Service() }; expect(at.s.calledCount(1)).toBe(2); });",
        "it(\"a\", () => { expect(new Service().checked(1)).toBe(1); });",
        "it(\"a\", () => { expect(new Service().big(1)).toBe(2); });",
        "class Own extends Service { persist = vi.fn((n: number) => super.persist(n)); }\nit(\"a\", () => { expect(new Own().persist(1)).toBe(2); });",
        "class Own extends Service { persist(n: number) { return super.persist(n); } }\nit(\"a\", () => { expect(new Own().persist(1)).toBe(2); });",
        "it(\"a\", () => { expect(new Service().other(new Service())).toBe(2); });",
        "it(\"a\", () => { expect(inject(Service).persist(1)).toBe(2); });",
        "beforeEach(function () { this.s = new Service(); });\nit(\"a\", function () { expect(this.s.persist(1)).toBe(2); });",
        "it.each([[\"a\", api]])(\"%s\", (_, it) => { expect(it.persist(1)).toBe(2); });",
    ];
    let not_called = [
        "let s: Service;\nbeforeEach(() => { s = new Service(); });\nit(\"b\", () => { expect(s.plain(1)).toBe(1); });",
        // Another object has a method of that name.
        "let s: Service;\nconst repo = { persist: vi.fn() };\nbeforeEach(() => { repo.persist.mockReturnValue(1); s = new Service(repo); });\nit(\"a\", () => { expect(s.plain(1)).toBe(1); expect(repo.persist).toHaveBeenCalledWith(1); });",
        "describe(\"s\", () => { let s: Service; beforeEach(() => { s = new Service(); }); it(\"a\", () => { expect(s.plain(1)).toBe(1); }); });\ndescribe(\"o\", () => { let s: Other; beforeEach(() => { s = new Other(); }); it(\"a\", () => { expect(s.persist(1)).toBe(1); }); });",
        "let s: Service;\nbeforeEach(() => { s = new Service(); });\nit(\"a\", async () => { const seen = await s.plain(1); expect(seen.persist(1)).toBe(1); });",
        "let s: Service;\nbeforeEach(() => { s = new Service(); });\nit(\"a\", () => { expect(s.plain(1).persist(1)).toBe(1); });",
        "const setup = () => { const repo = { persist: vi.fn() }; return { repo, s: new Service(repo) }; };\nit(\"a\", () => { const at = setup(); at.repo.persist.mockReturnValue(1); expect(at.s.plain(1)).toBe(1); expect(at.repo.persist).toHaveBeenCalledWith(1); expect(at.repo.persist).to.have.been.calledWith(1); expect(at.repo.persist).to.have.been.calledOnce; sinon.assert.notCalled(at.repo.persist); });",
        // A stand-in runs, or nothing does.
        "class Fake extends Service { persist(n: number) { return n; } }\nit(\"a\", () => { expect(new Fake().persist(1)).toBe(1); });",
        "class Fake extends Service { persist = vi.fn(); }\nit(\"a\", () => { const s = new Fake(); go(s); expect(s.persist).toHaveBeenCalledWith(1); });",
        "class Own extends Service { a = 1; }\nit(\"a\", () => { const s = new Own(); expect(s.persist).toBeDefined(); });",
        "class Fake extends Service { persist(n: number) { return this.repo.persist(n); } }\nit(\"a\", () => { expect(new Fake().persist(1)).toBe(1); });",
        "class Own extends Service { #own(n: number) { return n; } small(n: number) { return this.#own(n); } }\nit(\"a\", () => { expect(new Own().small(1)).toBe(1); });",
        "let s: any;\nbeforeEach(() => { s = m.get(Service); });\nit(\"a\", () => { go(); expect(s.persist).toHaveBeenCalled(); expect(vi.mocked(s.persist)).toHaveBeenCalledTimes(1); });",
        "let s: Service;\nbeforeEach(() => { s = new Service(); });\nit(\"a\", () => { s.persist = vi.fn(() => 2); expect(s.persist(1)).toBe(2); });",
        "let s: Service;\nbeforeEach(() => { s = new Service(); });\nit.skip(\"a\", () => { expect(s.persist(1)).toBe(2); });it(\"b\", () => { expect(s.plain(1)).toBe(1); });",
        "let s: Service;\nbeforeEach(() => { s = new Service(); });\nit(\"a\", () => { expect(s.persist).toBeDefined(); });it(\"b\", () => { expect(s.plain(1)).toBe(1); });",
        // No test that runs it asserts.
        "let s: Service;\nbeforeEach(() => { s = new Service(); });\nit(\"a\", () => { s.persist(1); });it(\"b\", () => { expect(s.plain(1)).toBe(1); });",
        "describe(\"s\", () => { let s: any; beforeEach(() => { s = new Service(); }); it(\"a\", () => { s.persist(1); }); it(\"b\", () => { expect(s.plain(1)).toBe(1); }); });",
    ];
    for (at, tests) in called.iter().chain(&not_called).enumerate() {
        let test = format!("import {{ beforeEach, describe, expect, it, vi }} from \"vitest\";\nimport {{ Service, api }} from \"../src/persist\";\n{tests}\n");
        let expected = if at < called.len() { UNKNOWN } else { GAP };
        assert_eq!(class_of("made", source, &test)?, expected, "{tests}");
    }
    Ok(())
}

/// An import of the function itself that does not resolve has its own message
/// and next step, which name what to add to `tsconfig.json`.
#[test]
#[rustfmt::skip] // one row per line
fn an_unresolved_import_of_the_function_keeps_its_own_message() -> Result<(), String> {
    let test = format!("import {{ width }} from \"~lib/width\";\n{TEST_PERSIST}it(\"w\", () => {{ expect(width(1)).toBe(2); }});\n");
    let files = [
        ("src/width.ts", CHANGED),
        ("src/persist.ts", "import { width } from \"./width\";\nexport const persist = (n: number) => [n].map(width)[0];\n"),
        ("test/persist.test.ts", &test),
    ];
    let finding = finding("reach-alias", "src/width.ts", &files)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    let missing = finding.missing.first().cloned().unwrap_or_default();
    assert!(missing.contains("~lib/width"), "{missing}");
    Ok(())
}

/// A default export whose members ripr does not know leads to most of a
/// package: calling it says something, reading a member of it does not.
#[test]
#[rustfmt::skip] // one row per line
fn a_whole_default_export_counts_only_when_the_test_uses_it_whole() -> Result<(), String> {
    let test = |uses: &str| format!("import {{ expect, it }} from \"vitest\";\nimport lib from \"../src/persist\";\nconst size = () => {uses};\nit(\"has a size\", () => {{\n  expect(size()).toBe(2);\n}});\n");
    let lib = "import { width } from \"./width\";\nconst create = (deps: any): any => Object.assign((n: number) => deps.width(n), { zero: () => 0 });\nconst lib = create({ width });\nexport default lib;\n";
    for (label, uses, expected) in [
        ("default-called", "lib(1)", &UNKNOWN),
        ("default-handed-on", "[1].map(lib)[0]", &UNKNOWN),
        ("default-member", "lib.zero()", &GAP),
        ("default-typeof", "typeof lib === \"function\"", &GAP),
        ("default-computed-member", "lib[\"zero\"]()", &GAP),
    ] {
        assert_eq!(&class_of(label, lib, &test(uses))?, expected, "{label}");
    }
    Ok(())
}

/// Nearly every test of a package calls its entry, so that call says nothing
/// about a function deep inside; it does about one a single step below.
#[test]
#[rustfmt::skip] // one row per line
fn a_package_entry_says_nothing_about_a_function_deep_inside() -> Result<(), String> {
    let inner = "import { width } from \"./width\";\nexport class Inner {\n  constructor(readonly n: number) {}\n  run() {\n    return width(this.n);\n  }\n}\n";
    let entry = "import { Inner } from \"./inner\";\nconst lib = (n: number) => new Inner(n).run();\nexport default lib;\n";
    let named = "import { Inner } from \"./inner\";\nexport const lib = (n: number) => new Inner(n).run();\n";
    let near = "import { width } from \"./width\";\nconst lib = (n: number) => width(n);\nexport default lib;\n";
    let test = |import: &str, module: &str| format!("import {{ expect, it }} from \"vitest\";\nimport {import} from \"../src/{module}\";\nit(\"runs\", () => {{\n  expect(lib(1)).toBe(2);\n}});\n");
    let user = "import lib from \"./tool\";\nexport const twice = (n: number) => lib(lib(n));\n";
    for (label, module, source, import, other, expected) in [
        ("entry-index-deep", "index", entry, "lib", "", &GAP),
        ("entry-only-tested-deep", "tool", entry, "lib", "", &GAP),
        ("entry-near", "index", near, "lib", "", &UNKNOWN),
        ("entry-named", "index", named, "{ lib }", "", &UNKNOWN),
        ("inner-default-export", "tool", entry, "lib", user, &UNKNOWN),
    ] {
        let files = [
            ("src/width.ts", CHANGED),
            ("src/inner.ts", inner), ("src/user.ts", other),
            (&format!("src/{module}.ts"), source),
            ("test/lib.test.ts", &test(import, module)),
        ];
        let class = finding(label, "src/width.ts", &files)?.class;
        assert_eq!(&class, expected, "{label}");
    }
    Ok(())
}

#[test]
#[rustfmt::skip] // one row per line
fn a_function_no_tested_code_leads_to_keeps_no_test_found() -> Result<(), String> {
    let caller = "import { width } from \"./width\";\nexport const persist = (n: number) => [n].map(width)[0];\nexport const plain = (n: number) => n;\n";
    let uses_plain = "import { expect, it } from \"vitest\";\nimport { plain } from \"../src/persist\";\nit(\"is plain\", () => {\n  expect(plain(1)).toBe(1);\n});\n";
    let asserts_nothing = "import { it } from \"vitest\";\nimport { persist } from \"../src/persist\";\nit(\"runs\", () => {\n  persist(1);\n});\n";
    let typed = "import type { width } from \"./width\";\nexport const persist = (n: number) => { const f: typeof width | undefined = undefined; return f ?? n + 1; };\n";
    let same_name = "const width = (n: number) => n;\nexport const persist = (n: number) => [n].map(width)[0] + 1;\n";
    let shadowed = "import { width } from \"./width\";\nexport const persist = (n: number, width = (m: number) => m) => width(n) + 1;\nexport const used = width;\n";
    let mocked = |module: &str| format!("{}vi.mock(\"{module}\", () => ({{ width: () => 2, persist: () => 2 }}));\n", TEST_PERSIST.replace("expect, it }", "expect, it, vi }"));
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
        ("unreached-mock-caller", caller, &mocked("../src/persist")),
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
        assert_eq!(class_of(label, persist, test)?, GAP, "{label}");
    }
    Ok(())
}

/// A test that never runs, or that only looks at the caller, runs none of its
/// code: the function keeps its gap (#21293).
#[test]
#[rustfmt::skip] // one row per line
fn a_test_that_never_calls_the_caller_keeps_the_gap() -> Result<(), String> {
    let caller = "import { width } from \"./width\";\nexport const persist = (n: number) => [n].map(width)[0];\nexport const plain = (n: number) => n;\nexport const api = { persist: (n: number) => [n].map(width)[0], plain };\nexport const named = { persist };\nexport const value = { persist: persist(1) };\nexport const table = [1].map(width);\n";
    let other = "it(\"is plain\", () => {\n  expect(plain(1)).toBe(1);\n});\n";
    for (label, statement, expected) in [
        ("looks-called", "it(\"a\", () => { expect(persist(1)).toBe(2); });", &UNKNOWN),
        ("looks-handed-on", "it(\"a\", () => { expect([1].map(persist)).toEqual([2]); });", &UNKNOWN),
        ("looks-throws", "it(\"a\", () => { expect(persist).not.toThrow(); });", &UNKNOWN),
        ("looks-skip-if", "it.skipIf(process.env.CI)(\"a\", () => { expect(persist(1)).toBe(2); });", &UNKNOWN),
        ("looks-skip", "it.skip(\"a\", () => { expect(persist(1)).toBe(2); });", &GAP),
        ("looks-skip-each", "it.skip.each([1])(\"a\", (n) => { expect(persist(n)).toBe(2); });", &GAP),
        ("looks-skip-suite", "describe.skip(\"s\", () => { it(\"a\", () => { expect(persist(1)).toBe(2); }); });", &GAP),
        ("looks-defined", "it(\"a\", () => { expect(persist).toBeDefined(); });", &GAP),
        ("looks-not-undefined", "it(\"a\", () => { expect(persist).not.toBeUndefined(); });", &GAP),
        ("looks-type", "it(\"a\", () => { expect(persist).toBeTypeOf(\"function\"); });", &GAP),
        // Only the other test of the file asserts.
        ("looks-asserts-nothing", "it(\"a\", () => { persist(1); });", &GAP),
        ("looks-own-helper", "const run = (n: number) => { expect(persist(n)).toBe(2); };\nit(\"a\", () => { run(1); });", &UNKNOWN),
        ("looks-own-helper-asserts-nothing", "const run = (n: number) => { persist(n); };\nit(\"a\", () => { run(1); });", &GAP),
        ("looks-global-helper", "it(\"a\", () => { mustBeTwo(persist(1)); });", &UNKNOWN),
        ("looks-hoisted-helper", "it(\"a\", () => { mustBeTwo(persist(1)); });\nfunction mustBeTwo(n: number) { if (n !== 2) throw 1; }", &UNKNOWN),
        ("looks-literal-object", "const opts = { n: 1 };\nit(\"a\", () => { persist(opts.n); });", &GAP),
        ("looks-todo-first", "describe(\"s\", () => { it.todo(\"later\"); it(\"a\", () => { expect(persist(1)).toBe(2); }); });", &UNKNOWN),
        ("looks-other-skip", "it(\"a\", () => { reader.skip(); expect(persist(1)).toBe(2); });", &UNKNOWN),
        ("looks-test-describe", "test.describe(\"s\", () => { test(\"a\", () => { expect(persist(1)).toBe(2); }); });", &UNKNOWN),
        ("looks-test-hook", "let v = 0;\ntest.beforeEach(() => { v = persist(1); });\ntest(\"a\", () => { expect(v).toBe(2); });", &UNKNOWN),
        ("looks-shared-variable", "let v = 0;\nit(\"a\", () => { v = persist(1); });\nit(\"b\", () => { expect(v).toBe(2); });", &UNKNOWN),
        ("looks-stub", "it(\"a\", () => { sinon.stub(sizes, \"width\").returns(2); expect(persist(1)).toBe(2); });", &GAP),
        ("looks-mock-method", "it(\"a\", (t) => { t.mock.method(sizes, \"width\", () => 2); expect(persist(1)).toBe(2); });", &GAP),
        ("looks-other-spy", "describe(\"persist\", () => { it(\"a\", () => { vi.spyOn(console, \"warn\"); expect(persist(1)).toBe(2); }); });", &UNKNOWN),
        ("looks-suite-helper", "describe(\"s\", () => { const same = (n: number, m: number) => { expect(n).toBe(m); };\n it(\"a\", () => { same(persist(1), 2); }); });", &UNKNOWN),
        ("looks-context", "it(\"a\", (t) => { t.is(persist(1), 2); });", &UNKNOWN),
        ("looks-throws-itself", "it(\"a\", () => { if (persist(1) !== 2) throw new Error(\"bad\"); });", &UNKNOWN),
        ("looks-literal", "const ONE = 1;\nit(\"a\", () => { persist(ONE); });", &GAP),
        ("looks-suite-literal", "describe(\"s\", () => { const one = 1; it(\"a\", () => { persist(one); }); });", &GAP),
        ("looks-specify", "specify(\"a\", () => { persist(1); });", &GAP),
        ("looks-specify-asserts", "specify(\"a\", () => { expect(persist(1)).toBe(2); });", &UNKNOWN),
        ("looks-skip-option", "it(\"a\", { skip: true }, () => { expect(persist(1)).toBe(2); });", &GAP),
        ("looks-skip-context", "it(\"a\", (t) => { t.skip(); expect(persist(1)).toBe(2); });", &GAP),
        ("looks-skip-context-if", "it(\"a\", (t) => { t.skip(process.env.CI); expect(persist(1)).toBe(2); });", &UNKNOWN),
        ("looks-xspecify", "xspecify(\"a\", () => { expect(persist(1)).toBe(2); });", &GAP),
        ("looks-namespace", "import * as api from \"../src/persist\";\nit(\"a\", () => { expect(api.persist).toBeDefined(); expect(typeof api.persist).toBe(\"function\"); });", &GAP),
        ("looks-namespace-called", "import * as api from \"../src/persist\";\nit(\"a\", () => { expect(api.persist).toBeDefined(); expect(api.persist(1)).toBe(2); });", &UNKNOWN),
        ("looks-soft", "it(\"a\", () => { expect.soft(persist, \"exported\").toBeDefined(); expect(!!persist).toBe(true); });", &GAP),
        ("looks-chai", "it(\"a\", () => { expect(persist).to.exist; expect(persist).to.be.a(\"function\"); });", &GAP),
        ("looks-length", "it(\"a\", () => { expect(persist.length).toBe(1); });", &GAP),
        ("looks-member", "import { api, named, value } from \"../src/persist\";\nit(\"a\", () => { expect(api.persist).toBeTypeOf(\"function\"); expect(api.plain(1)).toBe(1); });", &GAP),
        ("looks-member-by-name", "import { api, named, value } from \"../src/persist\";\nit(\"a\", () => { expect(named.persist).toBeDefined(); });", &GAP),
        ("looks-member-value", "import { api, named, value } from \"../src/persist\";\nit(\"a\", () => { expect(value.persist).toBe(2); });", &UNKNOWN),
        ("looks-member-called", "import { api, named, value } from \"../src/persist\";\nit(\"a\", () => { expect(named.persist(1)).toBe(2); });", &UNKNOWN),
        ("looks-value", "import { table } from \"../src/persist\";\nit(\"a\", () => { expect(table).toEqual([2]); });", &UNKNOWN),
        ("looks-template", "it.each`n\n${1}`(\"a\", ({ n }) => { expect(persist(n)).toBe(2); });", &UNKNOWN),
        ("looks-template-asserts-nothing", "it.each`n\n${1}`(\"a\", ({ n }) => { persist(n); });", &GAP),
        ("looks-template-skip", "it.skip.each`n\n${1}`(\"a\", ({ n }) => { expect(persist(n)).toBe(2); });", &GAP),
        ("looks-template-skip-suite", "describe.skip.each`n\n${1}`(\"s\", ({ n }) => { it(\"a\", () => { expect(persist(n)).toBe(2); }); });", &GAP),
        ("looks-for-asserts-nothing", "it.for([1])(\"a\", (n) => { persist(n); });", &GAP),
        ("looks-for-context", "it.for([1])(\"a\", (n, t) => { t.is(persist(n), 2); });", &UNKNOWN),
        ("looks-each-asserts-nothing", "it.each([1])(\"a\", (n) => { persist(n); });", &GAP),
        ("looks-static-type", "it(\"a\", () => { expectTypeOf(persist(1)).toBeNumber(); });", &GAP),
    ] {
        let test = format!("import {{ describe, expect, expectTypeOf, it, test, vi }} from \"vitest\";\nimport {{ persist, plain }} from \"../src/persist\";\n{statement}\n{other}");
        assert_eq!(&class_of(label, caller, &test)?, expected, "{label}");
    }
    Ok(())
}

/// A name that now stands for something else leads to that (#22211).
#[test]
#[rustfmt::skip] // one row per line
fn a_name_that_stands_for_something_else_leads_there() -> Result<(), String> {
    let util = "const util = { size: (n: number) => [n].map(width)[0], none: () => 0 };\n";
    let calls = "expect(persist(1)).toBe(2);";
    let looks = "expect(persist).toBeDefined();";
    for (label, persist, body, expected) in [
        ("write-none", "export const persist = (n: number) => util.size(n);", calls, &UNKNOWN),
        ("write-member", "util.size = (n: number) => n;\nexport const persist = (n: number) => util.size(n);", calls, &GAP),
        ("write-assign", "Object.assign(util, { size: (n: number) => n });\nexport const persist = (n: number) => util.size(n);", calls, &GAP),
        ("write-other", "Object.assign(util, { none: () => 1 });\nexport const persist = (n: number) => util.size(n);", calls, &UNKNOWN),
        ("write-wraps", "util.size = twice(util.size);\nexport const persist = (n: number) => util.size(n);", calls, &UNKNOWN),
        ("write-prototype", "class S { size(n: number) { return [n].map(width)[0]; } }\nS.prototype.size = (n: number) => n;\nexport const persist = (n: number) => new S().size(n);", calls, &GAP),
        ("write-mixin", "class S { size(n: number) { return [n].map(width)[0]; } }\nObject.assign(S.prototype, { size: (n: number) => n });\nexport const persist = (n: number) => new S().size(n);", calls, &GAP),
        ("write-kept", "const old = util.size;\nutil.size = (n: number) => old(n);\nexport const persist = (n: number) => util.size(n);", calls, &UNKNOWN),
        ("write-same-name", "util.size = (n: number) => other.size(n);\nexport const persist = (n: number) => util.size(n);", calls, &GAP),
        ("write-own-exports", "const exports = { size: wide };\nexports.size = (n: number) => n;\nexport const persist = (n: number) => exports.size(n);\nfunction wide(n: number) { return [n].map(width)[0]; }", calls, &GAP),
        ("write-twice", "const own = { size: () => [1].map(width)[0], size: () => 2 };\nexport const persist = (n: number) => own.size();", calls, &GAP),
        ("attach-called", "function S() {}\nS.prototype.size = (n: number) => [n].map(width)[0];\nexport const persist = (n: number) => new S().size(n);", calls, &UNKNOWN),
        ("attach-other", "function S() {}\nS.prototype.size = (n: number) => [n].map(width)[0];\nS.none = (n: number) => n;\nexport const persist = (n: number) => S.none(n);", calls, &GAP),
        // The member of another object, or of a parameter.
        ("join-other", "const own = { size: () => 0 };\nexport const persist = (n: number) => util.none() + own.size();", calls, &GAP),
        ("join-parameter", "export const persist = (n: any) => util.none() + n.size(1);", calls, &GAP),
        ("join-taken", "export const persist = (n: number) => { const { size } = util; return size(n); };", calls, &UNKNOWN),
        ("join-made", "class S { size(n: number) { return [n].map(width)[0]; } }\nexport const persist = (n: number) => { const s = new S(); return s.size(n); };", calls, &UNKNOWN),
        // Another name of a function is a function.
        ("alias-looked-at", "const own = (n: number) => [n].map(width)[0];\nexport const persist = own as any;", looks, &GAP),
        ("alias-either", "const own = (n: number) => [n].map(width)[0];\nexport const persist = globalThis.fast ?? own;", looks, &GAP),
        ("alias-value", "const own = [1].map(width)[0];\nexport const persist = own;", "expect(persist).toBe(2);", &UNKNOWN),
        ("alias-fallback", "const own = 3;\nexport const persist = [1].map(width)[0] || own;", "expect(persist).toBe(2);", &UNKNOWN),
        // An export beside `export *` wins.
        ("star-own", "export * from \"./width\";\nexport const width = (n: number) => n;", "expect(maps()).toEqual([1]);", &GAP),
        ("star-forward", "export * from \"./width\";\nexport { other as width } from \"other\";", "expect(maps()).toEqual([1]);", &GAP),
        ("star-only", "export * from \"./width\";", "expect(maps()).toEqual([2]);", &UNKNOWN),
        ("namespace-default", "export default (n: number) => [n].map(width)[0];", "expect(all.default(1)).toBe(2);", &UNKNOWN),
        ("namespace-other", "export default (n: number) => [n].map(width)[0];\nexport const none = () => 0;", "expect(all.none()).toBe(0);", &GAP),
        // Any use of a namespace is no use of its default export.
        ("default-of-another", "import * as d from \"./named\";\nexport const persist = (n: number) => d.none(n);", calls, &GAP),
        ("default-of-namespace", "import * as d from \"./named\";\nexport const persist = (n: number) => d.default(n);", calls, &UNKNOWN),
    ] {
        let import = if label.starts_with("star") { "" } else { "import { width } from \"./width\";\n" };
        let source = format!("{import}{}{persist}\n", if persist.contains("util") { util } else { "" });
        let test = format!("import {{ expect, it }} from \"vitest\";\nimport * as all from \"../src/persist\";\nimport {{ persist }} from \"../src/persist\";\nconst maps = () => [1].map(all.width);\nit(\"a\", () => {{ {body} }});\n");
        assert_eq!(&class_of(label, &source, &test)?, expected, "{label}");
    }
    Ok(())
}

const CAUGHT: &str = "import { width } from \"./width\";\nconst refuse = (n: number) => { throw new RangeError(String([n].map(width)[0])); };\nexport const persist = (n: number) => {\n  try {\n    return refuse(n);\n  } catch (e: any) {\n    return e.message;\n  }\n};\n";

const WRAPPED: &str = "import { width } from \"./width\";\nimport { attempt } from \"attempt\";\nconst run = (n: number) => {\n  if (n > 9) {\n    throw new RangeError(String([n].map(width)[0]));\n  }\n  return n;\n};\nexport const persist = (n: number) => attempt(() => run(n));\n";

/// As in ufo's `toASCII`: what only a `throw` reads is noticed by a test that
/// looks for an error, not by one that checks a value.
#[test]
#[rustfmt::skip] // one file or row per line
fn code_that_only_throws_takes_a_test_that_looks_for_an_error() -> Result<(), String> {
    let thrown = "import { width } from \"./width\";\nfunction fail(n: number): never {\n  throw new RangeError(`too wide: ${[n].map(width)}`);\n}\nexport const persist = (n: number) => (n > 9 ? fail(n) : n);\n";
    let inline = "import { width } from \"./width\";\nexport const persist = (n: number) => {\n  if (n > 9) {\n    throw new RangeError([n].map(width).join());\n  }\n  return n;\n};\n";
    let both = "import { width } from \"./width\";\nexport const persist = (n: number) => {\n  const wide = [n].map(width)[0];\n  if (n > 9) {\n    throw new RangeError([n].map(width).join());\n  }\n  return wide;\n};\n";
    let throws = "expect(() => persist(10)).toThrow(\"11\");";
    let cases: [(&str, &ExposureClass, &[&str]); 7] = [
        (thrown, &GAP, &["expect(persist(1)).toBe(1);"]),
        (inline, &GAP, &[
                "expect(persist(1)).toBe(1);",
                "expect(1).toBe(1); });\n[[1]].forEach((row) => { it(\"b\", () => { expect(persist(row[0])).toBe(1); }); });\nit(\"c\", () => { expect(2).toBe(2);",
                "expect(persist(1)).toBe(1); });\nit(\"b\", () => { expect(() => JSON.parse(\"\")).toThrow();",
        ]),
        (both, &UNKNOWN, &["expect(persist(1)).toBe(1);"]),
        (thrown, &UNKNOWN, &[throws]),
        (inline, &UNKNOWN, &[
                throws,
                "try { persist(10); } catch (e) { expect(String(e)).toBe(\"11\"); }",
                "const said = await Promise.resolve(10).then(persist).then(() => \"\", (e) => e.message); expect(said).toBe(\"11\");",
                "expect(1).toBe(1); });\nfunction body() { expect(() => persist(10)).toThrow(\"11\"); }\nit(\"b\", body);\nit(\"c\", () => { expect(2).toBe(2);",
                "expect(got.message).toBe(\"11\"); });\nlet got: any;\nbeforeEach(() => { try { persist(10); } catch (e) { got = e; } });\nit(\"b\", () => { expect(1).toBe(1);",
                "refuses(() => persist(10)); });\nit(\"b\", () => { expect(1).toBe(1);",
        ]),
        (CAUGHT, &UNKNOWN, &["expect(persist(10)).toBe(\"11\");"]),
        (WRAPPED, &UNKNOWN, &["expect(persist(10)).toBe(\"11\");"]),
    ];
    for (persist, expected, body) in cases.iter().flat_map(|(persist, expected, bodies)| bodies.iter().map(move |body| (persist, expected, body))) {
        let test = format!("import {{ expect, it }} from \"vitest\";\nimport {{ persist }} from \"../src/persist\";\nconst refuses = (run: () => unknown) => {{ expect(run).toThrow(\"11\"); }};\nit(\"a\", async () => {{ {body} }});\n");
        assert_eq!(&class_of("throw", persist, &test)?, *expected, "{body}");
    }
    Ok(())
}

/// `const r = lib.width(1)` around the tests is a value of the changed function
/// under any of its names (#21293).
#[test]
fn a_value_of_an_alias_is_the_test_graphs_to_read() -> Result<(), String> {
    let source =
        format!("{CHANGED}export const same = width as any;\nexport default {{ width }};\n");
    let import =
        "import { expect, it } from \"vitest\";\nimport lib, { same } from \"../src/width\";\n";
    for (code, checked, expected) in [
        ("let r = lib.width(1);", "r", &GAP),
        ("const o = { r: same(1) };", "o.r", &GAP),
        ("const get = () => lib.width(1);", "get()", &UNKNOWN),
        ("const get = () => same(1);", "get()", &UNKNOWN),
    ] {
        let test = format!("{import}{code}\nit(\"a\", () => {{ expect({checked}).toBe(2); }});\n");
        let files = [
            ("src/width.ts", source.as_str()),
            ("test/width.test.ts", &test),
        ];
        assert_eq!(
            &finding("alias-value", "src/width.ts", &files)?.class,
            expected,
            "{code}"
        );
    }
    Ok(())
}

/// What `require` gives is the last value of each export (#21293).
#[test]
#[rustfmt::skip] // one row per line
fn require_gives_the_last_value_of_each_export() -> Result<(), String> {
    let named = "const { persist } = require(\"../src/persist\");\nit(\"a\", () => { expect(persist(1)).toBe(2); });\n";
    let whole = "const m = require(\"../src/persist\");\nit(\"a\", () => { expect(m.persist(1)).toBe(2); });\n";
    let below = "const { util } = require(\"../src/persist\");\nit(\"a\", () => { expect(util.persist(1)).toBe(2); });\n";
    let called = "const persist = require(\"../src/persist\");\nit(\"a\", () => { expect(persist(1)).toBe(2); });\n";
    for (label, exports, test, expected) in [
        ("cjs-named", "exports.persist = wide;", named, &UNKNOWN),
        ("cjs-named-whole", "exports.persist = wide;", whole, &UNKNOWN),
        ("cjs-object-whole", "module.exports = { persist: wide, plain };", whole, &UNKNOWN),
        ("cjs-function", "module.exports = wide;", called, &UNKNOWN),
        ("cjs-attached", "module.exports = plain;\nmodule.exports.persist = wide;", whole, &UNKNOWN),
        ("cjs-wraps", "exports.persist = wide;\nexports.persist = twice(exports.persist);", named, &UNKNOWN),
        ("cjs-same-object", "exports.persist = wide;\nmodule.exports = exports;", named, &UNKNOWN),
        ("cjs-void-first", "exports.persist = void 0;\nexports.persist = wide;", named, &UNKNOWN),
        ("cjs-object-other", "module.exports = { wide, persist: plain };", whole, &GAP),
        ("cjs-twice", "exports.persist = wide;\nexports.persist = plain;", named, &GAP),
        ("cjs-member-again", "module.exports = { persist: wide };\nmodule.exports.persist = plain;", named, &GAP),
        ("cjs-replaced", "exports.persist = wide;\nmodule.exports = { persist: plain };", named, &GAP),
        ("cjs-detached", "module.exports = { persist: plain };\nexports.persist = wide;", named, &GAP),
        ("cjs-nested", "exports.util = {};\nexports.util.persist = wide;\nexports.persist = plain;", named, &GAP),
        ("cjs-chained", "exports = module.exports = {};\nexports.persist = wide;", named, &UNKNOWN),
        ("cjs-chained-over", "exports.persist = wide;\nexports = module.exports = { persist: plain };", named, &GAP),
        ("cjs-chained-names", "exports.wide = wide;\nexports.persist = exports.wide = plain;", named, &GAP),
        ("cjs-chained-both", "module.exports = exports = { persist: wide };\nexports.persist = plain;", named, &GAP),
        ("cjs-chained-add", "module.exports = exports = {};\nexports.persist = wide;", named, &UNKNOWN),
        ("cjs-back", "exports.persist = plain;\nmodule.exports = { persist: wide };\nmodule.exports = exports;", named, &GAP),
        ("cjs-or-set", "exports.persist = plain;\nexports.persist ||= wide;", named, &GAP),
        ("cjs-below", "const util = { persist: wide };\nexports.util = util;\nexports.util.persist = plain;", below, &GAP),
        ("cjs-below-object", "module.exports = { util: { persist: wide } };\nmodule.exports.util.persist = plain;", below, &GAP),
        ("cjs-below-new", "exports.util = {};\nexports.util.persist = wide;", below, &UNKNOWN),
        ("cjs-object-assign", "module.exports = { persist: wide };\nObject.assign(module.exports, { persist: plain });", named, &GAP),
        ("cjs-reexport-over", "const base = require(\"./base\");\nmodule.exports = base;\nmodule.exports.persist = plain;", named, &GAP),
        ("cjs-default-beside", "module.exports = plain;\nmodule.exports.default = wide;", called, &GAP),
    ] {
        let source = format!("const {{ width }} = require(\"./width\");\nconst wide = (n) => [n].map(width)[0];\nconst plain = (n) => n;\n{exports}\n");
        let files = [
            ("src/width.js", "function width(n) {\n  return n + 1;\n}\nmodule.exports = { width };\n"),
            ("src/persist.js", &source),
            ("src/base.js", "const { width } = require(\"./width\");\nmodule.exports = { persist: (n) => [n].map(width)[0] };\n"),
            ("test/persist.test.js", test),
        ];
        assert_eq!(&finding(label, "src/width.js", &files)?.class, expected, "{label}");
    }
    Ok(())
}

/// `exports.width = (n) => ..`, as picomatch `lib/utils.js` writes its
/// functions, is followed like a declaration (#20609).
#[test]
fn a_function_written_on_exports_is_followed() -> Result<(), String> {
    let written = "exports.width = (n) => {\n  return n + 1;\n};\n";
    let whole = "const u = require(\"./width\");\n";
    let used = "exports.persist = (n) => [n].map(u.width)[0];\n";
    let called = "exports.persist = (n) => u.width(n) * 2;\n";
    for (label, after, persist, expected) in [
        ("exports-fn", "", used, &UNKNOWN),
        ("exports-fn-called", "", called, &UNKNOWN),
        (
            "exports-fn-other",
            "exports.other = (n) => n;\n",
            "exports.persist = (n) => u.other(n);\n",
            &GAP,
        ),
    ] {
        let width = format!("{written}{after}");
        let persist = format!("{whole}{persist}");
        let files = [
            ("src/width.js", width.as_str()),
            ("src/persist.js", persist.as_str()),
            (
                "test/persist.test.js",
                "const { persist } = require(\"../src/persist\");\nit(\"a\", () => { expect(persist(1)).toBe(2); });\n",
            ),
        ];
        let class = finding(label, "src/width.js", &files)?.class;
        assert_eq!(&class, expected, "{label}");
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
#[rustfmt::skip] // one call per line
fn the_test_named_after_the_module_is_preferred() -> Result<(), String> {
    let source = "const width = (n: number) => (extra: number) => {\n  return n + 1;\n};\nexport const persist = [width].map((make) => make(1))[0];\n";
    let devtools = ("test/devtools.test.ts", TEST_PERSIST);
    let named = [("src/persist.ts", source), devtools, ("test/persist.async.test.ts", TEST_PERSIST)];
    reached("reach-named-suite", "src/persist.ts", &named, "`test/persist.async.test.ts` uses `persist`")?;
    // Another test of the file has a local of the same name.
    let local = format!("{TEST_PERSIST}it(\"is local\", () => {{\n  const persist = 1;\n  expect(persist).toBe(1);\n}});\n");
    let prefixed = [("src/persist.ts", source), devtools, ("test/persistAsync.test.ts", &local)];
    reached("reach-prefixed-suite", "src/persist.ts", &prefixed, "`test/persistAsync.test.ts` uses `persist`")
}

const HOOK: &str =
    "export function useWidth(n: number) {\n  return n + 1;\n}\nexport const other = 1;\n";
const PROBE: &str = "function Probe() { const width = useWidth(1); return <p>{width}</p>; }";
const RENDERED: &str = "render(<Probe />)";

/// A test file that declares `declarations` and runs `body`.
#[rustfmt::skip] // one row per line
fn renders(imports: &str, declarations: &str, body: &str) -> String {
    format!("import {{ expect, it, vi }} from \"vitest\";\nimport {{ render }} from \"@testing-library/react\";\n{imports}\n{declarations}\nit(\"shows it\", () => {{\n  const view = {body};\n  expect(view.container.textContent).toBe(\"2\");\n}});\n")
}

#[test]
#[rustfmt::skip] // one row per line
fn a_component_of_the_test_file_leads_to_the_hook() -> Result<(), String> {
    let hook = "import { useWidth } from \"../src/hook\";";
    let nested = format!("{PROBE}\nconst App = () => <main><Probe /></main>;");
    let vue = "const Probe = defineComponent({\n  setup() {\n    const width = useWidth(1);\n    return () => width;\n  },\n});";
    for (label, declarations, body, says) in [
        ("probe-function", PROBE, RENDERED, "Probe"),
        ("probe-nested", nested.as_str(), "render(<App />)", "App"),
        ("probe-vue", vue, "mount(Probe)", "Probe"),
        ("probe-later", "const probe = { get: () => useWidth(1) };", "probe.get()", "probe.get"),
    ] {
        let files = [("src/hook.ts", HOOK), ("test/hook.test.tsx", &renders(hook, declarations, body))];
        let says = format!("`test/hook.test.tsx` uses `{says}`, whose code leads to it");
        reached(label, "src/hook.ts", &files, &says)?;
    }
    let mocked = format!("vi.mock(\"../src/hook\");\n{PROBE}");
    let own = "(() => { const Probe = () => <p>2</p>; return render(<Probe />); })()";
    let parameter = "function Probe({ useWidth }: any) { return <p>{useWidth(1)}</p>; }";
    let import = "import { other } from \"../src/hook\";";
    let other = "function Probe() { return <p>{other}</p>; }";
    for (label, imports, declarations, body) in [
        ("probe-unused", hook, PROBE, "render(<p>2</p>)"),
        ("probe-own", hook, PROBE, own),
        // What a call around the tests gives may say nothing about the change.
        ("probe-value", hook, "let probe = useWidth(1);", "probe"),
        ("probe-value-in", hook, "const probe = { a: { size: useWidth(1) } };", "probe.a.size"),
        ("probe-mocked", hook, mocked.as_str(), RENDERED),
        ("probe-parameter", hook, parameter, RENDERED),
        ("probe-other-export", import, other, RENDERED),
    ] {
        let files = [("src/hook.ts", HOOK), ("test/hook.test.tsx", &renders(imports, declarations, body))];
        assert_eq!(finding(label, "src/hook.ts", &files)?.class, GAP, "{label}");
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
        // `render` of a base that is no component's.
        (
            "class-render-value",
            class("Shell", "render() { return Leaf; }", "export default App;"),
        ),
        // Not React's `Component`.
        (
            "class-game-component",
            class(
                "GameComponent",
                "draw() { return <Leaf />; }",
                "export default App;",
            ),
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

fn sized<'a>(size: &'a str, caller: &'a str, test: &'a str) -> [(&'a str, &'a str); 3] {
    [
        ("src/size.ts", size),
        ("src/persist.ts", caller),
        ("test/persist.test.ts", test),
    ]
}

/// Cut down from ky, whose exported function calls `Ky.create(..)`, which
/// runs `new Ky(..)` (#21371).
#[test]
fn a_method_or_constructor_is_followed_where_its_class_is_named() -> Result<(), String> {
    let created = "export class Size {\n  n: number;\n  static create(n: number) {\n    return new Size(n).n;\n  }\n  static other() {\n    return 0;\n  }\n  constructor(n: number) {\n    this.n = n;\n  }\n}\n";
    let in_create = created.replace("return new Size(n).n;", "return n + 1;");
    let in_constructor = created.replace(
        "this.n = n;",
        "if (n < 0) {\n  return n + 1;\n    }\n    this.n = n;",
    );
    let caller = "import { Size } from \"./size\";\nconst sized = (n: number) => Size.create(n);\nexport const persist = [sized][0];\nexport const isSize = (value: unknown) => value instanceof Size;\nexport const zero = () => Size.other();\n";
    let persist = "`test/persist.test.ts` uses `persist`, whose code leads to it";
    for (label, size, owner) in [
        ("reach-static", &in_create, "`Size.create`"),
        ("reach-constructor", &in_constructor, "`new Size`"),
    ] {
        reached(
            label,
            "src/size.ts",
            &sized(size, caller, TEST_PERSIST),
            persist,
        )?;
        reached(
            label,
            "src/size.ts",
            &sized(size, caller, TEST_PERSIST),
            owner,
        )?;
        // Naming the class, or another member of it, leads to neither.
        for (tested, call, expected) in [("isSize", "isSize(1)", "false"), ("zero", "zero()", "0")]
        {
            let test = TEST_PERSIST
                .replace("persist(1)", call)
                .replace("{ persist }", &format!("{{ {tested} }}"))
                .replace("toBe(2)", &format!("toBe({expected})"));
            let other = finding(label, "src/size.ts", &sized(size, caller, &test))?;
            assert_eq!(other.class, ExposureClass::NoStaticPath, "{label} {tested}");
        }
    }
    Ok(())
}

/// Cut down from immer, whose suites call `enableMapSet()` once per file.
#[test]
fn a_test_file_that_calls_the_function_outside_any_test_is_named() -> Result<(), String> {
    let plugin = "const loaded: Array<(n: number) => number> = [];\nexport function enable() {\n  loaded.push((n: number) => {\n  return n + 1;\n  });\n}\nexport const persist = (n: number) => loaded[0](n);\n";
    let test = |setup: &str| {
        format!(
            "import {{ expect, it, vi }} from \"vitest\";\nimport {{ enable, persist }} from \"../src/plugin\";\n{setup}\nit(\"persists\", () => {{\n  expect(persist(1)).toBe(2);\n}});\n"
        )
    };
    let says = "`test/plugin.test.ts` calls `enable` outside any test.";
    reached(
        "reach-setup",
        "src/plugin.ts",
        &[
            ("src/plugin.ts", plugin),
            ("test/plugin.test.ts", &test("enable();")),
        ],
        says,
    )?;
    for (label, setup) in [
        ("unreached-no-setup", ""),
        ("unreached-other-setup", "persist(0);"),
        ("unreached-setup-value", "console.log(enable);"),
        (
            "unreached-setup-mock",
            "vi.mock(\"../src/plugin\", () => ({ enable: () => 0, persist: () => 2 }));\nenable();",
        ),
    ] {
        let finding = finding(
            label,
            "src/plugin.ts",
            &[
                ("src/plugin.ts", plugin),
                ("test/plugin.test.ts", &test(setup)),
            ],
        )?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

/// `beforeEach(() => { setLevel(12); })`: the tests read what it left (#21923).
#[test]
fn a_call_in_a_suite_or_a_hook_before_the_tests_is_named() -> Result<(), String> {
    let level = "let level = 0;\nexport function setLevel(n: number) {\n  level = n;\n  return n + 1;\n}\nexport const getLevel = () => level;\n";
    let around = |code: &str| {
        format!(
            "import {{ afterEach, beforeAll, beforeEach, describe, expect, it, vi }} from \"vitest\";\nimport {{ getLevel, setLevel }} from \"../src/level\";\n{code}\n"
        )
    };
    let reads = "it(\"reads\", () => {\n  expect(getLevel()).toBe(1);\n});";
    let run = |label: &str, code: &str| {
        finding(
            label,
            "src/level.ts",
            &[
                ("src/level.ts", level),
                ("test/level.test.ts", &around(code)),
            ],
        )
    };
    for (label, code) in [
        ("hook-block", "beforeEach(() => { setLevel(1); });\nREADS"),
        (
            "hook-value",
            "beforeEach(() => { const at = setLevel(1); });\nREADS",
        ),
        ("hook-expression", "beforeEach(() => setLevel(1));\nREADS"),
        (
            "hook-async",
            "beforeAll(async () => { await setLevel(1); });\nREADS",
        ),
        (
            "hook-branch",
            "beforeEach(() => { if (vi) { setLevel(1); } });\nREADS",
        ),
        ("hook-handed-over", "beforeEach(setLevel);\nREADS"),
        (
            "hook-in-suite",
            "describe(\"level\", () => {\n  beforeEach(() => { setLevel(1); });\n  READS\n});",
        ),
        (
            "suite",
            "describe(\"level\", () => {\n  setLevel(1);\n  READS\n});",
        ),
        (
            "suite-table",
            "describe.each([1])(\"level %i\", (n) => {\n  setLevel(n);\n  READS\n});",
        ),
        ("argument", "vi.stubGlobal(\"level\", setLevel(1));\nREADS"),
    ] {
        let finding = run(label, &code.replace("READS", reads))?;
        assert_eq!(finding.class, UNKNOWN, "{label}");
        assert!(
            finding.missing.iter().any(
                |line| line.contains("`test/level.test.ts` calls `setLevel` outside any test.")
            ),
            "{label}: {:?}",
            finding.missing
        );
    }
    for (label, code) in [
        // The related-test graph reads a value the code around the test keeps.
        (
            "suite-value",
            "describe(\"level\", () => {\n  const at = setLevel(1);\n  READS\n});",
        ),
        ("hook-after", "afterEach(() => { setLevel(1); });\nREADS"),
        (
            "hook-own-name",
            "beforeEach(() => { const setLevel = (n: number) => n; setLevel(1); });\nREADS",
        ),
        (
            "hook-own-name-around",
            "describe(\"level\", () => {\n  const setLevel = (n: number) => n;\n  beforeEach(() => { setLevel(1); });\n  READS\n});",
        ),
        (
            "hook-never-called",
            "beforeEach(() => { vi.fn(() => setLevel(1)); });\nREADS",
        ),
        (
            "hook-skipped-suite",
            "describe.skip(\"level\", () => {\n  beforeEach(() => { setLevel(1); });\n});\nREADS",
        ),
        (
            "hook-mock",
            "vi.mock(\"../src/level\", () => ({ setLevel: () => 0, getLevel: () => 1 }));\nbeforeEach(() => { setLevel(1); });\nREADS",
        ),
        (
            "hook-no-assertion",
            "beforeEach(() => { setLevel(1); });\nit(\"reads\", () => { getLevel(); });",
        ),
    ] {
        let finding = run(label, &code.replace("READS", reads))?;
        assert_eq!(finding.class, GAP, "{label}");
    }
    Ok(())
}

/// Cut down from `@floating-ui/vue`, whose tests all start at a `setup` that
/// the suite declares (#22909).
#[test]
fn a_function_that_a_suite_declares_leads_to_the_owner() -> Result<(), String> {
    let run = |label: &str, suite: &str| {
        let test = format!(
            "import {{ beforeEach, describe, expect, it }} from \"vitest\";\nimport {{ width }} from \"../src/width\";\n{suite}\n"
        );
        finding(
            label,
            "src/width.ts",
            &[("src/width.ts", CHANGED), ("test/width.test.ts", &test)],
        )
    };
    let reads = "it(\"reads\", () => { expect(setup(1).w).toBe(2); });";
    for (label, suite) in [
        (
            "suite-function",
            "describe(\"w\", () => {\n  function setup(n: number) {\n    const w = width(n);\n    return { w };\n  }\n  READS\n});",
        ),
        (
            "suite-arrow",
            "describe(\"w\", () => {\n  const setup = (n: number) => {\n    const w = width(n);\n    return { w };\n  };\n  READS\n});",
        ),
        (
            "suite-around",
            "describe(\"w\", () => {\n  function setup(n: number) {\n    const w = width(n);\n    return { w };\n  }\n  describe(\"inner\", () => {\n    READS\n  });\n});",
        ),
        (
            "suite-two-steps",
            "describe(\"w\", () => {\n  const make = (n: number) => {\n    const w = width(n);\n    return { w };\n  };\n  const setup = (n: number) => make(n);\n  READS\n});",
        ),
    ] {
        let finding = run(label, &suite.replace("READS", reads))?;
        assert_eq!(finding.class, UNKNOWN, "{label}: {:?}", finding.missing);
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("`test/width.test.ts`") && !line.contains('#')),
            "{label}: {:?}",
            finding.missing
        );
    }
    let in_hook = run(
        "suite-hook",
        "describe(\"w\", () => {\n  let at: { w: number };\n  const setup = (n: number) => {\n    const w = width(n);\n    return { w };\n  };\n  beforeEach(() => { at = setup(1); });\n  it(\"reads\", () => { expect(at.w).toBe(2); });\n});",
    )?;
    assert_eq!(in_hook.class, UNKNOWN, "{:?}", in_hook.missing);
    let setup = "function setup(n: number) {\n    const w = width(n);\n    return { w };\n  }";
    for (label, suite) in [
        (
            "suite-unused",
            format!(
                "describe(\"w\", () => {{\n  {setup}\n  it(\"reads\", () => {{ expect(1).toBe(1); }});\n}});"
            ),
        ),
        (
            "suite-other",
            format!(
                "describe(\"a\", () => {{\n  {setup}\n}});\ndescribe(\"b\", () => {{\n  const setup = (n: number) => ({{ w: 2 }});\n  {reads}\n}});"
            ),
        ),
        (
            "suite-own-name",
            format!(
                "describe(\"w\", () => {{\n  {setup}\n  it(\"reads\", () => {{ const setup = (n: number) => ({{ w: 2 }}); expect(setup(1).w).toBe(2); }});\n}});"
            ),
        ),
        (
            "suite-no-assertion",
            format!(
                "describe(\"w\", () => {{\n  {setup}\n  it(\"runs\", () => {{ setup(1); }});\n}});"
            ),
        ),
    ] {
        let finding = run(label, &suite)?;
        assert_eq!(finding.class, GAP, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

/// `applyTransform(rename, 3)` runs `rename.apply`; cut down from the transform
/// tests of `@xstate/codemod`.
#[test]
fn an_object_that_a_test_hands_to_a_helper_leads_to_the_owner() -> Result<(), String> {
    const SOURCE: &str = "function convert(n: number): number {\n  return n + 1;\n}\nexport const rename = {\n  name: \"rename\",\n  apply(n: number) {\n    return convert(n);\n  },\n};\nexport const other = { name: \"other\", apply: (n: number) => n };\n";
    const HELPERS: &str = "export function applyTransform(t: any, n: number) {\n  return t.apply(n);\n}\nexport const nameOf = (t: any) => t.name;\n";
    let run = |label: &str, test: &str| {
        let test = format!(
            "import {{ describe, expect, it }} from \"vitest\";\nimport {{ other, rename }} from \"../src/transform\";\n{test}\n"
        );
        let files = [
            ("src/transform.ts", SOURCE),
            ("test/helpers.ts", HELPERS),
            ("test/transform.test.ts", &test),
        ];
        finding(label, "src/transform.ts", &files)
    };
    let imported = "import { applyTransform, nameOf } from \"./helpers\";";
    let own = "const applyTransform = (t: any, n: number) => t.apply(n);";
    let test = "it(\"adds\", () => { expect(applyTransform(rename, 1)).toBe(2); });";
    for (label, code) in [
        ("handed-imported", format!("{imported}\n{test}")),
        ("handed-own", format!("{own}\n{test}")),
        (
            "handed-suite",
            format!("describe(\"t\", () => {{\n  {own}\n  {test}\n}});"),
        ),
        (
            "handed-wrapped",
            format!(
                "{imported}\nconst applyTransforms = (n: number) => applyTransform(rename, n);\nit(\"adds\", () => {{ expect(applyTransforms(1)).toBe(2); }});"
            ),
        ),
    ] {
        let finding = run(label, &code)?;
        assert_eq!(finding.class, UNKNOWN, "{label}: {:?}", finding.missing);
        assert!(
            finding
                .missing
                .iter()
                .any(|line| { line.contains("`test/transform.test.ts` uses `applyTransform") }),
            "{label}: {:?}",
            finding.missing
        );
    }
    for (label, test) in [
        (
            "handed-name-only",
            "it(\"names\", () => { expect(nameOf(rename)).toBe(\"rename\"); });",
        ),
        (
            "handed-other",
            "it(\"same\", () => { expect(applyTransform(other, 1)).toBe(1); expect(rename.name).toBe(\"rename\"); });",
        ),
        (
            "handed-unused",
            "const run = (n: number) => applyTransform(rename, n);\nit(\"one\", () => { expect(1).toBe(1); });",
        ),
        (
            "handed-inside",
            "it(\"own\", () => { expect(applyTransform({ apply: () => 1, uses: [rename] }, 1)).toBe(1); });",
        ),
    ] {
        let finding = run(label, &format!("{imported}\n{test}"))?;
        assert_eq!(finding.class, GAP, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

/// The first two layouts are cut down from h3 and from valibot's codemod.
#[test]
fn tests_that_a_helper_of_the_project_declares_are_named() -> Result<(), String> {
    const MATRIX: &str = "import { describe, expect, it } from \"vitest\";\nexport function matrix(title: string, run: (tools: any) => void) {\n  describe(title, () => run({ it, expect }));\n}\nexport function defineTests(owner: any, inputs: number[]) {\n  for (const input of inputs) {\n    it(`adds ${input}`, () => { expect(owner(input)).toBe(input + 1); });\n  }\n}\nexport function each(owner: any, inputs: number[]) {\n  inputs.forEach((input) => owner(input));\n}\n";
    const PERSIST: &str =
        "import { width } from \"./width\";\nexport const persist = (n: number) => width(n);\n";
    let run = |label: &str, test: &str| {
        let files = [
            ("src/width.ts", CHANGED),
            ("src/persist.ts", PERSIST),
            ("test/helpers.ts", MATRIX),
            ("test/width.test.ts", test),
        ];
        finding(label, "src/width.ts", &files)
    };
    let owner = "import { width } from \"../src/width\";\n";
    let declares =
        "`test/width.test.ts` uses `width`, but a helper of the project declares its tests";
    for (label, test, says) in [
        (
            "helper-hands-it",
            format!(
                "import {{ matrix }} from \"./helpers\";\n{owner}matrix(\"w\", ({{ it, expect }}) => {{\n  it(\"adds\", () => {{ expect(width(1)).toBe(2); }});\n}});\n"
            ),
            declares,
        ),
        (
            "helper-declares",
            format!("import {{ defineTests }} from \"./helpers\";\n{owner}defineTests(width, [1, 2]);\n"),
            declares,
        ),
        (
            "helper-through-caller",
            "import { defineTests } from \"./helpers\";\nimport { persist } from \"../src/persist\";\ndefineTests(persist, [1, 2]);\n".to_string(),
            "`test/width.test.ts` uses `persist`, whose code leads to it",
        ),
    ] {
        reached_in_helper_tests(&run(label, &test)?, label, says);
    }
    for (label, test) in [
        (
            "helper-no-tests",
            format!("import {{ each }} from \"./helpers\";\n{owner}each(width, [1, 2]);\n"),
        ),
        (
            "helper-import-only",
            format!(
                "import {{ defineTests }} from \"./helpers\";\n{owner}defineTests((n: number) => n + 1, [1]);\n"
            ),
        ),
        (
            "helper-mocked",
            format!(
                "import {{ vi }} from \"vitest\";\nimport {{ defineTests }} from \"./helpers\";\n{owner}vi.mock(\"../src/width\");\ndefineTests(width, [1, 2]);\n"
            ),
        ),
        (
            "helper-own-stub",
            format!(
                "import {{ describe, expect }} from \"vitest\";\n{owner}describe(\"w\", () => {{\n  const it = (_name: string, _run: () => void) => {{}};\n  it(\"adds\", () => {{ expect(width(1)).toBe(2); }});\n}});\n"
            ),
        ),
        (
            "helper-own-describe",
            format!(
                "import {{ test, expect }} from \"vitest\";\n{owner}const describe = (_name: string, _run: () => void) => {{}};\nfunction register() {{\n  describe(\"w\", () => {{ test(\"adds\", () => {{ expect(width(1)).toBe(2); }}); }});\n}}\nregister();\n"
            ),
        ),
        (
            "helper-suite-parameter",
            format!(
                "import {{ describe, expect }} from \"vitest\";\n{owner}describe(\"w\", (it: any) => {{\n  it(\"adds\", () => {{ expect(width(1)).toBe(2); }});\n}});\n"
            ),
        ),
        (
            "helper-unknown-runner",
            format!(
                "import {{ it }} from \"some-runner\";\nimport {{ expect }} from \"some-assert\";\n{owner}it(\"adds\", () => {{ expect(width(1)).toBe(2); }});\n"
            ),
        ),
    ] {
        let finding = run(label, &test)?;
        let named = finding
            .missing
            .iter()
            .any(|line| line.contains("helper of the project"));
        assert!(!named, "{label}: {:?}", finding.missing);
        if label != "helper-unknown-runner" {
            assert_eq!(finding.class, GAP, "{label}: {:?}", finding.missing);
        }
    }
    Ok(())
}

fn reached_in_helper_tests(finding: &Finding, label: &str, says: &str) {
    assert_eq!(finding.class, UNKNOWN, "{label}: {:?}", finding.missing);
    let named = finding.missing.iter().any(|line| line.contains(says));
    assert!(named, "{label}: {:?}", finding.missing);
    assert!(finding.related_tests.is_empty(), "{label}");
}

/// A use of the class that renders nothing says nothing about its methods.
#[test]
#[rustfmt::skip] // one row per line
fn a_class_component_counts_where_a_test_renders_it() -> Result<(), String> {
    let source = "import React, { Component, memo } from \"react\";\nimport { width } from \"./width\";\nexport class App extends Component {\n  static label(n) { return n; }\n  other(n) { return n; }\n  componentDidMount() { this.load(); }\n  load() { return [1].map(width)[0]; }\n  render() { return <p>2</p>; }\n}\nexport const Memo = memo(App);\nexport const kinds = { App, Item: App };\nexport const Item = () => <p>2</p>;\nexport class Sub extends App { load() { return 1; } }\n";
    let common = "const { width } = require(\"./width\");\nclass App extends Component { static label(n) { return n; } render() { return [1].map(width)[0]; } }\n";
    let exported = format!("{common}exports.App = App;\n");
    let object = format!("{common}module.exports = {{ App }};\n");
    let import = "import { App, Memo, Sub, kinds } from \"../src/App\";\nimport * as m from \"../src/App\";\n";
    let require = "const { App } = require(\"../src/App\");\nconst m = require(\"../src/App\");\n";
    let part = format!("{import}const {{ Item }} = App;\n");
    let whole = format!("{import}const Own = memo(App);\n");
    for (source, import, expected, body) in [
        (source, &*part, &GAP, "render(<Item />); expect(page()).toBe(2);"),
        (source, &*whole, &UNKNOWN, "render(<Own />); expect(page()).toBe(2);"),
        (source, import, &UNKNOWN, "render(<App />); expect(page()).toBe(2);"),
        (source, import, &UNKNOWN, "render(React.createElement(App)); expect(page()).toBe(2);"),
        (source, import, &UNKNOWN, "render(<m.App />); expect(page()).toBe(2);"),
        (source, import, &UNKNOWN, "render(<Memo />); expect(page()).toBe(2);"),
        (source, import, &UNKNOWN, "render(<kinds.App />); expect(page()).toBe(2);"),
        (source, import, &GAP, "expect(App).toBeDefined();"),
        (source, import, &GAP, "expect(new App({}).other(1)).toBe(1);"),
        (source, import, &GAP, "expect({} instanceof App).toBe(false);"),
        (source, import, &GAP, "const l = App.label(1); assert.equal(l, 1);"),
        (source, import, &GAP, "const { Item } = App; render(<Item />); expect(page()).toBe(2);"),
        (source, import, &GAP, "const Item = App.Item; render(<Item />); expect(page()).toBe(2);"),
        (source, import, &GAP, "const Probe = () => <p>{App.label(1)}</p>; render(<Probe />); expect(page()).toBe(2);"),
        (source, import, &GAP, "const Host = () => <ul><App.Item /></ul>; render(<Host />); expect(page()).toBe(2);"),
        (source, import, &UNKNOWN, "const Host = () => <ul><App /></ul>; render(<Host />); expect(page()).toBe(2);"),
        (source, import, &UNKNOWN, "render(<m.kinds.App />); expect(page()).toBe(2);"),
        (source, import, &GAP, "render(<m.Item />); expect(page()).toBe(2);"),
        (source, import, &GAP, "expect(m.App.label(1)).toBe(1);"),
        (source, import, &GAP, "expect(kinds.App.label(1)).toBe(1);"),
        (source, import, &GAP, "render(<Sub />); expect(page()).toBe(2);"),
        (source, import, &GAP, "vi.spyOn(App.prototype, \"load\").mockReturnValue(3); render(<App />); expect(page()).toBe(2);"),
        (source, import, &GAP, "App.prototype.load = vi.fn(); render(<App />); expect(page()).toBe(2);"),
        (&exported, require, &UNKNOWN, "render(<App />); expect(page()).toBe(2);"),
        (&exported, require, &GAP, "expect(App.label(1)).toBe(1);"),
        (&object, require, &UNKNOWN, "render(<App />); expect(page()).toBe(2);"),
        (&object, require, &UNKNOWN, "render(<m.App />); expect(page()).toBe(2);"),
        (&object, require, &GAP, "expect(App.label(1)).toBe(1);"),
        (&object, require, &GAP, "expect(m.App.label(1)).toBe(1);"),
    ] {
        let test = format!("{import}it(\"a\", () => {{ {body} }});\n");
        let files = [("src/width.ts", CHANGED), ("src/App.jsx", source), ("test/App.test.jsx", &test)];
        let finding = finding("class-rendered", "src/width.ts", &files)?;
        assert_eq!(&finding.class, expected, "{body}\n{source}");
        assert!(!finding.missing.iter().any(|line| line.contains("</>")), "{:?}", finding.missing);
    }
    Ok(())
}
