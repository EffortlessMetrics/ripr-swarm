//! #15393: a changed default parameter value no related call lets apply.

use super::super::unused_default_guard::{
    DefaultEdit, argument_is_definitely_defined, changed_default_parameter,
};
use super::*;

const PICK: &str = "export function pick(\n  name: string,\n  opts: { level: string } = { level: 'AA' },\n): string {\n  return name + opts.level;\n}\n";
const SCALE: &str =
    "export function scale(a: number, b: number = 2): number {\n  return a * b;\n}\n";

fn finding_at(
    label: &str,
    source: &str,
    line: usize,
    removed: &str,
    added: &str,
    files: &[(&str, &str)],
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("src/def.ts"),
        &source.replacen(removed, added, 1),
    )?;
    for (path, text) in files {
        ts_write_file(&root.join(path), text)?;
    }
    let changed = ChangedFile {
        path: PathBuf::from("src/def.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: added.to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: removed.to_string(),
            new_side_line: line,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

const PICK_OLD: &str = "  opts: { level: string } = { level: 'AA' },";
const PICK_NEW: &str = "  opts: { level: string } = { level: 'AAA' },";

fn pick_test(call: &str, expected: &str) -> String {
    format!(
        "import {{ it, expect }} from 'vitest';\nimport {{ pick }} from '../src/def';\n\nit('picks', () => {{\n  expect({call}).toBe({expected});\n}});\n"
    )
}

/// tinycolor `isReadable`: every call passes the defaulted argument, so the
/// changed default on its own signature line never applies.
#[test]
fn a_default_every_call_fills_is_not_exposed() -> Result<(), String> {
    let finding = finding_at(
        "default-filled",
        PICK,
        3,
        PICK_OLD,
        PICK_NEW,
        &[(
            "tests/def.test.ts",
            &pick_test("pick('x', { level: 'B' })", "'xB'"),
        )],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    assert!(
        finding.missing.iter().any(
            |line| line.contains("only moves the default value of `opts`")
                && line.contains("`(\'x\', { level: \'B\' })`")
        ),
        "{:?}",
        finding.missing
    );
    // Non-ASCII text in a comment or string keeps the reader aligned.
    let unicode_test = "import { it, expect } from 'vitest';\nimport { pick } from '../src/def';\n\n// café — contraste\nit('picks →', () => {\n  expect(pick('é', { level: 'É' })).toBe('éÉ');\n});\n";
    let unicode = finding_at(
        "default-filled-unicode",
        PICK,
        3,
        PICK_OLD,
        PICK_NEW,
        &[("tests/def.test.ts", unicode_test)],
    )?;
    assert_eq!(
        unicode.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        unicode.missing
    );
    // The advice names the omitted argument, not an untaken branch.
    let next_step = finding.recommended_next_step.as_deref().unwrap_or_default();
    assert!(
        next_step.contains("omits it") && !next_step.contains("changed branch"),
        "{next_step}"
    );
    // The one-line signature form reads the same way.
    let scale_test = "import { it, expect } from 'vitest';\nimport { scale } from '../src/def';\n\nit('scales', () => {\n  expect(scale(3, 4)).toBe(12);\n});\n";
    let finding = finding_at(
        "default-filled-one-line",
        SCALE,
        1,
        "export function scale(a: number, b: number = 2): number {",
        "export function scale(a: number, b: number = 3): number {",
        &[("tests/def.test.ts", scale_test)],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// The discriminating negatives: a call that omits the argument, passes
/// `undefined` or an identifier, or another module calling the owner, can
/// let the default apply, so the verdict stands.
#[test]
fn a_call_that_may_use_the_default_keeps_the_verdict() -> Result<(), String> {
    for (label, call) in [
        ("default-omitted", "pick('x')"),
        ("default-undefined", "pick('x', undefined)"),
    ] {
        let finding = finding_at(
            label,
            PICK,
            3,
            PICK_OLD,
            PICK_NEW,
            &[("tests/def.test.ts", &pick_test(call, "'xAA'"))],
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    let finding = finding_at(
        "default-other-caller",
        PICK,
        3,
        PICK_OLD,
        PICK_NEW,
        &[
            (
                "tests/def.test.ts",
                &pick_test("pick('x', { level: 'B' })", "'xB'"),
            ),
            (
                "src/other.ts",
                "import { pick } from './def';\nexport const usePick = () => pick('y');\n",
            ),
        ],
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "another caller may omit the argument: {:?}",
        finding.missing
    );
    Ok(())
}

/// A call the argument reader cannot parse is still a call that may omit the
/// argument: a comment before its parenthesis, or an argument holding a
/// regex literal with a quote, keeps the verdict instead of leaving only the
/// parsed filled call as the witness (#15393 review). So do an identifier
/// argument and a spread that may supply `undefined`.
#[test]
fn a_call_the_argument_reader_drops_keeps_the_verdict() -> Result<(), String> {
    let filled = "expect(pick('x', { level: 'B' })).toBe('xB');";
    for (label, extra) in [
        ("default-comment-call", "pick /* c */ ('x');"),
        ("default-regex-call", "pick(/'/.test('x') ? 'a' : 'b');"),
        (
            "default-identifier-arg",
            "const o = undefined;\n  pick('x', o);",
        ),
        (
            "default-spread-arg",
            "const xs: [string] = ['x'];\n  pick(...xs);",
        ),
    ] {
        let test = format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ pick }} from '../src/def';\n\nit('picks', () => {{\n  {filled}\n  {extra}\n}});\n"
        );
        let finding = finding_at(
            label,
            PICK,
            3,
            PICK_OLD,
            PICK_NEW,
            &[("tests/def.test.ts", &test)],
        )?;
        assert_ne!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: an unread call may omit the argument: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// One scan case: its label, the owner source, and the extra files.
type Case<'a> = (&'a str, &'a str, Vec<(&'a str, &'a str)>);

/// Callers the scan cannot name or skip: a recursive call in the owner's
/// own body, a sibling test without an assertion, an aliased re-export, a
/// default export, a computed-key reference, a CommonJS `require` of the
/// owner's module or of a barrel over it in another file, and an import or
/// re-export line with a call after it each keep the verdict.
#[test]
fn a_caller_the_scan_cannot_resolve_keeps_the_verdict() -> Result<(), String> {
    let filled = pick_test("pick('x', { level: 'B' })", "'xB'");
    let recursive = PICK.replacen(
        "  return name + opts.level;",
        "  return name ? pick('') + opts.level : opts.level;",
        1,
    );
    let sibling = format!("{filled}\nit('smoke', () => {{\n  pick('y');\n}});\n");
    let default_export = format!("{PICK}export default pick;\n");
    let computed = "import { it, expect } from 'vitest';\nimport * as m from '../src/def';\n\nit('picks', () => {\n  expect(m.pick('x', { level: 'B' })).toBe('xB');\n  m['pick']('y');\n});\n";
    let import_tail = "import { it, expect } from 'vitest';\nimport { pick } from '../src/def'; const initial = pick('y'); const label = 'ready';\n\nit('picks', () => {\n  expect(pick('x', { level: 'B' })).toBe('xB');\n  expect(initial + label).toBe('yAAready');\n});\n";
    let reexport_tail_owner =
        format!("{PICK}export {{ x }} from './other'; export const initial = pick('y');\n");
    let reexport_tail_other = "export { x } from './other'; export const initial = pick('y');\n";
    let barrel_loader = "const m = require('./index');\nexport const runAll = () => Object.values(m).map((f: any) => f('y'));\n";
    let split_require = "const m = require(\n  './def',\n);\nexport const runAll = () => Object.values(m).forEach((f) => f('y'));\n";
    let commonjs = "const m = require('./def');\nexport const runAll = () => Object.values(m).forEach((f) => f('y'));\n";
    // #17019: a key held in a variable reaches the owner unseen.
    let variable_key =
        computed.replacen("  m['pick']('y');", "  const k = 'pick';\n  m[k]('y');", 1);
    let cases: [Case<'_>; 12] = [
        (
            "default-variable-key",
            PICK,
            vec![("tests/def.test.ts", &variable_key)],
        ),
        (
            "default-recursive",
            &recursive,
            vec![("tests/def.test.ts", &filled)],
        ),
        (
            "default-sibling-test",
            PICK,
            vec![("tests/def.test.ts", &sibling)],
        ),
        (
            "default-aliased-reexport",
            PICK,
            vec![
                ("tests/def.test.ts", &filled),
                ("src/index.ts", "export { pick as choose } from './def';\n"),
                (
                    "src/use.ts",
                    "import { choose } from './index';\nexport const run = () => choose('y');\n",
                ),
            ],
        ),
        (
            "default-default-export",
            &default_export,
            vec![("tests/def.test.ts", &filled)],
        ),
        (
            "default-computed-key",
            PICK,
            vec![("tests/def.test.ts", computed)],
        ),
        (
            "default-commonjs-namespace",
            PICK,
            vec![("tests/def.test.ts", &filled), ("src/all.ts", commonjs)],
        ),
        (
            "default-import-tail",
            PICK,
            vec![("tests/def.test.ts", import_tail)],
        ),
        (
            "default-reexport-tail-owner",
            &reexport_tail_owner,
            vec![
                ("tests/def.test.ts", &filled),
                ("src/other.ts", "export const x = 1;\n"),
            ],
        ),
        (
            "default-reexport-tail-other",
            PICK,
            vec![
                ("tests/def.test.ts", &filled),
                ("src/other.ts", "export const x = 1;\n"),
                ("src/tail.ts", reexport_tail_other),
            ],
        ),
        (
            "default-barrel-loader",
            PICK,
            vec![
                ("tests/def.test.ts", &filled),
                ("src/index.ts", "export * from './def';\n"),
                ("src/all.ts", barrel_loader),
            ],
        ),
        (
            "default-split-require",
            PICK,
            vec![
                ("tests/def.test.ts", &filled),
                ("src/all.ts", split_require),
            ],
        ),
    ];
    for (label, source, files) in cases {
        let finding = finding_at(label, source, 3, PICK_OLD, PICK_NEW, &files)?;
        assert_ne!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            !finding
                .missing
                .iter()
                .any(|line| line.contains("only moves the default value")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn only_a_lone_default_value_edit_is_located() {
    let file = Path::new("src/def.ts");
    let source = PICK.replacen(PICK_OLD, PICK_NEW, 1);
    assert_eq!(
        changed_default_parameter(file, &source, 2, PICK_NEW, PICK_OLD).map(|change| change.index),
        Some(1)
    );
    // A renamed parameter or a body line is not one.
    assert_eq!(
        changed_default_parameter(
            file,
            &source,
            2,
            PICK_NEW,
            "  options: { level: string } = { level: 'AA' },"
        ),
        None
    );
    assert_eq!(
        changed_default_parameter(
            file,
            &source,
            4,
            "  return name + opts.level;",
            "  return opts.level;"
        ),
        None
    );
    // A default on one side only is one, with or without a type (#21843).
    let bare = "  opts: { level: string },";
    let edit_of = |new: &str, old: &str| {
        let source = PICK.replacen(PICK_OLD, new, 1);
        changed_default_parameter(file, &source, 2, new, old).map(|change| change.edit)
    };
    assert_eq!(edit_of(PICK_NEW, PICK_OLD), Some(DefaultEdit::Moved));
    for with_default in [PICK_NEW, "  opts = { level: 'AAA' },"] {
        for without in [bare, "  opts?: { level: string },", "  opts,"] {
            assert_eq!(edit_of(with_default, without), Some(DefaultEdit::Added));
            assert_eq!(edit_of(without, with_default), Some(DefaultEdit::Removed));
        }
    }
    // Nothing else may differ: another parameter, or the binding itself.
    for old in ["  opts, more,", "  { level },", "  options,"] {
        assert_eq!(edit_of(PICK_NEW, old), None, "{old}");
    }
    assert_eq!(edit_of(bare, "  opts?: { level: string },"), None);
    // On a shared line, code before or after the parameter must match too.
    let one_line = |new: &str, old: &str| {
        changed_default_parameter(file, new, 0, new, old).map(|change| change.edit)
    };
    let without = "export function wait(s: string, ms: number): string { return s + ms; }";
    let with = "export function wait(s: string, ms = 1000): string { return s + ms; }";
    assert_eq!(one_line(with, without), Some(DefaultEdit::Added));
    assert_eq!(one_line(without, with), Some(DefaultEdit::Removed));
    for (from, to) in [
        ("s + ms;", "s + ms + 1;"),
        ("): string", "): unknown"),
        ("(s: string", "(s: unknown"),
        ("export function", "export async function"),
    ] {
        assert_eq!(one_line(&with.replace(from, to), without), None, "{to}");
        assert_eq!(one_line(&without.replace(from, to), with), None, "{to}");
    }
}

#[test]
fn a_named_one_line_arrow_reads_against_its_recorded_source() {
    // #22131: an arrow bound to a name records the arrow alone, without
    // `export const wait = ` before it or the `;` after it.
    let file = Path::new("src/r.ts");
    let owner = "(s: string, ms = 1000) => s + ms";
    let new = "export const wait = (s: string, ms = 1000) => s + ms;";
    let edit =
        |old: &str| changed_default_parameter(file, owner, 0, new, old).map(|change| change.edit);
    assert_eq!(
        edit("export const wait = (s: string, ms = 500) => s + ms;"),
        Some(DefaultEdit::Moved)
    );
    assert_eq!(
        edit("export const wait = (s: string, ms: number) => s + ms;"),
        Some(DefaultEdit::Added)
    );
    // Code around the arrow must match too.
    for old in [
        "export const wait2 = (s: string, ms = 500) => s + ms;",
        "export const wait = (s: string, ms = 500) => s + ms; // later",
        "export const wait = (s: string, ms = 500) => s + ms + 1;",
    ] {
        assert_eq!(edit(old), None, "{old}");
    }
}

/// #21843: es-toolkit `withTimeout`. A default the edit adds or removes is as
/// unused as a moved one when every call passes the argument.
#[test]
fn an_added_or_removed_default_every_call_fills_is_not_exposed() -> Result<(), String> {
    const WAIT: &str =
        "export function wait(\n  s: string,\n  ms: number\n): string {\n  return s + ms;\n}\n";
    const WAIT_DEFAULT: &str =
        "export function wait(\n  s: string,\n  ms = 1000\n): string {\n  return s + ms;\n}\n";
    let test = |call: &str, expected: &str| {
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ wait }} from '../src/def';\n\nit('waits', () => {{\n  expect({call}).toBe({expected});\n}});\n"
        )
    };
    let filled = test("wait('foo', 5)", "'foo5'");
    let omitted = test("wait('foo')", "'foo1000'");
    for (label, source, old, new, wording, next_step) in [
        (
            "default-added",
            WAIT,
            "  ms: number",
            "  ms = 1000",
            "only adds a default value of `ms`",
            "add a test call that omits it",
        ),
        (
            "default-removed",
            WAIT_DEFAULT,
            "  ms = 1000",
            "  ms: number",
            "only removes the default value of `ms`",
            "if a caller may still omit the argument",
        ),
    ] {
        let read = |label: String, test: &str| {
            finding_at(&label, source, 3, old, new, &[("tests/def.test.ts", test)])
        };
        let finding = read(label.to_string(), &filled)?;
        assert_eq!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains(wording) && line.contains("`('foo', 5)`")),
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains(next_step)),
            "{label}: {:?}",
            finding.recommended_next_step
        );
        // A call that omits the argument does run the difference.
        let finding = read(format!("{label}-omitted"), &omitted)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn only_arguments_that_cannot_be_undefined_fill_a_default() {
    for argument in [
        "{ level: 'B' }",
        "{}",
        "[1, 2]",
        "'x'",
        "`t`",
        "0",
        "-1.5",
        "true",
        "null",
        "() => 1",
        "function () {}",
        "new Map()",
        "{ level: 'ZZZ' } as any",
        "{} satisfies Opts",
        "[1] as number[]",
    ] {
        assert!(argument_is_definitely_defined(argument), "{argument}");
    }
    for argument in [
        "undefined",
        "void 0",
        "opts",
        "opts.level",
        "make()",
        "...rest",
        "a ?? b",
        "{ a: 1 }.b",
        "new Foo().bar",
        "opts as Opts",
        "undefined!",
        "make() as Opts",
        "new Foo().get()",
        "new Foo() && undefined",
        "new Foo() ? undefined : 1",
        "",
    ] {
        assert!(!argument_is_definitely_defined(argument), "{argument}");
    }
}

/// The common layout: the test sits in a `describe` titled with the owner's
/// name, and that title is not a caller.
#[test]
fn a_describe_titled_with_the_owner_name_is_not_a_caller() -> Result<(), String> {
    let test = "import { describe, it, expect } from 'vitest';\nimport { pick } from '../src/def';\n\ndescribe('pick', () => {\n  it('joins the level', () => {\n    expect(pick('x', { level: 'B' })).toBe('xB');\n  });\n});\n";
    let finding = finding_at(
        "default-describe",
        PICK,
        3,
        PICK_OLD,
        PICK_NEW,
        &[("tests/def.test.ts", test)],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// tinycolor's layout: a multi-line import list and a cast argument. An
/// import that renames a binding keeps the verdict.
#[test]
fn a_multi_line_import_is_not_a_caller_but_a_renaming_one_refuses() -> Result<(), String> {
    let test = |import: &str| {
        format!(
            "import {{ describe, expect, it }} from 'vitest';\n{import}\n\ndescribe('pick', () => {{\n  it('joins', () => {{\n    expect(pick('x', {{ level: 'B' }} as any)).toBe('xB');\n  }});\n}});\n"
        )
    };
    let plain = test("import {\n  other,\n  pick,\n} from '../src/def';");
    let finding = finding_at(
        "default-multiline-import",
        PICK,
        3,
        PICK_OLD,
        PICK_NEW,
        &[("tests/def.test.ts", &plain)],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    let renamed = test(
        "import {\n  pick,\n  pick as choose,\n} from '../src/def';\nconst run = () => choose('y');",
    );
    let finding = finding_at(
        "default-renaming-import",
        PICK,
        3,
        PICK_OLD,
        PICK_NEW,
        &[("tests/def.test.ts", &renamed)],
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// tinycolor's other half: the test imports the owner's own name through an
/// `export *` barrel and is titled with that name. A barrel that renames the
/// owner keeps the verdict.
#[test]
fn a_barrel_import_under_the_owner_name_is_followed() -> Result<(), String> {
    let test = "import { it, expect } from 'vitest';\nimport { pick } from '../src/index';\n\nit('pick', () => {\n  expect(pick('x', { level: 'B' })).toBe('xB');\n});\n";
    let finding = finding_at(
        "default-barrel",
        PICK,
        3,
        PICK_OLD,
        PICK_NEW,
        &[
            ("tests/def.test.ts", test),
            ("src/index.ts", "export * from './def';\n"),
        ],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// Code after an import on its line, and another module's namespace import,
/// can reach the owner where the scan does not look: both keep the verdict.
#[test]
fn code_after_an_import_and_a_namespace_import_keep_the_verdict() -> Result<(), String> {
    let same_line = "import { it, expect } from 'vitest';\nimport { pick } from '../src/def'; const extra = pick('y');\n\nit('joins', () => {\n  expect(pick('x', { level: 'B' })).toBe('xB');\n});\n";
    let filled = pick_test("pick('x', { level: 'B' })", "'xB'");
    let registry = "import * as h from './def';\nexport const run = (name: string) => (h as any)[name]('y');\n";
    for (label, files) in [
        (
            "default-import-tail",
            vec![("tests/def.test.ts", same_line)],
        ),
        (
            "default-namespace-registry",
            vec![
                ("tests/def.test.ts", filled.as_str()),
                ("src/registry.ts", registry),
            ],
        ),
    ] {
        let finding = finding_at(label, PICK, 3, PICK_OLD, PICK_NEW, &files)?;
        assert_ne!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

const COUNTER: &str =
    "export class Counter {\n  n = 0;\n  inc(by: number = 1) { this.n += by; return this.n; }\n}\n";
const COUNTER_OLD: &str = "  inc(by: number = 1) { this.n += by; return this.n; }";
const COUNTER_NEW: &str = "  inc(by: number = 2) { this.n += by; return this.n; }";

fn counter_test(call: &str, expected: &str) -> String {
    format!(
        "import {{ it, expect }} from 'vitest';\nimport {{ Counter }} from '../src/def';\n\nit('counts', () => {{\n  const c = new Counter();\n  expect({call}).toBe({expected});\n}});\n"
    )
}

/// #16970: a class method's changed default reads like a function's. When
/// every receiver call passes the defaulted argument, the default never
/// applies and the method is not `exposed`; a call that omits it keeps the
/// verdict.
#[test]
fn a_method_default_every_call_fills_is_not_exposed() -> Result<(), String> {
    let finding = finding_at(
        "method-default-filled",
        COUNTER,
        3,
        COUNTER_OLD,
        COUNTER_NEW,
        &[("tests/def.test.ts", &counter_test("c.inc(1)", "1"))],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("only moves the default value of `by`")
                && line.contains("`(1)`")),
        "{:?}",
        finding.missing
    );
    for (label, call) in [
        ("method-default-omitted", "c.inc()"),
        ("method-default-undefined", "c.inc(undefined)"),
    ] {
        let finding = finding_at(
            label,
            COUNTER,
            3,
            COUNTER_OLD,
            COUNTER_NEW,
            &[("tests/def.test.ts", &counter_test(call, "2"))],
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A labelled method case: source, removed line, added line, extra files.
type MethodCase<'a> = (&'a str, &'a str, &'a str, &'a str, Vec<(&'a str, &'a str)>);

/// #16970 review: the method branch reads member calls on any receiver, so
/// each shape that can still apply the default, or that the text scan
/// cannot follow, keeps the verdict: a bare method reference, an omitting
/// `this.inc()` or computed `this['inc']()` / `this[ 'inc' ]()` in the owner
/// module, a class with an `extends` clause, an implicitly called method
/// name (`toString`, a stream's `start`), a call whose type arguments the
/// argument reader splits (`new Map<string, number>()`), a quoted
/// destructuring alias or variable key, a receiver that is not an owner
/// instance (`[new Cursor()].at(0)`, a reassigned, destructured, chained,
/// factory-built or shadowing local, a shadowed or import-renamed class
/// name, a construction cast on the next line), an omitting
/// optional-chain call, another workspace
/// file naming the method, and an omitting static call.
#[test]
fn a_method_caller_the_scan_cannot_resolve_keeps_the_verdict() -> Result<(), String> {
    let filled = counter_test("c.inc(1)", "1");
    let bare_reference = filled.replacen(
        "  expect(c.inc(1)).toBe(1);",
        "  expect(c.inc(1)).toBe(1);\n  [1].map(c.inc);",
        1,
    );
    let this_call = COUNTER.replacen(
        "\n}\n",
        "\n  twice() { this.inc(); return this.inc(); }\n}\n",
        1,
    );
    let computed_this = COUNTER.replacen(
        "\n}\n",
        "\n  twice() { this['inc'](); return this.n; }\n}\n",
        1,
    );
    let spaced_this = COUNTER.replacen(
        "\n}\n",
        "\n  twice() { this[ 'inc' ](); return this.n; }\n}\n",
        1,
    );
    let extends_base = COUNTER.replacen(
        "export class Counter {",
        "export class Counter extends Base {",
        1,
    );
    let extends_base = format!("{extends_base}class Base {{}}\n");
    let generic_extends = COUNTER.replacen(
        "export class Counter {",
        "export class Counter<T = {}> extends Base {",
        1,
    );
    let generic_extends = format!("{generic_extends}class Base {{}}\n");
    let protocol = COUNTER.replace("inc(by", "toString(by");
    let protocol_old = COUNTER_OLD.replacen("inc(by", "toString(by", 1);
    let protocol_new = COUNTER_NEW.replacen("inc(by", "toString(by", 1);
    let protocol_test = counter_test("c.toString(1)", "'1'");
    let optional_omitted = counter_test("c?.inc(1)", "1").replacen(
        "  expect(c?.inc(1)).toBe(1);",
        "  expect(c?.inc(1)).toBe(1);\n  c?.inc();",
        1,
    );
    let static_counter = COUNTER.replacen("  inc(by", "  static inc(by", 1);
    let static_old = COUNTER_OLD.replacen("  inc(by", "  static inc(by", 1);
    let static_new = COUNTER_NEW.replacen("  inc(by", "  static inc(by", 1);
    let static_test = "import { it, expect } from 'vitest';\nimport { Counter } from '../src/def';\n\nit('counts', () => {\n  expect(Counter.inc(1)).toBeGreaterThan(0);\n  Counter.inc();\n});\n";
    let read = "export class Counter {\n  n = 0;\n  read(m: Map<string, number>, k: number, limit: number = 1) { return limit; }\n}\n";
    let read_old = "  read(m: Map<string, number>, k: number, limit: number = 1) { return limit; }";
    let read_new = "  read(m: Map<string, number>, k: number, limit: number = 2) { return limit; }";
    let generic_omitted = counter_test("c.read(new Map<string, number>(), 7)", "1");
    let quoted_destructure = filled.replacen(
        "  expect(c.inc(1)).toBe(1);",
        "  expect(c.inc(1)).toBe(1);\n  const { 'inc': r } = c;\n  r.call(c);",
        1,
    );
    let variable_key = filled.replacen(
        "  expect(c.inc(1)).toBe(1);",
        "  expect(c.inc(1)).toBe(1);\n  const k = 'inc';\n  c[k]();",
        1,
    );
    let stream = COUNTER.replace("inc(by", "start(by");
    let stream_old = COUNTER_OLD.replacen("inc(by", "start(by", 1);
    let stream_new = COUNTER_NEW.replacen("inc(by", "start(by", 1);
    let stream_test = counter_test("c.start(1)", "1").replacen(
        "  expect(c.start(1)).toBe(1);",
        "  expect(c.start(1)).toBe(1);\n  new ReadableStream(c as any);",
        1,
    );
    let cursor = "export class Cursor {\n  n = 0;\n  at(i: number = 1) { return i; }\n}\n";
    let cursor_old = "  at(i: number = 1) { return i; }";
    let cursor_new = "  at(i: number = 2) { return i; }";
    let array_receiver = "import { it, expect } from 'vitest';\nimport { Cursor } from '../src/def';\n\nit('reads', () => {\n  const c = [new Cursor()];\n  expect(c.at(0)).toBeDefined();\n});\n";
    let reassigned = filled.replacen(
        "  const c = new Counter();",
        "  let c: any = new Counter();\n  c = makeOther();",
        1,
    );
    let with_line = |line: &str| {
        filled.replacen(
            "  expect(c.inc(1)).toBe(1);",
            &format!("  expect(c.inc(1)).toBe(1);\n  {line}"),
            1,
        )
    };
    let destructured = with_line("[c] = [other];").replacen("const c", "let c", 1);
    let shadowing_parameter = with_line("[other].forEach(c => c.inc(1));");
    let chained = filled.replacen("new Counter();", "new Counter().clone();", 1);
    let factory = filled.replacen("new Counter();", "newCounter();", 1);
    let non_ascii_title = with_line("données('inc', 1);");
    let class_shadow = "import { it, expect } from 'vitest';\nimport { Counter } from '../src/def';\n\nit('counts', () => {\n  const Counter = other;\n  expect(Counter.inc(1)).toBe(1);\n});\n";
    let shadowed_construction = filled.replacen(
        "  const c = new Counter();",
        "  const Counter = Other;\n  const c = new Counter();",
        1,
    );
    let renamed_import = filled.replacen(
        "import { Counter } from '../src/def';",
        "import { Counter as Real } from '../src/def';\nimport { Other as Counter } from '../src/other';",
        1,
    );
    let as_cast = filled.replacen("new Counter();", "new Counter()\n    as Other;", 1);
    let typed_shadow = "import { it, expect } from 'vitest';\nimport { Cursor } from '../src/def';\n\nit('reads', () => {\n  const c = new Cursor();\n  {\n    const c: number[] = [17];\n    expect(c.at(0)).toBe(17);\n  }\n});\n";
    let newline_chain = filled.replacen("new Counter();", "new Counter()\n    .clone();", 1);
    let cases: [MethodCase<'_>; 27] = [
        (
            "method-shadowed-class-construction",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &shadowed_construction)],
        ),
        (
            "method-renamed-class-import",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &renamed_import)],
        ),
        (
            "method-newline-as-cast",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &as_cast)],
        ),
        (
            "method-typed-shadowing-declaration",
            cursor,
            cursor_old,
            cursor_new,
            vec![("tests/def.test.ts", typed_shadow)],
        ),
        (
            "method-newline-chained-construction",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &newline_chain)],
        ),
        (
            "method-destructured-receiver",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &destructured)],
        ),
        (
            "method-shadowing-parameter",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &shadowing_parameter)],
        ),
        (
            "method-chained-construction",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &chained)],
        ),
        (
            "method-factory-receiver",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &factory)],
        ),
        (
            "method-non-ascii-title-callee",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &non_ascii_title)],
        ),
        (
            "method-shadowed-class",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", class_shadow)],
        ),
        (
            "method-array-receiver",
            cursor,
            cursor_old,
            cursor_new,
            vec![("tests/def.test.ts", array_receiver)],
        ),
        (
            "method-reassigned-receiver",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &reassigned)],
        ),
        (
            "method-generic-type-argument",
            read,
            read_old,
            read_new,
            vec![("tests/def.test.ts", &generic_omitted)],
        ),
        (
            "method-quoted-destructure",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &quoted_destructure)],
        ),
        (
            "method-variable-key",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &variable_key)],
        ),
        (
            "method-stream-host-callback",
            &stream,
            &stream_old,
            &stream_new,
            vec![("tests/def.test.ts", &stream_test)],
        ),
        (
            "method-generic-default-extends",
            &generic_extends,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &filled)],
        ),
        (
            "method-spaced-computed-this",
            &spaced_this,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &filled)],
        ),
        (
            "method-class-extends",
            &extends_base,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &filled)],
        ),
        (
            "method-implicitly-called",
            &protocol,
            &protocol_old,
            &protocol_new,
            vec![("tests/def.test.ts", &protocol_test)],
        ),
        (
            "method-bare-reference",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &bare_reference)],
        ),
        (
            "method-this-call",
            &this_call,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &filled)],
        ),
        (
            "method-computed-this",
            &computed_this,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &filled)],
        ),
        (
            "method-optional-omitted",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![("tests/def.test.ts", &optional_omitted)],
        ),
        (
            "method-other-file",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            vec![
                ("tests/def.test.ts", &filled),
                (
                    "src/use.ts",
                    "import { Counter } from './def';\nexport const bump = (c: Counter) => c.inc();\n",
                ),
            ],
        ),
        (
            "method-static-omitted",
            &static_counter,
            &static_old,
            &static_new,
            vec![("tests/def.test.ts", static_test)],
        ),
    ];
    for (label, source, old, new, files) in cases {
        let finding = finding_at(label, source, 3, old, new, &files)?;
        assert!(
            !finding
                .missing
                .iter()
                .any(|line| line.contains("only moves the default value")),
            "{label}: {:?}",
            finding.missing
        );
        assert_ne!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// #16970 review: a filled optional-chain call, a filled static call, a
/// typed binding, a non-ASCII local, a fresh `new Counter().inc(1)` and test
/// titles naming the method are read like an instance call, so the default never applies.
#[test]
fn a_filled_optional_or_static_method_call_is_not_exposed() -> Result<(), String> {
    let static_counter = COUNTER.replacen("  inc(by", "  static inc(by", 1);
    let static_old = COUNTER_OLD.replacen("  inc(by", "  static inc(by", 1);
    let static_new = COUNTER_NEW.replacen("  inc(by", "  static inc(by", 1);
    let static_test = "import { it, expect } from 'vitest';\nimport { Counter } from '../src/def';\n\nit('counts', () => {\n  expect(Counter.inc(1)).toBeGreaterThan(0);\n});\n";
    let optional = counter_test("c?.inc(1)", "1");
    let titled = "import { describe, it, expect } from 'vitest';\nimport { Counter } from '../src/def';\n\ndescribe('inc', () => {\n  it('inc', () => {\n    const c: Counter = new Counter();\n    expect(c.inc(1)).toBe(1);\n    expect(new Counter().inc(1)).toBe(1);\n  });\n});\n";
    let expect_receiver = counter_test("c.inc(1)", "1").replacen(
        "  expect(c.inc(1)).toBe(1);",
        "  expect(c.inc(1)).toBe(1);\n  expect(c).toBeDefined();",
        1,
    );
    let non_ascii = counter_test("café.inc(1)", "1").replacen("const c = ", "const café = ", 1);
    let static_optional = static_test.replacen("Counter.inc(1)", "Counter?.inc(1)", 1);
    let cases: [(&str, &str, &str, &str, &str); 6] = [
        (
            "method-static-optional-filled",
            &static_counter,
            &static_old,
            &static_new,
            &static_optional,
        ),
        (
            "method-non-ascii-receiver",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            &non_ascii,
        ),
        (
            "method-expect-receiver",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            &expect_receiver,
        ),
        (
            "method-titled-typed-fresh",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            titled,
        ),
        (
            "method-optional-filled",
            COUNTER,
            COUNTER_OLD,
            COUNTER_NEW,
            &optional,
        ),
        (
            "method-static-filled",
            &static_counter,
            &static_old,
            &static_new,
            static_test,
        ),
    ];
    for (label, source, old, new, test) in cases {
        let finding = finding_at(label, source, 3, old, new, &[("tests/def.test.ts", test)])?;
        assert_eq!(
            finding.class,
            ExposureClass::ReachableUnrevealed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// #22131: the same reading for a default on a one-line arrow bound to a name.
#[test]
fn a_one_line_arrow_default_every_call_fills_is_not_exposed() -> Result<(), String> {
    const OLD: &str = "export const wait = (s: string, ms = 500) => s + ms;";
    const NEW: &str = "export const wait = (s: string, ms = 1000) => s + ms;";
    let test = |call: &str, expected: &str| {
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ wait }} from '../src/def';\n\nit('waits', () => {{\n  expect({call}).toBe({expected});\n}});\n"
        )
    };
    let filled = finding_at(
        "arrow-default-filled",
        OLD,
        1,
        OLD,
        NEW,
        &[("tests/def.test.ts", &test("wait('foo', 5)", "'foo5'"))],
    )?;
    assert_eq!(filled.class, ExposureClass::ReachableUnrevealed);
    // A call that omits the argument still reads the new default.
    let omitted = finding_at(
        "arrow-default-omitted",
        OLD,
        1,
        OLD,
        NEW,
        &[("tests/def.test.ts", &test("wait('foo')", "'foo1000'"))],
    )?;
    assert_eq!(omitted.class, ExposureClass::Exposed);
    Ok(())
}
