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
    let (line, text) = edit
        .source
        .lines()
        .enumerate()
        .find(|(_, text)| text.trim() == edit.new)
        .map(|(index, text)| (index + 1, text.trim_end_matches('\r')))
        .ok_or_else(|| format!("{label}: the changed line is missing from the owner"))?;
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
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let [finding] = result.findings.as_slice() else {
        return Err(format!(
            "{label}: one finding, got {}",
            result.findings.len()
        ));
    };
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
    let guarded = format!(
        "if (!fn.name) {{\n      try {{\n        Object.defineProperty(fn, 'name', {{\n          get: () => '' + name,\n          configurable: true,\n        }})\n      }} catch {{}}\n    }}\n    {STORE}"
    );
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
            "cwl-define-property-guarded",
            body_edit(
                &guarded,
                "get: () => '_' + name.replace(/\\W+/g, '_') + '_cb',",
                "get: () => '' + name,",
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
