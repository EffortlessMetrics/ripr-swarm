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
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A whole-file unified diff of one contiguous edit in `src/m.ts`.
fn diff(old: &str, new: &str) -> Result<String, String> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    if old_lines == new_lines {
        return Err("the seeded change must differ".to_string());
    }
    let before = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(a, b)| a == b)
        .count();
    let after = old_lines[before..]
        .iter()
        .rev()
        .zip(new_lines[before..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{} +1,{} @@\n",
        old_lines.len(),
        new_lines.len()
    );
    let rows = [
        (' ', &old_lines[..before]),
        ('-', &old_lines[before..old_lines.len() - after]),
        ('+', &new_lines[before..new_lines.len() - after]),
        (' ', &old_lines[old_lines.len() - after..]),
    ];
    for (mark, lines) in rows {
        for line in lines {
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
        "ripr-ts-returned-member-{}-{}",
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
    write_file(root, "change.diff", &diff(owner, &new)?)?;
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

/// One row: what it shows, the owner, the edit, and the test file.
struct Row<'a> {
    name: &'a str,
    owner: String,
    from: &'a str,
    to: &'a str,
    test: String,
}

fn check(rows: &[Row<'_>], class: &str) -> Result<(), String> {
    let mut wrong = Vec::new();
    for row in rows {
        let finding = finding(&row.owner, row.from, row.to, &row.test)
            .map_err(|error| format!("{}: {error}", row.name))?;
        // Fixture construction: a related test with an exact assertion is
        // what makes the ladder credit each of these rows.
        if finding["related_tests"][0]["oracle_strength"] != "strong" {
            return Err(format!("{}: no exact assertion: {finding}", row.name));
        }
        if finding["classification"] != class {
            wrong.push(format!(
                "{}: {} {}",
                row.name, finding["classification"], finding["missing"]
            ));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("expected {class}:\n{}", wrong.join("\n")))
    }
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
const COUNT_EDIT: &str = "";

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

fn sidebar_test(body: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest'\nimport {{ useSidebar }} from '../src/m'\n\ntest('reads the query', () => {{\n  expect(useSidebar({{ value: 'true' }}).sidebar.value).toBe(true)\n}})\n\n{body}"
    )
}

fn toggle_test(body: &str) -> String {
    sidebar_test(&format!("test('toggles', () => {{\n{body}}})\n"))
}

fn count_test(body: &str) -> String {
    format!(
        "import {{ expect, test, vi, waitFor }} from 'vitest'\nimport {{ watch }} from 'vue'\nimport {{ useCount }} from '../src/m'\n\ntest('starts at zero', () => {{\n  expect(useCount([]).count.value).toBe(0)\n}})\n\ntest('logs', () => {{\n  const log: string[] = []\n{body}  expect(log.length).toBe(1)\n}})\n"
    )
}

fn row<'a>(name: &'a str, owner: &str, from: &'a str, to: &'a str, test: String) -> Row<'a> {
    Row {
        name,
        owner: owner.to_string(),
        from,
        to,
        test,
    }
}

const TOGGLES_ONLY: &str = "  const query = { value: 'false' }\n  const { toggle } = useSidebar(query)\n  toggle()\n  expect(query.value).toBe('true')\n";

#[test]
fn a_write_no_test_reads_afterwards_is_not_observed() -> Result<(), String> {
    check(
        &[
            row(
                "through the setter, deleted",
                SIDEBAR,
                SETTER_WRITE,
                "",
                toggle_test(TOGGLES_ONLY),
            ),
            row(
                "through the computed, deleted",
                SIDEBAR,
                TOGGLE_WRITE,
                "",
                toggle_test(TOGGLES_ONLY),
            ),
            row(
                "read only before the write",
                SIDEBAR,
                TOGGLE_WRITE,
                "    sidebar.value = !value\n",
                toggle_test(
                    "  const query = { value: 'false' }\n  const state = useSidebar(query)\n  expect(state.sidebar.value).toBe(false)\n  state.toggle()\n  expect(query.value).toBe('true')\n",
                ),
            ),
            row(
                "an auto-imported ref",
                &SIDEBAR.replace("import { computed, ref } from 'vue'\n\n", ""),
                SETTER_WRITE,
                "",
                toggle_test(TOGGLES_ONLY),
            ),
            row(
                "a deleted write to a plain ref",
                COUNT,
                COUNT_WRITE,
                COUNT_EDIT,
                count_test(
                    "  const { count, bump } = useCount(log)\n  expect(count.value).toBe(0)\n  bump()\n",
                ),
            ),
            row(
                "a function that only overwrites the ref shows nothing",
                DIALOG,
                OPEN_WRITE,
                "",
                dialog_test("  open()\n  close()\n"),
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_test_that_may_read_the_ref_afterwards_keeps_its_credit() -> Result<(), String> {
    let count = |name: &'static str, body: &str| {
        row(name, COUNT, COUNT_WRITE, COUNT_EDIT, count_test(body))
    };
    let owner = |name: &'static str, from: &str, to: &str| {
        row(
            name,
            &COUNT.replace(from, to),
            COUNT_WRITE,
            COUNT_EDIT,
            count_test("  const { bump } = useCount(log)\n  bump()\n"),
        )
    };
    check(
        &[
            row(
                "read after the toggle",
                SIDEBAR,
                TOGGLE_WRITE,
                "",
                toggle_test(
                    "  const query = { value: '' }\n  const { sidebar, toggle } = useSidebar(query)\n  toggle()\n  query.value = ''\n  expect(sidebar.value).toBe(true)\n",
                ),
            ),
            row(
                "read by a second toggle",
                SIDEBAR,
                TOGGLE_WRITE,
                "",
                toggle_test(
                    "  const query = { value: 'false' }\n  const { toggle } = useSidebar(query)\n  toggle()\n  toggle()\n  expect(query.value).toBe('false')\n",
                ),
            ),
            row(
                "written by the test, then read",
                SIDEBAR,
                SETTER_WRITE,
                "",
                toggle_test(
                    "  const { sidebar } = useSidebar({ value: '' })\n  sidebar.value = true\n  expect(sidebar.value).toBe(true)\n",
                ),
            ),
            row(
                "a function that reads the ref before it overwrites it",
                &DIALOG.replace(
                    "    isOpen.value = 'no'\n",
                    "    if (isOpen.value === 'yes') count.value--\n    isOpen.value = 'no'\n",
                ),
                OPEN_WRITE,
                "",
                dialog_test("  open()\n  close()\n  open()\n"),
            ),
            count(
                "read after the call",
                "  const { count, bump } = useCount(log)\n  bump()\n  expect(count.value).toBe(2)\n",
            ),
            count(
                "read through the result",
                "  const state = useCount(log)\n  state.bump()\n  expect(state.count.value).toBe(2)\n",
            ),
            count(
                "the ref itself is handed on",
                "  const { count, bump } = useCount(log)\n  const seen = count\n  bump()\n  expect(seen.value).toBe(2)\n",
            ),
            count(
                "a watcher",
                "  const { count, bump } = useCount(log)\n  watch(() => count.value, vi.fn(), { flush: 'sync' })\n  bump()\n",
            ),
            count(
                "a read in a callback",
                "  const { count, bump } = useCount(log)\n  const read = () => count.value\n  bump()\n  expect(read()).toBe(2)\n",
            ),
            count(
                "a loop",
                "  const { count, bump } = useCount(log)\n  for (const total of [0, 2]) {\n    expect(count.value).toBe(total)\n    if (total === 0) bump()\n  }\n",
            ),
            owner(
                "the closure reads the ref later",
                "log_.push('bump')",
                "log_.push(String(count.value))",
            ),
            owner(
                "an owner watcher",
                "  return { count",
                "  watch(count, () => log_.push('seen'))\n  return { count",
            ),
            owner(
                "a ref made from a value the caller holds",
                "ref(0)",
                "ref(log as any)",
            ),
            owner(
                "the ref is handed on",
                "  return { count",
                "  log_.concat(count as any)\n  return { count",
            ),
            row(
                "a helper runs the owner",
                COUNT,
                COUNT_WRITE,
                COUNT_EDIT,
                format!(
                    "{}\nfunction total() {{\n  const state = useCount([])\n  state.bump()\n  return state.count.value\n}}\n\ntest('counts', () => {{\n  expect(total()).toBe(2)\n}})\n",
                    count_test("  const { bump } = useCount(log)\n  bump()\n")
                ),
            ),
        ],
        "exposed",
    )
}

#[test]
fn the_missing_line_names_the_call_and_the_member_to_read() -> Result<(), String> {
    for (owner, write, test, parts) in [
        (
            SIDEBAR,
            TOGGLE_WRITE,
            toggle_test(TOGGLES_ONLY),
            [
                "only writes `sidebar`",
                "Assert `sidebar` after the call to `toggle`,",
            ],
        ),
        // `close` sorts first, and shows nothing.
        (
            DIALOG,
            OPEN_WRITE,
            dialog_test("  open()\n"),
            [
                "only writes `isOpen`. No",
                "Assert `isOpen` after the call to `open`,",
            ],
        ),
    ] {
        let missing = finding(owner, write, "", &test)?["missing"].to_string();
        for part in parts {
            if !missing.contains(part) {
                return Err(format!("missing `{part}`: {missing}"));
            }
        }
    }
    Ok(())
}

/// `useCount` with one more returned member, and a test that uses it before
/// the write.
fn early(name: &'static str, member: &str, key: &str, body: &str) -> Row<'static> {
    row(
        name,
        &COUNT.replace(
            "  return { count, bump }",
            &format!("{member}  return {{ count, bump, {key} }}"),
        ),
        COUNT_WRITE,
        COUNT_EDIT,
        count_test(body).replace("test('logs', () =>", "test('logs', async () =>"),
    )
}

const SAVE_FIRST: &str =
    "  const { bump, save } = useCount(log)\n  const done = save()\n  bump()\n  await done\n";

/// The test uses `save` before the write, and `save` reads the ref once the
/// write has run. The async test could see the deletion through `done`.
#[test]
fn a_member_used_first_may_read_the_ref_later() -> Result<(), String> {
    check(
        &[
            early(
                "an async function",
                "  async function save() {\n    await null\n    log_.push(String(count.value))\n  }\n",
                "save",
                SAVE_FIRST,
            ),
            early(
                "a timer",
                "  function save() {\n    setTimeout(() => log_.push(String(count.value)), 10)\n  }\n",
                "save",
                SAVE_FIRST,
            ),
            early(
                "a function that calls one with a timer",
                "  function later() {\n    setTimeout(() => log_.push(String(count.value)), 10)\n  }\n  function save() {\n    later()\n  }\n",
                "save",
                SAVE_FIRST,
            ),
            early(
                "a returned closure",
                "  function save() {\n    return () => count.value\n  }\n",
                "save",
                SAVE_FIRST,
            ),
            early(
                "an object with a live getter",
                "  function save() {\n    return { get n() { return count.value } }\n  }\n",
                "save",
                SAVE_FIRST,
            ),
        ],
        "exposed",
    )?;
    check(
        &[early(
            "a function that reads the ref at once",
            "  function save() {\n    log_.push(String(count.value))\n  }\n",
            "save",
            SAVE_FIRST,
        )],
        "weakly_exposed",
    )
}

/// The line alone parses as a write; in its file it is part of something else.
#[test]
fn a_line_that_is_part_of_a_larger_form_is_not_a_write_of_its_own() -> Result<(), String> {
    let bump = |body: &str| {
        COUNT.replace(
            "  const bump = () => {\n    const next = 2\n    count.value = next\n    log_.push('bump')\n  }\n",
            body,
        )
    };
    let called = || count_test("  const { bump } = useCount(log)\n  bump(true)\n");
    check(
        &[
            row(
                "the head of a conditional",
                &bump(
                    "  const bump = (on: boolean) => {\n    count.value = on\n      ? log_.push('yes')\n      : log_.push('no', 'no')\n  }\n",
                ),
                "    count.value = on\n",
                "    count.value = !on\n",
                called(),
            ),
            row(
                "the value of an arrow function",
                &bump("  const bump = (on: any) =>\n    count.value = on\n"),
                "    count.value = on\n",
                "    count.value = !on\n",
                called(),
            ),
            row(
                "all of an `if` without braces",
                &bump(
                    "  const bump = (on: boolean) => {\n    if (on)\n      count.value = 2\n    log_.push('bump')\n  }\n",
                ),
                "      count.value = 2\n",
                "",
                called(),
            ),
        ],
        "exposed",
    )
}

/// The edit deletes a reader of the ref beside the write.
#[test]
fn a_deleted_write_is_read_in_the_file_it_ran_in() -> Result<(), String> {
    let owner = COUNT.replace(
        COUNT_WRITE,
        "    count.value = next\n    log_.push(String(count.value))\n",
    );
    let write = "    count.value = next\n    log_.push(String(count.value))\n";
    let test = count_test("  const { bump } = useCount(log)\n  bump()\n");
    let found = findings(&owner, write, "", &test, &[])?;
    let text = format!("{found:?}");
    if found.is_empty() || text.contains("only writes") {
        return Err(text);
    }
    Ok(())
}

/// Another test file sees the write through code no related test shows.
#[test]
fn a_test_that_reaches_the_owner_through_other_code_keeps_the_credit() -> Result<(), String> {
    let test = count_test("  const { bump } = useCount(log)\n  bump()\n");
    let class = |more: &[(&str, &str)]| -> Result<String, String> {
        match findings(COUNT, COUNT_WRITE, COUNT_EDIT, &test, more)?.as_slice() {
            [finding] => Ok(finding["classification"].to_string()),
            found => Err(format!("expected one finding: {found:?}")),
        }
    };
    let helper = "import { useCount } from '../src/m'\nexport const bumped = () => {\n  const state = useCount([])\n  state.bump()\n  return state.count.value\n}\n";
    let helper_in_src = "import { useCount } from './m'\nexport const bumped = () => {\n  const state = useCount([])\n  state.bump()\n  return state.count.value\n}\n";
    let helper_in_folder = "import { useCount } from '../m'\nexport const bumped = () => {\n  const state = useCount([])\n  state.bump()\n  return state.count.value\n}\n";
    let other = |import: &str, body: &str| {
        format!(
            "import {{ expect, test }} from 'vitest'\n{import}\n\ntest('other', () => {{\n  {body}\n}})\n"
        )
    };
    let through = other(
        "import { bumped } from './help'",
        "expect(bumped()).toBe(2)",
    );
    let mounted = other(
        "import Panel from '../src/Panel.vue'",
        "expect(Panel).toBeDefined()",
    );
    let through_at = other(
        "import { bumped } from '@/help'",
        "expect(bumped()).toBe(2)",
    );
    let through_src = other(
        "import { bumped } from 'src/help'",
        "expect(bumped()).toBe(2)",
    );
    let through_app = other(
        "import { bumped } from '@app/help'",
        "expect(bumped()).toBe(2)",
    );
    let through_folder = other(
        "import { bumped } from '@helpers'",
        "expect(bumped()).toBe(2)",
    );
    let bare_panel = other(
        "import Panel from '../src/Panel'",
        "expect(Panel).toBeDefined()",
    );
    let auto = "import { expect, test } from 'vitest'\n\ntest('other', () => {\n  expect(bumped()).toBe(2)\n})\n";
    let auto_config = "import AutoImport from 'unplugin-auto-import/vite'\nexport default { plugins: [AutoImport({ dirs: ['src'] })] }\n";
    let package = other(
        "import { h } from 'vue/dist/vue'\nimport { join } from 'node:path'",
        "expect([h, join]).toHaveLength(2)",
    );
    let skipped = "import { expect, test } from 'vitest'\nimport { useCount } from '../src/m'\n\ntest.skipIf(process.platform === 'win32')('later', () => {\n  const { bump, count } = useCount([])\n  bump()\n  expect(count.value).toBe(2)\n})\n";
    let unrelated = other("import { one } from '../src/one'", "expect(one).toBe(1)");
    for (name, more, expected) in [
        ("no other test", vec![], "\"weakly_exposed\""),
        (
            "a helper",
            vec![("test/help.ts", helper), ("test/n.test.ts", &through)],
            "\"exposed\"",
        ),
        (
            "a helper imported as `@/help`",
            vec![
                ("src/help.ts", helper_in_src),
                ("test/n.test.ts", &through_at),
            ],
            "\"exposed\"",
        ),
        (
            "a helper imported as `src/help`",
            vec![
                ("src/help.ts", helper_in_src),
                ("test/n.test.ts", &through_src),
            ],
            "\"exposed\"",
        ),
        (
            "a helper imported as `@app/help`",
            vec![
                ("src/help.ts", helper_in_src),
                ("test/n.test.ts", &through_app),
            ],
            "\"exposed\"",
        ),
        (
            "a folder behind an alias",
            vec![
                ("src/helpers/index.ts", helper_in_folder),
                ("test/n.test.ts", &through_folder),
            ],
            "\"exposed\"",
        ),
        (
            "a component file without its extension",
            vec![("test/n.test.ts", bare_panel.as_str())],
            "\"exposed\"",
        ),
        (
            "a helper the project imports by itself",
            vec![
                ("vite.config.ts", auto_config),
                ("src/help.ts", helper_in_src),
                ("test/n.test.ts", auto),
            ],
            "\"exposed\"",
        ),
        (
            "a test of a package",
            vec![("src/help.ts", helper_in_src), ("test/n.test.ts", &package)],
            "\"weakly_exposed\"",
        ),
        (
            "a file whose only test ripr does not list",
            vec![("test/s.test.ts", skipped)],
            "\"exposed\"",
        ),
        (
            "a component file",
            vec![("test/c.test.ts", mounted.as_str())],
            "\"exposed\"",
        ),
        (
            "a test of something else",
            vec![
                ("src/one.ts", "export const one = 1\n"),
                ("test/o.test.ts", &unrelated),
            ],
            "\"weakly_exposed\"",
        ),
    ] {
        let found = class(&more)?;
        if found != expected {
            return Err(format!("{name}: {found}"));
        }
    }
    Ok(())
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

/// Every test of a related file counts, whatever it asserts with.
#[test]
fn any_later_use_of_the_ref_keeps_the_credit() -> Result<(), String> {
    let later = |name: &'static str, check: &str| {
        let more = format!(
            "\ntest('later', async () => {{\n  const {{ bump, count }} = useCount([])\n  bump()\n  {check}\n}})\n"
        );
        row(
            name,
            COUNT,
            COUNT_WRITE,
            COUNT_EDIT,
            count_test("  const { bump } = useCount(log)\n  bump()\n") + &more,
        )
    };
    check(
        &[
            later("a loose matcher", "expect(count.value).toBeGreaterThan(0)"),
            later(
                "a polled matcher",
                "await vi.waitFor(() => expect(count.value).toBe(2))",
            ),
            later(
                "a throw",
                "if (count.value !== 2) throw new Error('not two')",
            ),
            row(
                "a test ripr does not list",
                COUNT,
                COUNT_WRITE,
                COUNT_EDIT,
                count_test("  const { bump } = useCount(log)\n  bump()\n")
                    + "\ntest.skipIf(process.platform === 'win32')('later', () => {\n  const { bump, count } = useCount([])\n  bump()\n  expect(count.value).toBe(2)\n})\n",
            ),
            later(
                "a helper loaded while the test runs",
                "const { run } = await import('./help')\n  expect(run()).toBe(2)",
            ),
        ],
        "exposed",
    )
}

/// Without the write its value is not read either, and that can show.
#[test]
fn a_write_whose_value_may_throw_or_run_code_keeps_the_credit() -> Result<(), String> {
    let write = |name: &'static str, from: &'static str, owner: String| Row {
        name,
        owner,
        from,
        to: "",
        test: count_test("  const { bump } = useCount(log)\n  bump({})\n"),
    };
    check(
        &[
            write(
                "a member of a value the caller gives",
                "      count.value = data.user.id\n",
                COUNT
                    .replace("const bump = () => {", "const bump = (data: any) => {")
                    .replace(
                        COUNT_WRITE,
                        "    try {\n      count.value = data.user.id\n    } catch {\n      log_.push('bad')\n    }\n",
                    ),
            ),
            write(
                "a computed that runs code",
                "    count.value = size.value\n",
                COUNT
                    .replace(
                        "  const log_ = log\n",
                        "  const log_ = log\n  const size = computed(() => log_.push('size'))\n",
                    )
                    .replace(COUNT_WRITE, "    count.value = size.value\n"),
            ),
            write(
                "a function that ran itself before the write",
                COUNT_WRITE,
                COUNT.replace("const bump = () => {", "const bump = (n?: any) => {").replace(
                    COUNT_WRITE,
                    "    if (n) bump()\n    log_.push(String(count.value))\n    count.value = next\n",
                ),
            ),
        ],
        "exposed",
    )?;
    check(
        &[write(
            "a value read from another ref",
            "    count.value = size.value + 1\n",
            COUNT
                .replace(
                    "  const log_ = log\n",
                    "  const log_ = log\n  const size = ref<number>(1)\n",
                )
                .replace("ref(0)", "ref<number>(0)")
                .replace(COUNT_WRITE, "    count.value = size.value + 1\n"),
        )],
        "weakly_exposed",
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
