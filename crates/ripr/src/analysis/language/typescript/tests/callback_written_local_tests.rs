//! A test-local record of callback runs does not witness an unrelated side
//! effect in the owner (#20895).
//!
//! Every case runs `TypeScriptAdapter::analyze_diff` over a real workspace
//! with the old line removed and the new line added, and asserts the test is
//! related before it asserts the class.

use super::*;

const STORE: &str = "this.hs.push(fn)";
const PUSH_OLD: &str = "this.names.push('x')";
const PUSH_NEW: &str = "this.names.push('y')";
const RUN: &str = "run() { this.hs.forEach((h) => h()) }";

const ORDER: &str = "  const h = new H(); const order: string[] = []\n  h.hook('a', () => { order.push('first') }); h.hook('b', () => { order.push('second') })\n  h.run()\n  expect(order).toEqual(['first', 'second'])";

fn owner(body: &str, run: &str) -> String {
    format!(
        "export class H {{\n  hs: Array<() => void> = []\n  names: string[] = []\n  hook(name: string, fn: () => void) {{\n    {body}\n    return () => {{}}\n  }}\n  {run}\n}}\n"
    )
}

fn test_file(body: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest'\nimport {{ H }} from '../src/lib'\ntest('t', () => {{\n{body}\n}})\n"
    )
}

struct Edit {
    /// Owner source after the edit.
    source: String,
    /// The changed line before and after, trimmed.
    old: &'static str,
    new: &'static str,
}

fn push_edit(run: &str) -> Edit {
    Edit {
        source: owner(&format!("{PUSH_NEW}\n    {STORE}"), run),
        old: PUSH_OLD,
        new: PUSH_NEW,
    }
}

fn body_edit(body: &str, old: &'static str, new: &'static str) -> Edit {
    Edit {
        source: owner(body, RUN),
        old,
        new,
    }
}

fn class_of(label: &str, edit: &Edit, test: &str) -> Result<ExposureClass, String> {
    class_with(label, edit, test, &[], &[])
}

/// `also` lists further `(old, new)` lines the same diff replaced; their
/// findings are ignored. `modules` are files beside the owner.
fn class_with(
    label: &str,
    edit: &Edit,
    test: &str,
    also: &[(&str, &str)],
    modules: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    let at = |new: &str| {
        edit.source
            .lines()
            .enumerate()
            .find(|(_, text)| text.trim() == new)
            .map(|(index, text)| (index + 1, text.trim_end_matches('\r')))
            .ok_or_else(|| format!("{label}: `{new}` is missing from the owner"))
    };
    let (line, text) = at(edit.new)?;
    let old = text.replace(edit.new, edit.old);
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/lib.ts"), &edit.source)?;
    ts_write_file(&root.join("test/lib.test.ts"), test)?;
    let mut changed = changed_with_lines("src/lib.ts", &[(line, text)]);
    changed
        .removed_lines
        .push(crate::analysis::diff::ChangedLine {
            line,
            text: old,
            new_side_line: line,
        });
    for (path, source) in modules {
        ts_write_file(&root.join(path), source)?;
    }
    for (old, new) in also {
        let (line, text) = at(new)?;
        for (lines, text) in [
            (&mut changed.added_lines, text.to_string()),
            (&mut changed.removed_lines, text.replace(new, old)),
        ] {
            lines.push(crate::analysis::diff::ChangedLine {
                line,
                text,
                new_side_line: line,
            });
        }
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let finding = result
        .findings
        .iter()
        .find(|finding| finding.probe.expression.trim() == edit.new)
        .ok_or_else(|| format!("{label}: no finding for the changed line"))?;
    assert!(
        !finding.related_tests.is_empty(),
        "{label}: the test must be related"
    );
    Ok(finding.class.clone())
}

fn expect_rows(rows: Vec<(&str, Edit, String)>, want: ExposureClass) -> Result<(), String> {
    let mut wrong = Vec::new();
    for (label, edit, test) in rows {
        let class = class_of(label, &edit, &test)?;
        if class != want {
            wrong.push((label, class));
        }
    }
    assert!(wrong.is_empty(), "expected {want:?}: {wrong:?}");
    Ok(())
}

#[test]
fn unrelated_effect_is_not_witnessed_by_a_callback_record() -> Result<(), String> {
    let counter = "  const h = new H(); let c = 0\n  h.hook('a', () => { c++ }); h.hook('b', () => c++)\n  h.run()\n  expect(c).toBe(2)";
    let define = "Object.defineProperty(fn, 'name', { get: () => 'cc' })";
    let rows = vec![
        ("cwl-order", push_edit(RUN), test_file(ORDER)),
        ("cwl-counter", push_edit(RUN), test_file(counter)),
        (
            "cwl-length",
            push_edit(RUN),
            test_file(&ORDER.replace(
                "expect(order).toEqual(['first', 'second'])",
                "expect(order.length).toBe(2)",
            )),
        ),
        (
            "cwl-split-push",
            body_edit(
                &format!("this.names\n      .push(\n        'y')\n    {STORE}"),
                "'x')",
                "'y')",
            ),
            test_file(ORDER),
        ),
        (
            "cwl-console",
            body_edit(
                &format!("console.debug('rag ' + name)\n    {STORE}"),
                "console.debug('reg ' + name)",
                "console.debug('rag ' + name)",
            ),
            test_file(ORDER),
        ),
        (
            "cwl-define-property",
            body_edit(
                &format!("{define}\n    {STORE}"),
                "Object.defineProperty(fn, 'name', { get: () => 'cb' })",
                define,
            ),
            test_file(ORDER),
        ),
        (
            "cwl-crlf",
            Edit {
                source: push_edit(RUN).source.replace('\n', "\r\n"),
                old: PUSH_OLD,
                new: PUSH_NEW,
            },
            test_file(ORDER).replace('\n', "\r\n"),
        ),
    ];
    expect_rows(rows, ExposureClass::WeaklyExposed)
}

/// The changed statement decides the callbacks, or the file reads what it
/// writes.
#[test]
fn effect_that_may_decide_the_callbacks_keeps_credit() -> Result<(), String> {
    let order = || test_file(ORDER);
    let before_return = format!("{PUSH_NEW}\n    if (!name) return () => {{}}\n    {STORE}");
    let read_later = format!("{PUSH_NEW}\n    if (this.names[0] === 'x') {STORE}");
    let rows = vec![
        (
            "cwl-keep-store",
            body_edit(
                &format!("{PUSH_OLD}\n    this.names.push(fn as any)"),
                STORE,
                "this.names.push(fn as any)",
            ),
            order(),
        ),
        (
            "cwl-keep-store-order",
            body_edit("this.hs.unshift(fn)", STORE, "this.hs.unshift(fn)"),
            order(),
        ),
        (
            "cwl-keep-reverse",
            Edit {
                source: owner(
                    &format!("{PUSH_OLD}\n    {STORE}"),
                    "run() { [...this.hs].reverse().forEach((h) => h()) }",
                ),
                old: RUN,
                new: "run() { [...this.hs].reverse().forEach((h) => h()) }",
            },
            order(),
        ),
        (
            "cwl-keep-before-return",
            body_edit(&before_return, PUSH_OLD, PUSH_NEW),
            order(),
        ),
        (
            "cwl-keep-read-later",
            body_edit(&read_later, PUSH_OLD, PUSH_NEW),
            order(),
        ),
        (
            "cwl-keep-read-in-run",
            push_edit("run() { if (this.names.includes('x')) this.hs.forEach((h) => h()) }"),
            order(),
        ),
        (
            "cwl-keep-whole-instance-read",
            push_edit("run() { if (JSON.stringify(this).length > 3) this.hs.forEach((h) => h()) }"),
            order(),
        ),
        (
            "cwl-keep-computed-read",
            push_edit("run() { if (this['names'].length) this.hs.forEach((h) => h()) }"),
            order(),
        ),
        (
            "cwl-keep-template-read",
            push_edit("run() { if (`${this.names}`) this.hs.forEach((h) => h()) }"),
            order(),
        ),
        (
            "cwl-keep-name-read",
            Edit {
                source: owner(
                    &format!(
                        "Object.defineProperty(fn, 'name', {{ get: () => name }})\n    {STORE}"
                    ),
                    "run() { this.hs.sort((a, b) => a.name.localeCompare(b.name)).forEach((h) => h()) }",
                ),
                old: "Object.defineProperty(fn, 'name', { get: () => 'b' })",
                new: "Object.defineProperty(fn, 'name', { get: () => name })",
            },
            order(),
        ),
        (
            "cwl-keep-patched-console",
            Edit {
                source: format!(
                    "console.debug = () => {{}}\n{}",
                    owner(&format!("console.debug('rag ' + name)\n    {STORE}"), RUN)
                ),
                old: "console.debug('reg ' + name)",
                new: "console.debug('rag ' + name)",
            },
            order(),
        ),
    ];
    expect_rows(rows, ExposureClass::Exposed)
}

/// The local is not written only by the test's own callbacks, or the test
/// reads more than it.
#[test]
fn local_that_may_hold_owner_state_keeps_credit() -> Result<(), String> {
    let with = |from: &str, to: &str| test_file(&ORDER.replace(from, to));
    let expected = "expect(order).toEqual(['first', 'second'])";
    let tests = [
        (
            "cwl-keep-state-read",
            test_file(
                "  const h = new H()\n  h.hook('a', () => {})\n  expect(h.names).toEqual(['x'])",
            ),
        ),
        (
            "cwl-keep-return-value",
            test_file(
                "  const h = new H(); const order: unknown[] = []\n  order.push(h.hook('a', () => {}))\n  expect(order.length).toBe(1)",
            ),
        ),
        (
            "cwl-keep-passed-in",
            with("h.run()", "h.hook(order as any, () => {})\n  h.run()"),
        ),
        (
            "cwl-keep-alias",
            with("h.run()", "const o2 = order\n  h.run()"),
        ),
        ("cwl-keep-call", with("h.run()", "h.run.call(h)")),
        (
            "cwl-keep-both",
            with(
                expected,
                "expect([order, h.names]).toEqual([['first', 'second'], ['x']])",
            ),
        ),
        (
            "cwl-keep-second-assertion",
            with(
                expected,
                "expect(order).toEqual(['first', 'second'])\n  expect(h.names).toEqual(['x', 'x'])",
            ),
        ),
        (
            "cwl-keep-callback-reads-state",
            with("order.push('first')", "order.push(h.names[0])"),
        ),
        (
            "cwl-keep-patched-prototype",
            format!(
                "{}test('u', () => {{ new H().run() }})\nH.prototype.run = function () {{}}\n",
                test_file(ORDER)
            ),
        ),
    ];
    let rows = tests
        .into_iter()
        .map(|(label, test)| (label, push_edit(RUN), test))
        .collect();
    expect_rows(rows, ExposureClass::Exposed)
}

fn defined(old: &'static str, new: &'static str, param: &str, run: &str) -> Edit {
    Edit {
        source: owner(&format!("{new}\n    {STORE}"), run)
            .replace("fn: () => void) {", &format!("{param}) {{")),
        old,
        new,
    }
}

const GET_CB: &str = "Object.defineProperty(fn, 'name', { get: () => 'cb' })";
const GET_EMPTY: &str = "Object.defineProperty(fn, 'name', { get: () => '' })";
const TYPED: &str = "fn: () => void";

/// Each way a `defineProperty` edit can still decide the callbacks.
#[test]
fn definition_that_may_decide_the_callbacks_keeps_credit() -> Result<(), String> {
    let skips = "run() { for (const fn of this.hs) { if (!fn.name) continue; fn() } }";
    let guarded = format!("if (!fn.name) {{\n      {GET_EMPTY}\n    }}\n    {STORE}");
    let value = "Object.defineProperty(fn, 'name', { value: 'b', writable: true })";
    let rows = vec![
        (
            "cwl-keep-name-guard-in-run",
            defined(GET_CB, GET_EMPTY, TYPED, skips),
        ),
        (
            "cwl-keep-name-guard-in-hook",
            Edit {
                source: owner(&guarded, RUN),
                old: GET_CB,
                new: GET_EMPTY,
            },
        ),
        (
            "cwl-keep-string-target",
            defined(
                GET_CB,
                "Object.defineProperty(name, 'name', { get: () => '' })",
                TYPED,
                RUN,
            ),
        ),
        (
            "cwl-keep-other-key",
            defined(
                GET_CB,
                "Object.defineProperty(fn, 'displayName', { get: () => 'cb' })",
                TYPED,
                RUN,
            ),
        ),
        (
            "cwl-keep-untyped-target",
            defined(GET_CB, GET_EMPTY, "fn: any", RUN),
        ),
        (
            "cwl-keep-flag-change",
            defined(
                "Object.defineProperty(fn, 'name', { get: () => 'cb', configurable: true })",
                "Object.defineProperty(fn, 'name', { get: () => 'cb', configurable: false })",
                TYPED,
                RUN,
            ),
        ),
        (
            "cwl-keep-writable",
            defined(
                "Object.defineProperty(fn, 'name', { value: 'a', writable: true })",
                value,
                TYPED,
                RUN,
            ),
        ),
    ];
    let rows = rows
        .into_iter()
        .map(|(label, edit)| (label, edit, test_file(ORDER)))
        .collect();
    expect_rows(rows, ExposureClass::Exposed)
}

/// A read of the pushed array or of the instance, and arguments that can
/// throw.
#[test]
fn push_or_message_that_may_be_read_or_throw_keeps_credit() -> Result<(), String> {
    let beside = |extra: &str| {
        let mut edit = push_edit(RUN);
        edit.source.push_str(extra);
        edit
    };
    let message = |param: &str, old, new| Edit {
        source: owner(&format!("{new}\n    {STORE}"), RUN).replace("name: string, ", param),
        old,
        new,
    };
    let rows = vec![
        (
            "cwl-keep-push-result",
            push_edit(
                "run() { if (this.names.push('r') > 3) return; this.hs.forEach((h) => h()) }",
            ),
        ),
        (
            "cwl-keep-push-index",
            push_edit(
                "run() { const i = this.names.push('r') - 1; if (i) this.hs.forEach((h) => h()) }",
            ),
        ),
        (
            "cwl-keep-omitted-length",
            message(
                "name: string, tags?: string[], ",
                "console.debug('reg ' + name)",
                "console.debug('reg ' + tags.length)",
            ),
        ),
        (
            "cwl-keep-symbol-concat",
            message(
                "name: symbol, ",
                "console.debug(name)",
                "console.debug('' + name)",
            ),
        ),
        (
            "cwl-keep-built-instance",
            beside("export const shared = new H()\n"),
        ),
        (
            "cwl-keep-values",
            beside("export function dump(o: H) { return Object.values(o) }\n"),
        ),
        (
            "cwl-keep-computed-key",
            beside("export function get(o: any, k: string) { return o[k] }\n"),
        ),
        (
            "cwl-keep-spread",
            beside("export function copy(o: H) { return { ...o } }\n"),
        ),
        (
            "cwl-keep-passed-this",
            push_edit("run() { String.call(this); this.hs.forEach((h) => h()) }"),
        ),
        (
            "cwl-keep-bound-this",
            push_edit("run() { gate.bind(this)(); this.hs.forEach((h) => h()) }"),
        ),
    ];
    let rows = rows
        .into_iter()
        .map(|(label, edit)| (label, edit, test_file(ORDER)))
        .collect();
    expect_rows(rows, ExposureClass::Exposed)
}

/// A function from elsewhere that becomes a method, or a class whose members
/// the source does not spell, may read the pushed field.
#[test]
fn field_reachable_through_a_foreign_method_keeps_credit() -> Result<(), String> {
    let with = |head: &str, member: &str| {
        let mut edit = push_edit(member);
        edit.source = format!("{head}{}", edit.source);
        edit
    };
    let import = "import { runAll } from './run'\n";
    expect_rows(
        vec![(
            "cwl-called-import",
            with(import, "run() { runAll(this.hs) }"),
            test_file(ORDER),
        )],
        ExposureClass::WeaklyExposed,
    )?;
    let rows = vec![
        ("cwl-keep-import-field", with(import, "run = runAll")),
        (
            "cwl-keep-import-assigned",
            with(import, "run() {}\n  constructor() { this.run = runAll }"),
        ),
        (
            "cwl-keep-import-factory",
            with("import { make } from './run'\n", "run = make()"),
        ),
        (
            "cwl-keep-import-through-local",
            with(
                "import { make } from './run'\nconst made = make()\n",
                "run = made",
            ),
        ),
        (
            "cwl-keep-required",
            with("const { runAll } = require('./run')\n", "run = runAll"),
        ),
        (
            "cwl-keep-prototype",
            with(
                "",
                "run() {}\n  static patch(f: any) { H.prototype.run = f }",
            ),
        ),
        (
            "cwl-keep-computed-member",
            with("const key = 'run'\n", "run() {}\n  [key]() {}"),
        ),
        (
            "cwl-keep-decorator",
            with("declare const logged: any\n", "@logged run() {}"),
        ),
    ];
    let rows = rows
        .into_iter()
        .map(|(label, edit)| (label, edit, test_file(ORDER)))
        .collect();
    expect_rows(rows, ExposureClass::Exposed)
}

/// A module array counts only while no other module can reach it.
#[test]
fn exported_array_keeps_credit() -> Result<(), String> {
    let module = |declare: &str, after: &str| Edit {
        source: format!(
            "{declare} names: string[] = []\nconst hs: Array<() => void> = []\nexport function hook(name: string, fn: () => void) {{\n  names.push('y')\n  hs.push(fn)\n}}\nexport function run() {{ hs.forEach((h) => h()) }}\n{after}"
        ),
        old: "names.push('x')",
        new: "names.push('y')",
    };
    let test = "import { expect, test } from 'vitest'\nimport { hook, run } from '../src/lib'\ntest('t', () => {\n  const order: string[] = []\n  hook('a', () => { order.push('first') })\n  run()\n  expect(order).toEqual(['first'])\n})\n";
    expect_rows(
        vec![("cwl-private-array", module("const", ""), test.to_string())],
        ExposureClass::WeaklyExposed,
    )?;
    let rows = vec![
        (
            "cwl-keep-export-const",
            module("export const", ""),
            test.to_string(),
        ),
        (
            "cwl-keep-export-list",
            module("const", "export { names }\n"),
            test.to_string(),
        ),
    ];
    expect_rows(rows, ExposureClass::Exposed)
}

/// The old statement cannot be rebuilt when two of its lines changed.
#[test]
fn statement_with_two_changed_lines_keeps_credit() -> Result<(), String> {
    let edit = Edit {
        source: owner(
            &format!("this.names\n      .push(\n        'y')\n    {STORE}"),
            RUN,
        ),
        old: "'x')",
        new: "'y')",
    };
    let class = class_with(
        "cwl-keep-two-lines",
        &edit,
        &test_file(ORDER),
        &[("this.hs", "this.names")],
        &[],
    )?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

/// A module the owner loads may order or skip callbacks by their name.
#[test]
fn name_read_in_a_loaded_module_keeps_credit() -> Result<(), String> {
    let keyed = "const K = 'name'\nexport const each = (xs: any[]) => xs.filter((h) => h[K]).forEach((h) => h())\n";
    let quiet = "export const each = (xs: Array<() => void>) => xs.forEach((h) => h())\n";
    let reads = "export const each = (xs: Array<() => void>) => xs.filter((h) => h.name).forEach((h) => h())\n";
    for (label, module, want) in [
        ("cwl-quiet-module", quiet, ExposureClass::WeaklyExposed),
        ("cwl-keep-module-name-read", reads, ExposureClass::Exposed),
        (
            "cwl-keep-module-computed-read",
            keyed,
            ExposureClass::Exposed,
        ),
    ] {
        let mut edit = defined(GET_CB, GET_EMPTY, TYPED, "run() { each(this.hs) }");
        edit.source = format!("import {{ each }} from './utils'\n{}", edit.source);
        let modules = [("src/utils.ts", module)];
        let class = class_with(label, &edit, &test_file(ORDER), &[], &modules)?;
        assert_eq!(class, want, "{label}");
    }
    Ok(())
}
