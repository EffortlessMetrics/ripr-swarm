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
