//! RIPR-SPEC-0243: a mocked method receives a text only the changed line
//! holds (#21212). Every refused case was run with real Vitest: the test
//! passes on both versions, or the reader cannot rule that out.

use super::*;

const KIT: &str = "export class Tools {\n  spot = \"\";\n  setSpot(spot: string) {\n    this.spot = spot;\n  }\n}\n";
const HEAD: &str = "import { Tools } from \"./kit\";\n";
const TEST: &str = "import { beforeEach, expect, it, vi } from \"vitest\";\nimport { view } from \"../src/view\";\nconst setSpotMock = vi.fn();\nvi.mock(\"../src/kit\", () => ({\n  Tools: class {\n    setSpot = setSpotMock;\n  },\n}));\nbeforeEach(() => {\n  setSpotMock.mockClear();\n});\nit(\"falls back\", () => {\n  view({});\n  expect(setSpotMock).toHaveBeenCalledTimes(1);\n  expect(setSpotMock).toHaveBeenCalledWith(\"left\");\n});\n";

/// `view` with its body, and the changed row in it.
struct Edit<'a> {
    module: &'a str,
    old: &'a str,
    new: &'a str,
}

const EDIT: Edit<'static> = Edit {
    module: "export function view(props: { spot?: string }): void {\nROW\n}\n",
    old: "  tools.setSpot(props.spot as string);",
    new: "  tools.setSpot(props.spot || \"left\");",
};

fn classes(
    label: &str,
    edit: &Edit<'_>,
    test: &str,
    files: &[(&str, &str)],
) -> Result<Vec<ExposureClass>, String> {
    let root = ts_unique_tempdir(label)?;
    let made = "void {\n  const tools = new Tools();\n";
    let module = edit.module.replace("void {\n", made);
    let source = format!("{HEAD}{}", module.replace("ROW", edit.new));
    ts_write_file(&root.join("src/kit.ts"), KIT)?;
    ts_write_file(&root.join("src/view.ts"), &source)?;
    ts_write_file(&root.join("test/view.test.ts"), test)?;
    for (path, text) in files {
        ts_write_file(&root.join(path), text)?;
    }
    let row = source
        .lines()
        .position(|line| line == edit.new.lines().next().unwrap_or_default())
        .ok_or_else(|| format!("{label}: no changed row"))?
        + 1;
    let rows = |text: &str| {
        text.lines()
            .enumerate()
            .map(|(index, text)| crate::analysis::diff::ChangedLine {
                line: row + index,
                text: text.to_string(),
                new_side_line: row,
            })
            .collect::<Vec<_>>()
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/view.ts"),
            added_lines: rows(edit.new),
            removed_lines: rows(edit.old),
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    let classes: Vec<ExposureClass> = result?
        .findings
        .into_iter()
        .map(|finding| finding.class)
        .collect();
    if classes.is_empty() {
        return Err(format!("{label}: expected a finding"));
    }
    Ok(classes)
}

fn credited(label: &str, edit: &Edit<'_>, test: &str) -> Result<(), String> {
    let classes = classes(label, edit, test, &[])?;
    assert!(
        classes.contains(&ExposureClass::Exposed),
        "{label}: {classes:?}"
    );
    Ok(())
}

fn refused(label: &str, edit: &Edit<'_>, test: &str, files: &[(&str, &str)]) -> Result<(), String> {
    let classes = classes(label, edit, test, files)?;
    assert!(
        !classes.contains(&ExposureClass::Exposed),
        "{label}: {classes:?}"
    );
    Ok(())
}

#[test]
fn a_mock_that_gets_a_text_only_the_changed_line_holds_is_credited() -> Result<(), String> {
    credited("received-fallback", &EDIT, TEST)?;
    credited(
        "received-guard-replaced",
        &Edit {
            old: "  if (props.spot) {\n    tools.setSpot(props.spot);\n  }",
            ..EDIT
        },
        TEST,
    )?;
    credited(
        "received-destructured",
        &Edit {
            module: "export function view(props: { spot?: string }): void {\n  const { spot: at } = props;\nROW\n}\n",
            old: "  tools.setSpot(at as string);",
            new: "  tools.setSpot(at ?? \"left\");",
        },
        TEST,
    )?;
    credited(
        "received-plain-text",
        &Edit {
            old: "  tools.setSpot(\"right\");",
            new: "  tools.setSpot(\"left\");",
            ..EDIT
        },
        TEST,
    )?;
    let hook = TEST
        .replace(
            "import { view } from \"../src/view\";\n",
            "let view: any;\n",
        )
        .replace(
            "beforeEach(() => {\n",
            "beforeEach(async () => {\n  ({ view } = await import(\"../src/view\"));\n",
        );
    credited("received-hook-import", &EDIT, &hook)?;
    credited(
        "received-assigned-in-constructor",
        &EDIT,
        &TEST.replace(
            "class {\n    setSpot = setSpotMock;\n  }",
            "vi.fn(function (this: any) {\n    this.setSpot = setSpotMock;\n  })",
        ),
    )
}

/// `TEST` after a test that gives the owner the text.
fn beside_a_giving_test(test: &str) -> String {
    test.replace(
        "it(\"falls back\"",
        "it(\"hands left over\", () => {\n  view({ spot: \"left\" });\n  expect(setSpotMock).toHaveBeenCalledTimes(1);\n});\nit(\"falls back\"",
    )
}

/// As in the TanStack devtools: the call stands in a callback, and another
/// test of the file gives the owner the text.
#[test]
fn a_call_in_a_callback_and_a_cleared_mock_keep_the_credit() -> Result<(), String> {
    let effect = Edit {
        module: "export function view(props: { spot?: string }): void {\n  effect(() => {\nROW\n  });\n}\nfunction effect(run: () => void): void {\n  run();\n}\n",
        ..EDIT
    };
    credited("received-in-callback", &effect, TEST)?;
    let beside = beside_a_giving_test(TEST);
    credited("received-cleared", &EDIT, &beside)?;
    let all = beside.replace("setSpotMock.mockClear();", "vi.clearAllMocks();");
    credited("received-all-cleared", &EDIT, &all)?;
    credited(
        "received-title",
        &EDIT,
        &TEST.replace("falls back", "falls back to left"),
    )?;
    let hook = "beforeEach(() => {\n  setSpotMock.mockClear();\n});\n";
    let count = "  expect(setSpotMock).toHaveBeenCalledTimes(1);\n";
    for (label, test) in [
        (
            "received-not-cleared",
            beside.replace(hook, "").replace(count, ""),
        ),
        (
            "received-other-cleared",
            beside
                .replace("setSpotMock.mockClear", "otherMock.mockClear")
                .replace("const setSpot", "const otherMock = vi.fn();\nconst setSpot")
                .replace(count, ""),
        ),
        (
            "received-cleared-elsewhere",
            beside
                .replace(hook, &format!("describe(\"other\", () => {{\n{hook}}});\n"))
                .replace(count, ""),
        ),
        (
            "received-cleared-in-branch",
            beside
                .replace(
                    "  setSpotMock.mockClear();",
                    "  if (process.env.CLEAR) setSpotMock.mockClear();",
                )
                .replace(count, ""),
        ),
        (
            "received-given-in-hook",
            TEST.replace(
                "mockClear();\n",
                "mockClear();\n  view({ spot: \"left\" });\n",
            )
            .replace(count, ""),
        ),
    ] {
        refused(label, &EDIT, &test, &[])?;
    }
    Ok(())
}

#[test]
fn a_text_the_mock_can_get_elsewhere_is_not_credited() -> Result<(), String> {
    let call = |with: &str| TEST.replace("view({});", with);
    for (label, test) in [
        ("received-given", call("view({ spot: \"left\" });")),
        ("received-given-in-parts", call("view({ spot: \"le\" + \"ft\" });")),
        (
            "received-given-recased",
            call("view({ spot: \"LEFT\".toLowerCase() });"),
        ),
        (
            "received-given-by-code",
            call("view({ spot: String.fromCharCode(108, 101, 102, 116) });"),
        ),
        (
            "received-given-by-name",
            call("const given: any = JSON.parse(process.env.GIVEN ?? \"{}\");\n  view(given);"),
        ),
        ("received-called-by-test", call("setSpotMock([\"l\", \"eft\"].join(\"\"));")),
        (
            "received-handed-on",
            call("const run: any = view;\n  run({ spot: undefined });"),
        ),
        // The assertion does not run, or passes when the call is missing.
        (
            "received-branch",
            TEST.replace(
                "  expect(setSpotMock).toHaveBeenCalledWith(\"left\");",
                "  if (setSpotMock.mock.calls.length > 5) {\n    expect(setSpotMock).toHaveBeenCalledWith(\"left\");\n  }",
            ),
        ),
        (
            "received-negated",
            TEST.replace("expect(setSpotMock).toHaveBeenCalledWith", "expect(setSpotMock).not.toHaveBeenCalledWith"),
        ),
        ("received-expected-to-fail", TEST.replace("it(\"falls", "it.fails(\"falls")),
        // The mock stands for another method, or for two.
        (
            "received-other-method",
            TEST.replace("setSpot = setSpotMock;", "setPlace = setSpotMock;\n    setSpot = () => {};"),
        ),
        (
            "received-two-methods",
            TEST.replace("setSpot = setSpotMock;", "setSpot = setSpotMock;\n    setPlace = setSpotMock;"),
        ),
    ] {
        assert_ne!(test, TEST, "{label}");
        refused(label, &EDIT, &test, &[])?;
    }
    let imported = TEST.replace("view({});", "view({ spot });").replace(
        "import { view }",
        "import { spot } from \"./spot\";\nimport { view }",
    );
    refused(
        "received-imported",
        &EDIT,
        &imported,
        &[("test/spot.ts", "export const spot = \"left\";\n")],
    )?;
    let wrapped = TEST.replace("view({});", "wrapped();").replace(
        "import { view }",
        "import { wrapped } from \"./wrapped\";\nimport { view }",
    );
    refused(
        "received-wrapped",
        &EDIT,
        &wrapped,
        &[(
            "test/wrapped.ts",
            "import { view } from \"../src/view\";\nexport const wrapped = () => view({ spot: [\"le\", \"ft\"].join(\"\") });\n",
        )],
    )
}

#[test]
fn a_text_the_old_version_can_hand_over_is_not_credited() -> Result<(), String> {
    const VIEW: &str = "export function view(props: { spot?: string }): void {\nROW\n}\n";
    for (label, edit) in [
        (
            "received-old-constant",
            Edit {
                module: "const DEFAULT = \"left\";\nexport function view(props: { spot?: string }): void {\nROW\n}\nexport const name = DEFAULT;\n",
                old: "  tools.setSpot(props.spot || DEFAULT);",
                new: EDIT.new,
            },
        ),
        (
            "received-old-computed",
            Edit {
                old: "  tools.setSpot(props.spot || [\"le\", \"ft\"].join(\"\"));",
                ..EDIT
            },
        ),
        (
            "received-second-call",
            Edit {
                module: "const parts = [\"le\", \"ft\"];\nexport function view(props: { spot?: string }): void {\n  tools.setSpot(parts.join(\"\"));\nROW\n}\n",
                ..EDIT
            },
        ),
        (
            "received-parameter-default",
            Edit {
                module: "export function view({ spot = [\"le\", \"ft\"].join(\"\") }: any): void {\nROW\n}\n",
                old: "  tools.setSpot(spot);",
                new: "  tools.setSpot(spot || \"left\");",
            },
        ),
        (
            "received-property-written",
            Edit {
                module: "export function view(props: { spot?: string }): void {\n  props.spot = [\"le\", \"ft\"].join(\"\");\nROW\n}\n",
                ..EDIT
            },
        ),
        (
            "received-local",
            Edit {
                module: "export function view(props: { spot?: string }): void {\n  const spot = props.spot ?? [\"le\", \"ft\"].join(\"\");\nROW\n}\n",
                old: "  tools.setSpot(spot);",
                new: "  tools.setSpot(spot || \"left\");",
            },
        ),
        // The condition is part of the row and is not shown to matter.
        (
            "received-condition",
            Edit {
                module: VIEW,
                old: "  if (props) tools.setSpot(\"right\");",
                new: "  if (!props.spot) tools.setSpot(\"left\");",
            },
        ),
    ] {
        refused(label, &edit, TEST, &[])?;
    }
    // Another module calls the method.
    refused(
        "received-other-module",
        &Edit {
            module: "import { place } from \"./place\";\nexport function view(props: { spot?: string }): void {\n  place(tools);\nROW\n}\n",
            ..EDIT
        },
        TEST,
        &[(
            "src/place.ts",
            "export const place = (tools: any) => tools.setSpot([\"le\", \"ft\"].join(\"\"));\n",
        )],
    )
}
