//! A write to an owner-local Vue ref is credited only by a test that reads the
//! ref after the write ran (#21299).

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    let parent = path.parent().ok_or("a file needs a folder")?;
    fs::create_dir_all(parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A whole-file diff that replaces the lines `from` with `to` in `src/m.ts`.
fn diff(old: &str, from: &str, to: &str) -> Result<String, String> {
    let (before, after) = old
        .split_once(from)
        .filter(|(before, _)| before.ends_with('\n') && from.ends_with('\n') && from != to)
        .ok_or("the edit must change whole lines")?;
    let mut out = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{} +1,{} @@\n",
        old.lines().count(),
        old.lines().count() - from.lines().count() + to.lines().count()
    );
    for (mark, lines) in [(' ', before), ('-', from), ('+', to), (' ', after)] {
        for line in lines.lines() {
            out.push_str(&format!("{mark}{line}\n"));
        }
    }
    Ok(out)
}

/// The one finding for replacing `from` with `to` in `owner`.
fn finding(owner: &str, from: &str, to: &str, test_file: &str) -> Result<Value, String> {
    let findings = findings(owner, from, to, test_file, &[])?;
    match findings.as_slice() {
        [finding] => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {findings:?}")),
    }
}

/// Every finding for that edit, with `more` files beside the one test file.
fn findings(
    owner: &str,
    from: &str,
    to: &str,
    test_file: &str,
    more: &[(&str, &str)],
) -> Result<Vec<Value>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if owner.matches(from).count() != 1 {
        return Err(format!("`{from}` must occur once in the owner"));
    }
    let new = owner.replacen(from, to, 1);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-ref-write-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*","react":"*","vue":"*"}}"#,
    )?;
    write_file(root, "src/m.ts", &new)?;
    write_file(root, "test/m.test.ts", test_file)?;
    for (path, contents) in more {
        write_file(root, path, contents)?;
    }
    write_file(root, "change.diff", &diff(owner, from, to)?)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!("ripr check exited {}", output.status));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    report["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("missing findings: {report}"))
}

const SIDEBAR: &str = r#"import { computed, ref } from 'vue'
export function useSidebar(query: { value: string }) {
  const drawer = ref(false)
  const sidebar = computed<boolean>({
    get: () => (query.value ? query.value === 'true' : drawer.value),
    set: (value: boolean) => {
      drawer.value = value
    },
  })
  function toggle() {
    const value = !sidebar.value
    sidebar.value = value
    query.value = String(value)
  }
  return { sidebar, toggle }
}
"#;
const SETTER_WRITE: &str = "      drawer.value = value\n";
const TOGGLE_WRITE: &str = "    sidebar.value = value\n";

const COUNT: &str = r#"import { ref } from 'vue'
export function useCount(log: string[]) {
  const count = ref(0)
  const log_ = log
  const bump = () => {
    const next = 2
    count.value = next
    log_.push('bump')
  }
  return { count, bump }
}
"#;
const COUNT_WRITE: &str = "    count.value = next\n";

const DIALOG: &str = r#"import { ref } from 'vue'
export function useDialog() {
  const isOpen = ref('no')
  const count = ref(0)
  function close() {
    isOpen.value = 'no'
  }
  function open() {
    isOpen.value = 'yes'
    count.value++
  }
  return { isOpen, count, close, open }
}
"#;
const OPEN_WRITE: &str = "    isOpen.value = 'yes'\n";

fn dialog_test(body: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest'\nimport {{ useDialog }} from '../src/m'\n\ntest('starts closed', () => {{\n  expect(useDialog().isOpen.value).toBe('no')\n}})\n\ntest('counts', () => {{\n  const {{ count, close, open }} = useDialog()\n{body}  expect(count.value).toBe(1)\n}})\n"
    )
}

fn toggle_test(body: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest'\nimport {{ useSidebar }} from '../src/m'\n\ntest('reads the query', () => {{\n  expect(useSidebar({{ value: 'true' }}).sidebar.value).toBe(true)\n}})\n\ntest('toggles', () => {{\n{body}}})\n"
    )
}

fn count_test(body: &str) -> String {
    format!(
        "import {{ expect, test, vi, waitFor }} from 'vitest'\nimport {{ watch }} from 'vue'\nimport {{ useCount }} from '../src/m'\n\ntest('starts at zero', () => {{\n  expect(useCount([]).count.value).toBe(0)\n}})\n\ntest('logs', async () => {{\n  const log: string[] = []\n{body}  expect(log.length).toBe(1)\n}})\n"
    )
}

const TOGGLES_ONLY: &str = "  const query = { value: 'false' }\n  const { toggle } = useSidebar(query)\n  toggle()\n  expect(query.value).toBe('true')\n";

/// Checks a table with a case per line: the verdict, what the case shows, an
/// edit of the owner (`old ==> new`), the related test's body, and more code
/// for its file. `; ` ends a line of code, and `\\n` a line of an edit.
fn check_table(
    owner: &str,
    (write, written): (&str, &str),
    test: fn(&str) -> String,
    table: &str,
) -> Result<(), String> {
    for case in table.trim().lines() {
        let columns: Vec<&str> = case.split(" | ").map(str::trim).collect();
        let [class, name, edit, body, more] = columns.as_slice() else {
            return Err(format!("five columns: {case}"));
        };
        let edit = edit.replace("\\n", "\n");
        let (from, to) = edit.split_once(" ==> ").unwrap_or_default();
        if !owner.contains(from) {
            return Err(format!("`{from}` is not in the owner: {case}"));
        }
        let body = format!("  {}\n", body.replace("; ", "\n  "));
        let test = format!("{}\n{}\n", test(&body), more.replace("; ", "\n"));
        let finding = finding(&owner.replacen(from, to, 1), write, written, &test)
            .map_err(|error| format!("{name}: {error}"))?;
        // Fixture construction: a related test with an exact assertion is
        // what makes the ladder credit each of these cases.
        if finding["related_tests"][0]["oracle_strength"] != "strong" {
            return Err(format!("{name}: no exact assertion: {finding}"));
        }
        if finding["classification"] != *class {
            let missing = &finding["missing"];
            return Err(format!("{name}: not {class}: {missing}"));
        }
    }
    Ok(())
}

const COUNT_CASES: &str = r#"
weakly_exposed | read before the write |  | const { count, bump } = useCount(log); expect(count.value).toBe(0); bump() | //
exposed | read after the call |  | const { count, bump } = useCount(log); bump(); expect(count.value).toBe(2) | //
exposed | read through the result |  | const state = useCount(log); state.bump(); expect(state.count.value).toBe(2) | //
exposed | read in the arguments of another write | return { count ==> const other = ref(1); return { other, count | const { count, bump } = useCount(log); bump(); useCount((expect(count.value).toBe(2), log)).other.value = 0 | //
exposed | the ref itself is handed on |  | const { count, bump } = useCount(log); const seen = count; bump(); expect(seen.value).toBe(2) | //
exposed | a watcher |  | const { count, bump } = useCount(log); watch(() => count.value, vi.fn(), { flush: 'sync' }); bump() | //
exposed | a read in a callback |  | const { count, bump } = useCount(log); const read = () => count.value; bump(); expect(read()).toBe(2) | //
exposed | a loop |  | const { count, bump } = useCount(log); for (const total of [0, 2]) { expect(count.value).toBe(total); if (total === 0) bump(); } | //
exposed | the closure reads the ref later | log_.push('bump') ==> log_.push(String(count.value)) | const { bump } = useCount(log); bump() | //
exposed | an owner watcher | return { count ==> watch(count, () => log_.push('seen')); return { count | const { bump } = useCount(log); bump() | //
exposed | a ref made from a value the caller holds | ref(0) ==> ref(log as any) | const { bump } = useCount(log); bump() | //
exposed | the ref is handed on | return { count ==> log_.concat(count as any); return { count | const { bump } = useCount(log); bump() | //
exposed | the owner reads the ref in the statement that calls | return { count ==> const report = () => { log_.push((bump(), String(count.value))) }; return { report, count | const { report } = useCount(log); report(); expect(log.pop()).toBe('2') | //
exposed | a call in the arguments of a call | return { count ==> const report = () => { bump(bump(), log_.push(String(count.value))) }; return { report, count | const { report } = useCount(log); report(); expect(log.pop()).toBe('bump') | //
weakly_exposed | the owner reads the ref before it calls | return { count ==> const report = () => { log_.push(String(count.value), String(bump())) }; return { report, count | const { report } = useCount(log); report(); expect(log.pop()).toBe('undefined') | //
exposed | a helper runs the owner |  | const { bump } = useCount(log); bump() | function total() { const state = useCount([]); state.bump(); return state.count.value; }; test('counts', () => { expect(total()).toBe(2); })
"#;

/// The test uses `save` before the write, and `save` reads the ref once the
/// write has run. The async test could see the deletion through `done`.
const SAVE_FIRST_CASES: &str = r#"
exposed | an async function | return { ==> async function save() { await null; log_.push(String(count.value)) }; return { save, | const { bump, save } = useCount(log); const done = save(); bump(); await done | //
exposed | a timer | return { ==> function save() { setTimeout(() => log_.push(String(count.value)), 10) }; return { save, | const { bump, save } = useCount(log); const done = save(); bump(); await done | //
exposed | a function that calls one with a timer | return { ==> function later() { setTimeout(() => log_.push(String(count.value)), 10) }; function save() { later() }; return { save, | const { bump, save } = useCount(log); const done = save(); bump(); await done | //
exposed | a returned closure | return { ==> function save() { return () => count.value }; return { save, | const { bump, save } = useCount(log); const done = save(); bump(); await done | //
exposed | an object with a live getter | return { ==> function save() { return { get n() { return count.value } } }; return { save, | const { bump, save } = useCount(log); const done = save(); bump(); await done | //
weakly_exposed | a function that reads the ref at once | return { ==> function save() { log_.push(String(count.value)) }; return { save, | const { bump, save } = useCount(log); const done = save(); bump(); await done | //
"#;

/// Every test of a related file counts, whatever it asserts with.
const LATER_TEST_CASES: &str = r#"
exposed | a loose matcher |  | const { bump } = useCount(log); bump() | test('later', () => { const { bump, count } = useCount([]); bump(); expect(count.value).toBeGreaterThan(0); })
exposed | a polled matcher |  | const { bump } = useCount(log); bump() | test('later', async () => { const { bump, count } = useCount([]); bump(); await vi.waitFor(() => expect(count.value).toBe(2)); })
exposed | a throw |  | const { bump } = useCount(log); bump() | test('later', () => { const { bump, count } = useCount([]); bump(); if (count.value !== 2) throw new Error('not two'); })
exposed | a test ripr does not list |  | const { bump } = useCount(log); bump() | test.skipIf(process.platform === 'win32')('later', () => { const { bump, count } = useCount([]); bump(); expect(count.value).toBe(2); })
exposed | one in a `test.describe` |  | const { bump } = useCount(log); bump() | test.describe('d', () => { test('one', () => { expect(1).toBe(1); }); test.skipIf(process.env.CI)('later', () => { const { bump, count } = useCount([]); bump(); expect(count.value).toBe(2); }); })
exposed | one beside a listed test |  | const { bump } = useCount(log); bump() | test('one', () => { expect(1).toBe(1); }); test.skipIf(process.env.CI)('later', () => { const { bump, count } = useCount([]); bump(); expect(count.value).toBe(2); })
exposed | a failing one beside a listed test |  | const { bump } = useCount(log); bump() | test('one', () => { expect(1).toBe(1); }); test.fails('later', () => { const { bump, count } = useCount([]); bump(); expect(count.value).toBe(0); })
exposed | an import that only runs its module |  | const { bump } = useCount(log); bump() | import '../src/extra'
exposed | a helper loaded while the test runs |  | const { bump } = useCount(log); bump() | test('later', async () => { const { run } = await import('./help'); expect(run()).toBe(2); })
"#;

const TOGGLE_CASES: &str = r#"
weakly_exposed | read by no test |  | const query = { value: 'false' }; const { toggle } = useSidebar(query); toggle(); expect(query.value).toBe('true') | //
weakly_exposed | read only before the write |  | const query = { value: 'false' }; const state = useSidebar(query); expect(state.sidebar.value).toBe(false); state.toggle(); expect(query.value).toBe('true') | //
exposed | read after the toggle |  | const query = { value: '' }; const { sidebar, toggle } = useSidebar(query); toggle(); query.value = ''; expect(sidebar.value).toBe(true) | //
exposed | read by a second toggle |  | const query = { value: 'false' }; const { toggle } = useSidebar(query); toggle(); toggle(); expect(query.value).toBe('false') | //
"#;

const SETTER_CASES: &str = r#"
weakly_exposed | read by no test |  | const query = { value: 'false' }; const { toggle } = useSidebar(query); toggle(); expect(query.value).toBe('true') | //
weakly_exposed | an auto-imported ref | import { computed, ref } from 'vue' ==> // no import | const query = { value: 'false' }; const { toggle } = useSidebar(query); toggle(); expect(query.value).toBe('true') | //
exposed | written by the test, then read |  | const { sidebar } = useSidebar({ value: '' }); sidebar.value = true; expect(sidebar.value).toBe(true) | //
"#;

const DIALOG_CASES: &str = r#"
weakly_exposed | a function that only overwrites the ref shows nothing |  | open(); close() | //
exposed | a function that reads the ref before it overwrites it | isOpen.value = 'no' ==> if (isOpen.value === 'yes') count.value--; isOpen.value = 'no' | open(); close(); open() | //
"#;

#[test]
fn a_write_to_a_plain_ref_needs_a_later_read() -> Result<(), String> {
    check_table(COUNT, (COUNT_WRITE, ""), count_test, COUNT_CASES)?;
    check_table(COUNT, (COUNT_WRITE, ""), count_test, LATER_TEST_CASES)?;
    check_table(DIALOG, (OPEN_WRITE, ""), dialog_test, DIALOG_CASES)
}

#[test]
fn a_write_through_a_computed_needs_a_later_read() -> Result<(), String> {
    check_table(SIDEBAR, (TOGGLE_WRITE, ""), toggle_test, TOGGLE_CASES)?;
    check_table(SIDEBAR, (SETTER_WRITE, ""), toggle_test, SETTER_CASES)
}

#[test]
fn a_member_used_first_may_read_the_ref_later() -> Result<(), String> {
    check_table(COUNT, (COUNT_WRITE, ""), count_test, SAVE_FIRST_CASES)
}

#[test]
fn the_missing_line_names_the_call_and_the_member_to_read() -> Result<(), String> {
    let toggles = toggle_test(TOGGLES_ONLY);
    let opens = dialog_test("  open()\n");
    // `close` sorts before `open`, and shows nothing.
    for (owner, write, test, name, runner) in [
        (SIDEBAR, TOGGLE_WRITE, toggles, "sidebar", "toggle"),
        (DIALOG, OPEN_WRITE, opens, "isOpen", "open"),
    ] {
        let missing = finding(owner, write, "", &test)?["missing"].to_string();
        let asked = format!("Assert `{name}` after the call to `{runner}`,");
        if !missing.contains(&format!("only writes `{name}`")) || !missing.contains(&asked) {
            return Err(missing);
        }
    }
    Ok(())
}

/// [`check_table`] with the edited line (`old => new`) in front of each case.
fn check_writes(table: &str) -> Result<(), String> {
    for line in table.trim_matches('\n').lines() {
        let (write, case) = line.split_once(" | ").ok_or("no case")?;
        let write = write.replace("\\n", "\n");
        let edit = write.split_once(" => ").ok_or("no edit")?;
        check_table(COUNT, edit, count_test, case)?;
    }
    Ok(())
}

/// A member that reads the ref on one side of the edit alone shows it.
#[test]
fn a_member_that_reads_the_ref_on_one_side_shows_it() -> Result<(), String> {
    check_writes(
        r"
    count.value = 1\n =>     count.value = 0\n | weakly_exposed | a setter that reads it, of a `computed` only read | const bump = () => {\n    const next = 2\n    count.value = next ==> const seen = ref(0)\n  const both = computed({ get: () => seen.value, set: (v: number) => {\n    seen.value = count.value + v\n  } })\n  const bump = () => {\n    count.value = 1 | const { bump } = useCount(log); bump() | //
    count.value = count.value + 1\n =>  | weakly_exposed | a deleted write that reads its own ref | const next = 2\n    count.value = next ==> count.value = count.value + 1 | const { bump } = useCount(log); bump() | //
    count.value = count.value + 1\n =>  | exposed | the same, run twice | const next = 2\n    count.value = next ==> count.value = count.value + 1 | const { bump } = useCount(log); bump(); log.pop(); bump() | //
    count.value = 1\n =>     count.value = 0\n | exposed | a setter that reads it before it writes | const bump = () => {\n    const next = 2\n    count.value = next ==> const seen = ref(0)\n  const both = computed({ get: () => seen.value, set: () => {\n    seen.value = count.value\n    count.value = 1\n  } })\n  const bump = () => {\n    both.value = 1 | const { bump } = useCount(log); bump(); log.pop(); bump() | //
    count.value = 1\n =>     count.value = 0\n | weakly_exposed | a setter that reads it and nothing writes | const bump = () => {\n    const next = 2\n    count.value = next ==> const model = computed({ get: () => count.value, set: (v: number) => {\n    if (v !== count.value) count.value = v\n  } })\n  const bump = () => {\n    count.value = 1 | const { bump } = useCount(log); bump() | //
    count.value = 1\n =>     count.value = +!count.value\n | weakly_exposed | one call | const next = 2\n    count.value = next ==> count.value = 1 | const { bump } = useCount(log); bump() | //
    count.value = 1\n =>     count.value = +!count.value\n | exposed | a second call | const next = 2\n    count.value = next ==> count.value = 1 | const { bump } = useCount(log); bump(); log.pop(); bump() | //
    count.value = +!count.value\n =>     count.value = 1\n | exposed | a second call, the other way | const next = 2\n    count.value = next ==> count.value = +!count.value | const { bump } = useCount(log); bump(); log.pop(); bump() | //",
    )
}

/// The line alone parses as a write; in its file it is part of something else.
#[test]
fn a_line_that_is_part_of_a_larger_form_is_not_a_write_of_its_own() -> Result<(), String> {
    check_writes(
        r"
    count.value = next\n =>     count.value = !next\n | exposed | the head of a conditional | count.value = next ==> count.value = next\n      ? log_.push('yes')\n      : log_.push('no') | const { bump } = useCount(log); bump() | //
    count.value = next\n =>     count.value = !next\n | exposed | the value of an arrow function | () => {\n    const next = 2\n    count.value = next\n    log_.push('bump')\n  } ==> (next: any) =>\n    count.value = next | const { bump } = useCount(log); bump(true) | //
      count.value = next\n =>  | exposed | all of an `if` without braces | count.value = next ==> if (next)\n      count.value = next | const { bump } = useCount(log); bump() | //",
    )
}

/// The edit deletes a reader of the ref beside the write, or sends the write to
/// another ref: a test that read the first one noticed.
#[test]
fn an_edited_write_is_read_in_the_file_it_ran_in() -> Result<(), String> {
    let reader = "    count.value = next\n    log_.push(String(count.value))\n";
    let setter = "  const model = computed({ get: () => 0, set: (value: number) => {\n    count.value = value\n  } })\n  const bump = () => {\n    model.value = 2\n";
    let logged = COUNT.replace(COUNT_WRITE, reader);
    let (head, tail) = COUNT.split_once("  const bump").ok_or("no bump")?;
    let (_, tail) = tail.split_once(COUNT_WRITE).ok_or("no write")?;
    let redirected = format!("{head}  const other = ref(0)\n{setter}{tail}")
        .replace("return { count", "return { other, count")
        .replace("{ ref }", "{ computed, ref }");
    let edited = setter
        .replace("count.value", "other.value")
        .replace("= 2", "= 3");
    let read = "  const { bump, count } = useCount(log)\n  bump()\n  expect(count.value).toBe(2)\n";
    for (owner, from, to, body) in [
        (logged, reader, "", "  useCount(log).bump()\n"),
        (redirected, setter, edited.as_str(), read),
    ] {
        let found = findings(&owner, from, to, &count_test(body), &[])?;
        let text = format!("{found:?}");
        if found.is_empty() || text.contains("only writes") {
            return Err(text);
        }
    }
    Ok(())
}

/// Files beside the related test, a second test's own line, and the verdict.
/// A file named `one` does not use the owner; any other calls it.
const OTHER_TESTS: &str = r#"
weakly_exposed | |
weakly_exposed | src/one.ts | import { one } from '../src/one'
weakly_exposed | src/one.vue | import One from '../src/one.vue'
weakly_exposed | src/one.ts | const one = await vi.importActual<any>('@/one')
weakly_exposed | src/help.ts | import { h } from 'vue/dist/vue'
weakly_exposed | src/help.ts | import { join } from 'node:path'
weakly_exposed | nuxt.config.ts src/components/Panel.vue | const page = '<one-box /><Other />'
weakly_exposed | src/one.ts | import type { One } from '~/types/one'
weakly_exposed | src/one.ts | // Names come from `stores`.
weakly_exposed | src/one.ts | // require('dotenv').config()
weakly_exposed | src/one.ts | const code = "import(\"one\")"
weakly_exposed | src/one.ts | for (const row of [{ path: '../src/one' }]) await import(row.path)
weakly_exposed | package.json src/help.ts | import { bumped } from 'dep'
weakly_exposed | vitest.config.ts src/help.ts |
weakly_exposed | src/pages/one.vue | const pages = import.meta.glob('~/pages/*.vue')
exposed | test/help.ts | import { bumped } from './help'
exposed | src/help.ts | for (const row of [{ path: '../src/help' }]) await import(row.path)
exposed | src/help.ts | for (const row of [{ path: '@/help' }]) await import(row.path)
exposed | src/one.ts | const row = { path: '../src/one' }; row.path = String(process.env.HELP); await import(row.path)
exposed | src/help.ts | const name = '../src/help'; await import(name)
exposed | src/pages/Panel.vue | const pages = import.meta.glob('~/pages/*.vue')
exposed | src/pages/one.vue | const pages = import.meta.glob('./*.vue')
exposed | src/views/users.vue | import { routes } from 'vue-router/auto-routes'
exposed | src/help.ts | import { bumped } from '@/help'
exposed | src/help.ts | import { bumped } from 'src/help'
exposed | src/help.ts | import { bumped } from '@app/help'
exposed | src/helpers/index.ts | import { bumped } from '@helpers'
exposed | src/help.ts | const { bumped } = await vi.importActual<any>('@/help')
exposed | src/Panel.vue | import Panel from '../src/Panel.vue'
exposed | src/Panel.vue | import Panel from '../src/Panel'
exposed | src/Panel.vue | import Panel from '@/Panel.vue'
exposed | | import Panel from '../src/Panel.vue'
exposed | package.json | import Panel from './Panel'
exposed | package.json | import { bumped } from 'lib'
exposed | vite.config.ts src/kit.ts src/help.ts | import { bumped } from '@app/kit'
exposed | package.json vite.config.ts src/help.ts | import { bumped } from 'dep'
exposed | nuxt.config.ts src/components/Panel.vue | const page = "<template lang='pug'>panel"
exposed | nuxt.config.ts src/composables/two.ts | const seen = useTwo()
exposed | test/unlisted.test.ts |
exposed | vitest.setup.ts |
exposed | nuxt.config.ts src/help.ts | const seen = bumped()
exposed | nuxt.config.ts src/components/side/Panel.vue | const page = '<side-panel />'
exposed | nuxt.config.ts src/components/Panel.vue | const page = '<LazyPanel />'
exposed | nuxt.config.ts src/components/user/card/CardPanel.vue | const page = '<UserCardPanel />'
exposed | nuxt.config.ts src/components/Panel.client.vue | const page = '<lazy-panel />'
exposed | nuxt.config.ts src/composables/use-total.ts | const total = useTotal()
exposed | nuxt.config.ts src/plugins/total.ts | const page = '{{ $total }}'
exposed | src/pages/users.vue | import { routes } from 'vue-router/auto-routes'
exposed | src/testSetup.ts |
exposed | vitest.config.bound.ts src/start.ts |
exposed | src/Panel.stories.ts |
exposed | nuxt.config.ts src/layouts/admin.vue | const page = '<NuxtLayout name="admin" />'
exposed | nuxt.config.ts src/plugins/register.ts src/components/Panel.vue | const page = '<FancyCounter />'
exposed | nuxt.config.ts middleware/first-visit.ts src/pages/visit.vue | import '../src/pages/visit.vue'
exposed | vite.config.ts src/help.ts | expect(tally()).toBe(2)
exposed | packages/acme-vitest-preset/package.json packages/acme-vitest-preset/index.ts vite.config.mts src/help.ts | expect(presetTally()).toBe(2)
exposed | src/api.ts src/__mocks__/api.ts | vi.mock('../src/api')
weakly_exposed | src/api.ts src/__mocks__/api.ts | vi.mock('../src/api', async () => ({}))
exposed | src/My Panel.vue | import Panel from '../src/My Panel.vue'
exposed | test/a.spec.js |
"#;

/// Another test file sees the write through code no related test shows.
#[test]
fn a_test_that_reaches_the_owner_through_other_code_keeps_the_credit() -> Result<(), String> {
    let test = count_test("  const { bump } = useCount(log)\n  bump()\n");
    let contents = |path: &str| {
        let up = "../".repeat(path.matches('/').count());
        let call = format!(
            "import {{ useCount }} from './{up}src/m'\nexport const bumped = () => {{\n  const state = useCount([])\n  state.bump()\n  return state.count.value\n}}\n"
        );
        match path.rsplit('/').next() {
            Some("nuxt.config.ts") => "export default defineNuxtConfig({})\n".to_string(),
            Some("package.json") if path.contains("acme-vitest-preset") => {
                r#"{"name":"acme-vitest-preset","type":"module"}"#.to_string()
            }
            Some("package.json") => {
                r#"{"name":"lib","exports":{".":"./lib.js"},"dependencies":{"lib":"*","dep":"*"}}"#
                    .to_string()
            }
            Some("vite.config.mts") => {
                "import preset from 'acme-vitest-preset'\nexport default { ...preset }\n".to_string()
            }
            Some("vite.config.ts") => {
                "import AutoImport from 'unplugin-auto-import/vite'\nexport default { resolve: { alias: { '@app/kit': '/src/help.ts', dep: '/src/help.ts' } }, plugins: [AutoImport({ imports: [{ from: './src/help', imports: [['bumped', 'tally']] }] })] }\n"
                    .to_string()
            }
            Some("vitest.config.ts") => {
                "export default { test: { setupFiles: [\n// don't: aliases\n`${dir}/src/start.ts`,\n],\ncoverage: { exclude: ['src/help.ts'] } } }\n".to_string()
            }
            Some("two.ts") => call.replace("const bumped", "const one = 0, useTwo"),
            Some("vitest.config.bound.ts") => {
                "const files = ['./src/start.ts'];\nexport default { test: { setupFiles: files } }\n".to_string()
            }
            Some("index.ts") if path.contains("acme-vitest-preset") => {
                "export default { plugins: [] }\nimports: [{ from: './src/help', imports: [['bumped', 'presetTally']] }]\n"
                    .to_string()
            }
            Some("register.ts") => {
                "import Panel from '../components/Panel.vue'\nexport default defineNuxtPlugin((nuxtApp) => {\n  nuxtApp.vueApp.component('FancyCounter', Panel)\n})\n".to_string()
            }
            Some("first-visit.ts") => call,
            Some("api.ts") if path.contains("__mocks__") => call,
            Some("api.ts") => "export const api = () => 1\n".to_string(),
            Some("a.spec.js") => {
                format!(
                    "import {{ expect, test }} from 'vitest'\n{call}\n\ntest('other', () => {{\n  expect(bumped()).toBe(2)\n}})\n"
                )
            }
            Some("My Panel.vue") => {
                format!(
                    "<script setup lang=\"ts\">\n{}</script>\n",
                    call.replace("export ", "")
                )
            }
            Some("visit.vue") => {
                "<script setup lang=\"ts\">\ndefinePageMeta({ middleware: 'first-visit' })\n</script>\n".to_string()
            }
            Some("use-total.ts") => call.replace("const bumped =", "default"),
            Some("Panel.stories.ts") => format!("{call}export const One = {{ play: bumped }}\n"),
            Some("kit.ts" | "one.ts") => "export const one = 1\n".to_string(),
            Some("one.vue") => "<template><p>don't</p></template>\n".to_string(),
            Some(name) if name.ends_with(".vue") => {
                format!(
                    "<script setup lang=\"ts\">\n{}</script>\n",
                    call.replace("export ", "")
                )
            }
            _ => call,
        }
    };
    // The related file itself uses a wrapper it does not import.
    let wrapped = format!("{test}\ntest('more', () => {{\n  expect(useCounter()).toBe(2)\n}})\n");
    let more = ["nuxt.config.ts", "src/help.ts"]
        .map(|path| (path, contents(path).replace("bumped", "useCounter")));
    let more = more.each_ref().map(|(path, text)| (*path, text.as_str()));
    let found = findings(COUNT, COUNT_WRITE, "", &wrapped, &more)?;
    if found.is_empty() || format!("{found:?}").contains("only writes") {
        return Err(format!("a wrapper in the related file: {found:?}"));
    }
    let mut wrong = Vec::new();
    for case in OTHER_TESTS.trim().lines() {
        let columns: Vec<&str> = case.split('|').map(str::trim).collect();
        let [class, files, line] = columns.as_slice() else {
            return Err(format!("three columns: {case}"));
        };
        let mut more: Vec<(&str, String)> = files
            .split_whitespace()
            .map(|path| (path, contents(path)))
            .collect();
        more.push((
            "test/n.test.ts",
            format!("import {{ expect, test, vi }} from 'vitest'\n{line}\n\ntest('other', () => {{\n  expect(1).toBe(1)\n}})\n"),
        ));
        let more: Vec<_> = more
            .iter()
            .map(|(path, text)| (*path, text.as_str()))
            .collect();
        match findings(COUNT, COUNT_WRITE, "", &test, &more)?.as_slice() {
            [finding] if finding["classification"] == *class => {}
            found => wrong.push(format!("{case}: {found:?}")),
        }
    }
    wrong.is_empty().then_some(()).ok_or(wrong.join("\n"))
}

/// The advice names a call that always runs the write, and a member whose
/// value shows it.
#[test]
fn the_advice_names_no_member_that_answers_nothing() -> Result<(), String> {
    let owner = |more: &str, keys: &str| {
        format!(
            "import {{ ref }} from 'vue'\n\nexport function useCount(log: string[]) {{\n  const count = ref(0)\n  const other = ref(1)\n  function open() {{\n    count.value = 2\n    log.push('open')\n  }}\n  function close() {{\n    count.value = 0\n  }}\n{more}  return {{ other, {keys} }}\n}}\n"
        )
    };
    let write = "    count.value = 2\n";
    let test = "import { expect, test } from 'vitest'\nimport { useCount } from '../src/m'\n\ntest('starts', () => {\n  expect(useCount([]).other.value).toBe(1)\n})\n\ntest('logs', () => {\n  const log: string[] = []\n  const { open } = useCount(log)\n  open()\n  expect(log.length).toBe(1)\n})\n";
    let state = "  function state() {\n    return count.value\n  }\n";
    let missing = |owner: &str| -> Result<String, String> {
        Ok(finding(owner, write, "", test)?["missing"].to_string())
    };
    // `dismiss` only overwrites the ref through `close`; `apply` may skip `open`.
    let named = missing(&owner(
        &format!(
            "  function dismiss() {{\n    close()\n  }}\n  function apply(on: boolean) {{\n    if (on) open()\n  }}\n{state}"
        ),
        "apply, close, dismiss, open, state",
    ))?;
    if !named.contains("Assert `state` after the call to `open`,") {
        return Err(named);
    }
    let silent = missing(&owner(
        "  function dismiss() {\n    close()\n  }\n",
        "close, dismiss, open",
    ))?;
    if silent.contains("after the call to") {
        return Err(silent);
    }
    Ok(())
}

/// Without the write its value is not read either, and that can show.
#[test]
fn a_write_whose_value_may_throw_or_run_code_keeps_the_credit() -> Result<(), String> {
    check_writes(
        r"
      count.value = next.user.id\n =>  | exposed | a member of a value that may lack it | count.value = next ==> try {\n      count.value = next.user.id\n    } catch {\n      log_.push('bad')\n    } | const { bump } = useCount(log); bump() | //
    count.value = size.value\n =>  | exposed | a computed that runs code | const bump = () => {\n    const next = 2\n    count.value = next ==> const size = computed(() => log_.push('size'))\n  const bump = () => {\n    count.value = size.value | const { bump } = useCount(log); bump() | //
    count.value = +next\n =>  | exposed | a value whose conversion runs code | const next = 2\n    count.value = next ==> const next: any = { valueOf: () => log_.push('v') }\n    count.value = +next | const { bump } = useCount(log); bump() | //
    count.value = next\n =>  | exposed | a function that ran itself before the write | const next = 2 ==> const next = 2\n    if (log_.length > 9) bump()\n    log_.push(String(count.value)) | const { bump } = useCount(log); bump() | //
    count.value = size.value + 1\n =>  | weakly_exposed | a value read from another ref | const bump = () => {\n    const next = 2\n    count.value = next ==> const size = ref<number>(1)\n  const bump = () => {\n    count.value = size.value + 1 | const { bump } = useCount(log); bump() | //",
    )
}

/// `model` names `draft` only in its setter, and `reset` answers its own
/// value: a test that asserts either passes on both versions.
#[test]
fn the_advice_names_a_member_that_holds_the_written_value() -> Result<(), String> {
    let owner = "import { computed, ref } from 'vue'\n\nexport function useDraft(query: { value: boolean }, log: string[]) {\n  const draft = ref(false)\n  const model = computed({\n    get: () => query.value,\n    set: (v: boolean) => {\n      draft.value = v\n    },\n  })\n  function toggle() {\n    model.value = true\n    log.push('t')\n  }\n  function reset() {\n    draft.value = false\n    return draft.value\n  }\n  function shown() {\n    return draft.value\n  }\n  return { model, toggle, reset, shown }\n}\n";
    let test = "import { expect, test } from 'vitest'\nimport { useDraft } from '../src/m'\n\ntest('model', () => {\n  expect(useDraft({ value: true }, []).model.value).toBe(true)\n})\n\ntest('logs', () => {\n  const log: string[] = []\n  const { toggle } = useDraft({ value: false }, log)\n  toggle()\n  expect(log.length).toBe(1)\n})\n";
    for (from, to) in [
        ("      draft.value = v\n", "      draft.value = !v\n"),
        ("    model.value = true\n", "    model.value = false\n"),
    ] {
        let missing = finding(owner, from, to, test)?["missing"].to_string();
        if !missing.contains("Assert `shown` after the call to `toggle`,") {
            return Err(missing);
        }
    }
    Ok(())
}

/// #22351: a static method is read like a function.
const STATIC_METHOD: (&str, &str) = ("export class def {\n  static code() {\n", "  }\n}\n");
const PATCHED_METHOD: &str = "const patch = (holder: any) => { const code = holder.code; holder.code = () => { const s = code(); s.toggle(); return s } }\nexport class def {\n  static kept = patch(this)\n  static code() {\n";
const METHOD_BODY: &str = "    const drawer = ref(false)\n    const n = ref(0)\n    function toggle() {\n      \
     n.value++\n      drawer.value = false\n    }\n    return { drawer, n, toggle }\n";

fn class_of_method(owner: (&str, &str), more: &str, body: &str) -> Result<String, String> {
    let source = format!(
        "import {{ ref }} from 'vue'\n{}{METHOD_BODY}{}{more}",
        owner.0, owner.1
    );
    let test = format!(
        "import {{ expect, test }} from 'vitest'\nimport {{ def }} from '../src/m'\n{body}\n"
    );
    let found = finding(
        &source,
        "      drawer.value = false\n",
        "      drawer.value = !drawer.value\n",
        &test,
    )?;
    found["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {found}"))
}

#[test]
fn a_write_in_a_static_method_needs_a_later_read() -> Result<(), String> {
    let counts =
        "test('t', () => { const s = def.code(); s.toggle(); expect(s.n.value).toBe(1) })\n";
    let starts = "test('u', () => { expect(def.code().drawer.value).toBe(false) })\n";
    let later = "test('v', () => { const s = def.code(); s.toggle(); expect(s.drawer.value).toBe(true) })\n";
    let handed = "const later = (d: typeof def) => { const s = d.code(); s.toggle(); return s.drawer.value };\ntest('w', () => { expect(later(def)).toBe(true) })\n";
    let twice = "test('x', () => { const s = def.code(); s.toggle(); s.toggle(); expect(s.n.value).toBe(2) })\n";
    let both = format!("{counts}{starts}");
    for (name, more, body, expected) in [
        ("no later read", "", both.as_str(), "weakly_exposed"),
        ("a later read", "", &format!("{both}{later}"), "exposed"),
        (
            "a second call that reads it",
            "",
            &format!("{both}{twice}"),
            "exposed",
        ),
        (
            "a helper takes the class",
            "",
            &format!("{both}{handed}"),
            "exposed",
        ),
        (
            "the file replaces the method",
            "const code = def.code\ndef.code = () => code()\n",
            &both,
            "exposed",
        ),
        (
            "a static field may replace the method",
            "",
            &both,
            "exposed",
        ),
    ] {
        let owner = match name {
            "a static field may replace the method" => (PATCHED_METHOD, STATIC_METHOD.1),
            _ => STATIC_METHOD,
        };
        let found = class_of_method(owner, more, body)?;
        assert_eq!(found, expected, "{name}");
    }
    Ok(())
}

/// The wrapper runs `toggle` before it returns, so the last test sees the edit.
#[test]
fn a_wrapper_with_the_same_method_is_not_the_class() -> Result<(), String> {
    let source = format!(
        "import {{ ref }} from 'vue'\n{}{METHOD_BODY}{}",
        STATIC_METHOD.0, STATIC_METHOD.1
    );
    let wrapper = "import { def as real } from './m'\nexport const def = { code() { const s = real.code(); s.toggle(); return s } }\n";
    let test = "import { expect, test } from 'vitest'\nimport { def } from '../src/wrap'\nimport { def as real } from '../src/m'\ntest('t', () => { const s = real.code(); s.toggle(); expect(s.n.value).toBe(1) })\ntest('u', () => { expect(real.code().drawer.value).toBe(false) })\ntest('x', () => { expect(def.code().drawer.value).toBe(false) })\n";
    let found = findings(
        &source,
        "      drawer.value = false\n",
        "      drawer.value = !drawer.value\n",
        test,
        &[("src/wrap.ts", wrapper)],
    )?;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["classification"], "exposed");
    Ok(())
}

/// A returned closure's own value is judged by the tests that call the method
/// by name, and another test may reach it as `this.code()` or through a helper.
#[test]
fn a_static_method_reached_another_way_keeps_the_credit() -> Result<(), String> {
    let source = "export class def {\n  static again() {\n    return this.code()\n  }\n  static code() {\n    const n = 5\n    let seen = 0\n    const peek = () => {\n      seen = 1\n      return seen\n    }\n    return { n, peek }\n  }\n}\n";
    let head = "import { expect, test } from 'vitest'\nimport { def } from '../src/m'\n";
    let direct = "test('n', () => { expect(def.code().n).toBe(5) })\n";
    let helper = "import { def } from './m'\nexport const made = () => def.code()\n";
    for reach in [
        "test('s', () => { expect(def.again().peek()).toBe(1) })\n",
        "import { made } from '../src/help'\ntest('s', () => { expect(made().peek()).toBe(1) })\n",
    ] {
        let test = format!("{head}{direct}{reach}");
        let more = [("src/help.ts", helper)];
        let (from, to) = ("      seen = 1\n", "      seen = 2\n");
        let found = findings(source, from, to, &test, &more)?;
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0]["classification"], "exposed", "{reach}");
    }
    Ok(())
}

/// Each of these puts a wrapper that runs `toggle` in the method's place, so
/// the test of the starting value sees the edit: no advice to read the ref.
#[test]
fn a_static_method_that_other_code_replaces_keeps_the_credit() -> Result<(), String> {
    let install = "static install() { const code = (this as any).code; (this as any).code = () => { const s = code(); s.toggle(); return s }; return this }";
    let named = "import { ref } from 'vue'\n";
    let (class, end) = STATIC_METHOD;
    let test = "import { expect, test } from 'vitest'\nimport { def } from '../src/m'\ntest('t', () => { const s = def.code(); s.toggle(); expect(s.n.value).toBe(2) })\ntest('u', () => { expect(def.code().drawer.value).toBe(false) })\n";
    let patch = "import { def } from './m'\nexport function install() { const code = def.code; Object.assign(def, { code: () => { const s = code(); s.toggle(); return s } }) }\n";
    let own = class.replace("static code", &format!("{install}\n  static code"));
    let derived = class.replace(
        "class def {",
        "class def extends Base {\n  static kept = super.install()",
    );
    for (name, source, more) in [
        (
            "its own default export",
            format!("{named}{own}{METHOD_BODY}{end}export default def.install()\n"),
            vec![],
        ),
        (
            "a field that calls `super`",
            format!("{named}class Base {{ {install} }}\n{derived}{METHOD_BODY}{end}"),
            vec![],
        ),
        (
            "a module it loads",
            format!(
                "{named}import {{ install }} from './patch'\n{class}{METHOD_BODY}{end}install()\n"
            ),
            vec![("src/patch.ts", patch)],
        ),
        (
            "a mock of a module it loads",
            format!("{named}import './patch'\n{class}{METHOD_BODY}{end}"),
            vec![
                ("src/patch.ts", "export const patch = 1\n"),
                ("src/__mocks__/patch.ts", patch),
            ],
        ),
        (
            "a setup file",
            format!("{named}{class}{METHOD_BODY}{end}"),
            vec![(
                "vitest.config.ts",
                "export default { test: { setupFiles: ['./src/m.ts'] } }\n",
            )],
        ),
        (
            "control",
            format!("{named}{class}{METHOD_BODY}{end}"),
            vec![("nuxt.config.ts", "export default defineNuxtConfig({})\n")],
        ),
        (
            "control",
            format!("{named}import './other'\n{class}{METHOD_BODY}{end}export default def\n"),
            vec![(
                "src/other.ts",
                "export const other = Object.assign({}, { code: 1 })\nother.code = 2\n",
            )],
        ),
    ] {
        let (from, to) = (
            "      drawer.value = false\n",
            "      drawer.value = !drawer.value\n",
        );
        let found = findings(&source, from, to, test, &more)?;
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        let expected = match name {
            "control" => "weakly_exposed",
            // Rule 29 of RIPR-SPEC-0243: no test calls the replaced method.
            "a module it loads" => "no_static_path",
            _ => "exposed",
        };
        assert_eq!(found[0]["classification"], expected, "{name}");
    }
    Ok(())
}

/// The old file wrapped the method, so its tests ran the write unseen. The
/// edit may also give the class another name.
#[test]
fn a_wrapper_the_edit_removes_keeps_the_credit() -> Result<(), String> {
    let (class, end) = STATIC_METHOD;
    let (head, tail) = METHOD_BODY.split_once("      drawer").ok_or("no write")?;
    let (_, tail) = tail.split_once('\n').ok_or("no line end")?;
    let to = format!("{class}{head}      drawer.value = false\n{tail}{end}");
    let test = "import { expect, test } from 'vitest'\nimport { def } from '../src/m'\ntest('t', () => { const s = def.code(); s.toggle(); expect(s.n.value).toBe(2) })\ntest('u', () => { expect(def.code().drawer.value).toBe(true) })\n";
    for old in ["def", "Other", "defOld"] {
        let class = class.replace("class def", &format!("class {old}"));
        let wrapper = format!(
            "const code = {old}.code\n{old}.code = () => {{ const s = code(); s.toggle(); return s }}\n"
        );
        let from = format!("{class}{head}      drawer.value = true\n{tail}{end}{wrapper}");
        let source = format!("import {{ ref }} from 'vue'\n{from}");
        let found = findings(&source, &from, &to, test, &[])?;
        let text = format!("{old}: {found:?}");
        if found.is_empty() || text.contains("only writes") {
            return Err(text);
        }
    }
    Ok(())
}

/// The path and the text of each file beside the first test file.
type Files<'a> = &'a [(&'a str, &'a str)];

/// Two files of one name but for the ending are both read, on every run.
#[test]
fn files_that_share_a_name_are_all_read() -> Result<(), String> {
    const SEES: &str = "import { expect, test } from 'vitest'\nimport { bumped } from '../src/help'\ntest('sees', () => {\n  expect(bumped()).toBe(2)\n})\n";
    const OTHER: &str =
        "import { expect, test } from 'vitest'\ntest('other', () => {\n  expect(1).toBe(1)\n})\n";
    const HELP: &str = "import { useCount } from './m'\nexport const bumped = () => {\n  const state = useCount([])\n  state.bump()\n  return state.count.value\n}\n";
    const PLAIN: &str = "export const bumped = () => 2\n";
    let test = count_test("  const { bump } = useCount(log)\n  bump()\n");
    let table: [(&str, &str, Files); 5] = [
        (
            "weakly_exposed",
            "neither test file loads it",
            &[("test/a.test.js", OTHER), ("test/a.test.ts", OTHER)],
        ),
        (
            "exposed",
            "the .js test",
            &[
                ("test/a.test.js", SEES),
                ("test/a.test.ts", OTHER),
                ("src/help.ts", HELP),
            ],
        ),
        (
            "exposed",
            "the .ts test",
            &[
                ("test/a.test.js", OTHER),
                ("test/a.test.ts", SEES),
                ("src/help.ts", HELP),
            ],
        ),
        (
            "exposed",
            "the .ts helper",
            &[
                ("test/a.test.ts", SEES),
                ("src/help.js", PLAIN),
                ("src/help.ts", HELP),
            ],
        ),
        (
            "exposed",
            "the .js helper",
            &[
                ("test/a.test.ts", SEES),
                ("src/help.js", HELP),
                ("src/help.ts", PLAIN),
            ],
        ),
    ];
    let mut wrong = Vec::new();
    for (class, case, more) in table {
        // A pick by hash order changed from run to run.
        for _ in 0..4 {
            match findings(COUNT, COUNT_WRITE, "", &test, more)?.as_slice() {
                [finding] if finding["classification"] == class => {}
                found => wrong.push(format!("{case}: {found:?}")),
            }
        }
    }
    wrong.is_empty().then_some(()).ok_or(wrong.join("\n"))
}
