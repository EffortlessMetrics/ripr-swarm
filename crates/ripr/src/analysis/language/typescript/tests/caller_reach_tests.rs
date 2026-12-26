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
