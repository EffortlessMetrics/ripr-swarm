//! RIPR-SPEC-0246 rule 13 / #20694: an edit whose only visible effect is a
//! member of the owner's result is credited only by a test that reads that
//! member. Every row is driven through the built binary.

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
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    match findings.as_slice() {
        [finding] => Ok(finding.clone()),
        _ => Err(format!("expected one finding: {report}")),
    }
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

const COUNTER: &str = "export function makeCounter() {
  const state = { count: 0 }
  const audit: string[] = []

  function bump() {
    audit.push('bump')
    state.count = state.count + 1
  }

  return { state, audit, bump }
}
";

const PUSH: &str = "    audit.push('bump')\n";

const LOCK: &str = "import { useState } from 'react'

export function useLock() {
  const [count, setCount] = useState(0)
  const [locked, setLocked] = useState(false)

  const bump = () => {
    setLocked(true)
    setCount(count + 1)
  }

  return { count, locked, bump }
}
";

const SET_LOCKED: &str = "    setLocked(true)\n";

const HOVER: &str = "import { onBeforeUnmount, onMounted, ref, type Ref } from 'vue'

export function useHoverable(el: Ref<HTMLElement | undefined>) {
  const hovering = ref(false)
  const onLeave = () => (hovering.value = false)
  onMounted(() => {
    el.value?.addEventListener('mouseleave', onLeave)
  })
  onBeforeUnmount(() => {
    el.value?.removeEventListener('mouseleave', onLeave)
  })
  return { hovering }
}
";

const REMOVE_LISTENER: &str = "    el.value?.removeEventListener('mouseleave', onLeave)\n";

fn counter_test(body: &str) -> String {
    format!(
        "import {{ expect, it }} from 'vitest'\nimport {{ makeCounter }} from '../src/m'\n\nit('counts', () => {{\n{body}}})\n"
    )
}

fn lock_test(body: &str) -> String {
    format!(
        "import {{ act, renderHook }} from '@testing-library/react'\nimport {{ expect, it }} from 'vitest'\nimport {{ useLock }} from '../src/m'\n\nit('locks', () => {{\n{body}}})\n"
    )
}

fn hover_test(extra: &str) -> String {
    format!(
        "import {{ mount }} from '@vue/test-utils'\nimport {{ expect, it, vi }} from 'vitest'\nimport {{ defineComponent, h, ref }} from 'vue'\nimport {{ useHoverable }} from '../src/m'\n\nit('starts false', () => {{\n  const returned = useHoverable(ref())\n  expect(returned.hovering.value).toBe(false)\n}})\n{extra}"
    )
}

fn count_test() -> String {
    counter_test(
        "  const counter = makeCounter()\n  counter.bump()\n  expect(counter.state.count).toBe(1)\n",
    )
}

fn lock_count_test() -> String {
    lock_test(
        "  const { result } = renderHook(() => useLock())\n  act(() => {\n    result.current.bump()\n  })\n  expect(result.current.count).toBe(1)\n",
    )
}

#[test]
fn an_effect_on_a_member_no_test_reads_is_not_observed() -> Result<(), String> {
    check(
        &[
            Row {
                name: "deleted push to an array only returned under a key",
                owner: COUNTER.to_string(),
                from: PUSH,
                to: "",
                test: count_test(),
            },
            Row {
                name: "edited push argument",
                owner: COUNTER.to_string(),
                from: "'bump'",
                to: "'bumped'",
                test: count_test(),
            },
            Row {
                name: "deleted React state write, value only returned",
                owner: LOCK.to_string(),
                from: SET_LOCKED,
                to: "",
                test: lock_count_test(),
            },
            Row {
                name: "edited React state write",
                owner: LOCK.to_string(),
                from: "setLocked(true)",
                to: "setLocked(false)",
                test: lock_count_test(),
            },
            Row {
                name: "arrow-bound hook",
                owner: LOCK.replace(
                    "export function useLock() {",
                    "export const useLock = () => {",
                ),
                from: SET_LOCKED,
                to: "",
                test: lock_count_test(),
            },
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_returned_closure_no_test_calls_is_not_observed() -> Result<(), String> {
    check(
        &[
            Row {
                name: "hook closure never called",
                owner: LOCK.to_string(),
                from: "count + 1",
                to: "count + 2",
                test: lock_test(
                    "  const { result } = renderHook(() => useLock())\n  expect(result.current.count).toBe(0)\n",
                ),
            },
            Row {
                name: "returned getter never called",
                owner: COUNTER.replace("audit, bump }", "last: () => audit[0], bump }"),
                from: PUSH,
                to: "",
                test: count_test(),
            },
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_teardown_edit_no_test_unmounts_is_not_observed() -> Result<(), String> {
    check(
        &[Row {
            name: "deleted removeEventListener",
            owner: HOVER.to_string(),
            from: REMOVE_LISTENER,
            to: "",
            test: hover_test(""),
        }],
        "weakly_exposed",
    )?;
    let unmount = "\nit('removes', () => {\n  const el = ref()\n  const C = defineComponent({ setup() { useHoverable(el); return () => h('div', { ref: el }) } })\n  const w = mount(C)\n  const spy = vi.spyOn(w.element, 'removeEventListener')\n  w.unmount()\n  expect(spy).toHaveBeenCalledTimes(1)\n})\n";
    check(
        &[Row {
            name: "a test unmounts and then asserts",
            owner: HOVER.to_string(),
            from: REMOVE_LISTENER,
            to: "",
            test: hover_test(unmount),
        }],
        "exposed",
    )
}

/// Each of these tests may tell the old code from the new.
#[test]
fn a_test_that_may_read_the_changed_member_keeps_its_credit() -> Result<(), String> {
    check(
        &[
            Row {
                name: "the member is asserted",
                owner: COUNTER.to_string(),
                from: PUSH,
                to: "",
                test: counter_test(
                    "  const counter = makeCounter()\n  counter.bump()\n  expect(counter.audit.length).toBe(1)\n",
                ),
            },
            Row {
                name: "a returned getter over the member is called",
                owner: COUNTER.replace("audit, bump }", "last: () => audit[0], bump }"),
                from: PUSH,
                to: "",
                test: counter_test(
                    "  const counter = makeCounter()\n  counter.bump()\n  expect(counter.last()).toBe('bump')\n",
                ),
            },
            Row {
                name: "the owner reads the member itself",
                owner: COUNTER.replace("state.count + 1", "audit.length"),
                from: PUSH,
                to: "",
                test: count_test(),
            },
            Row {
                name: "the mutator's value is returned by an arrow",
                owner: COUNTER
                    .replace(
                        "  function bump",
                        "  const next = () => audit.push('n')\n\n  function bump",
                    )
                    .replace("state.count + 1", "next()"),
                from: PUSH,
                to: "",
                test: counter_test(
                    "  const counter = makeCounter()\n  counter.bump()\n  expect(counter.state.count).toBe(2)\n",
                ),
            },
            Row {
                name: "the result is spread",
                owner: COUNTER.to_string(),
                from: PUSH,
                to: "",
                test: counter_test(
                    "  const counter = { ...makeCounter() }\n  counter.bump()\n  expect(counter.audit.length).toBe(1)\n",
                ),
            },
            Row {
                name: "the member is read by a computed key",
                owner: COUNTER.to_string(),
                from: PUSH,
                to: "",
                test: counter_test(
                    "  const counter = makeCounter()\n  counter.bump()\n  const k = 'audit'\n  expect(counter.state.count + counter[k].length).toBe(2)\n",
                ),
            },
            Row {
                name: "hook state is asserted",
                owner: LOCK.to_string(),
                from: SET_LOCKED,
                to: "",
                test: lock_test(
                    "  const { result } = renderHook(() => useLock())\n  act(() => {\n    result.current.bump()\n  })\n  expect(result.current.locked).toBe(true)\n",
                ),
            },
            Row {
                name: "hook state is destructured, then asserted",
                owner: LOCK.to_string(),
                from: SET_LOCKED,
                to: "",
                test: lock_test(
                    "  const { result } = renderHook(() => useLock())\n  act(() => {\n    result.current.bump()\n  })\n  const { locked } = result.current\n  expect(locked).toBe(true)\n",
                ),
            },
        ],
        "exposed",
    )
}

/// A React state write also renders again, which other code can observe.
#[test]
fn a_state_write_whose_render_may_be_observed_keeps_its_credit() -> Result<(), String> {
    check(
        &[
            Row {
                name: "a ref is read during render",
                owner: LOCK
                    .replace("{ useState }", "{ useRef, useState }")
                    .replace(
                        "const [count, setCount] = useState(0)",
                        "const n = useRef(0)",
                    )
                    .replace("setCount(count + 1)", "n.current++")
                    .replace("return { count,", "return { count: n.current,"),
                from: SET_LOCKED,
                to: "",
                test: lock_count_test(),
            },
            Row {
                name: "an effect depends on the state",
                owner: LOCK
                    .replace("{ useState }", "{ useEffect, useState }")
                    .replace(
                        "  return {",
                        "  useEffect(() => { setCount(1) }, [locked])\n\n  return {",
                    ),
                from: SET_LOCKED,
                to: "",
                test: lock_count_test(),
            },
            Row {
                name: "the test counts renders",
                owner: LOCK.to_string(),
                from: SET_LOCKED,
                to: "",
                test: lock_test(
                    "  let renders = 0\n  const { result } = renderHook(() => { renders++; return useLock() })\n  act(() => {\n    result.current.bump()\n  })\n  expect(renders).toBe(2)\n",
                ),
            },
        ],
        "exposed",
    )
}

#[test]
fn the_missing_line_names_the_member_to_assert() -> Result<(), String> {
    let finding = finding(COUNTER, PUSH, "", &count_test())?;
    let missing = finding["missing"].to_string();
    assert!(missing.contains("audit"), "{missing}");
    Ok(())
}

// #21733: identifying a React wrapper gives no credit for observing an update.
// RIPR-SPEC-0471 gives it when the test's answer on both versions can be worked out.
const HOOK_TEST: &str = "import { renderHook, act } from '@testing-library/react';
import { expect, test } from 'vitest';
import { useX } from '../src/m';

test('x', () => {
  const { result } = renderHook(() => useX());
  act(() => { result.current.open(); });
  expect(result.current.isOpen).toBe(true);
});";

fn hook_edit(imports: &str, statement: &str) -> Result<Value, String> {
    hook_edit_with(imports, statement, HOOK_TEST)
}

fn hook_edit_with(imports: &str, statement: &str, test: &str) -> Result<Value, String> {
    let source = format!(
        "{imports}\nimport {{ useState }} from 'react';\nexport const useX = () => {{
  const [isOpen, setIsOpen] = useState(false);
  {statement}
  return {{ isOpen, open }};
}};"
    );
    finding(&source, "true", "false", test)
}

#[test]
fn a_callback_argument_is_credited_only_by_a_test_that_sees_the_state() -> Result<(), String> {
    for (imports, callee) in [
        ("import { useCallback } from 'react';", "useCallback"),
        ("import { useCallback as keep } from 'react';", "keep"),
        ("import React from 'react';", "React.useCallback"),
        ("import * as R from 'react';", "R.useCallback"),
    ] {
        let statement = format!("const open = {callee}(() => setIsOpen(true), []);");
        let seen = hook_edit(imports, &statement)?;
        assert_eq!(seen["classification"], "exposed", "{seen}");
        assert_eq!(seen["probe"]["family"], "side_effect", "{seen}");
        assert!(seen["static_limit_kind"].is_null(), "{seen}");
        // `false` and `true` are both defined.
        let blind = HOOK_TEST.replace("toBe(true)", "toBeDefined()");
        let row = hook_edit_with(imports, &statement, &blind)?;
        assert_eq!(row["classification"], "weakly_exposed", "{row}");
        assert_eq!(row["probe"]["family"], "side_effect", "{row}");
        assert!(row["static_limit_kind"].is_null(), "{row}");
        assert!(!row.to_string().contains("missing_import_graph"), "{row}");
        let step = row["recommended_next_step"]
            .as_str()
            .ok_or("missing step")?;
        assert!(
            step.contains("call the returned function") && step.contains("assert"),
            "{step}"
        );
        assert_eq!(
            row["preview_actionability"]["repair_packet_ready"], false,
            "{row}"
        );
    }
    let local = hook_edit(
        "const useCallback = (f, deps) => f;",
        "const open = useCallback(() => setIsOpen(true), []);",
    )?;
    assert!(local["static_limit_kind"].is_null(), "{local}");
    assert!(
        !local["recommended_next_step"]
            .to_string()
            .contains("call the returned function"),
        "{local}"
    );
    Ok(())
}

#[test]
fn react_initializers_name_the_render_or_dispatch_to_exercise() -> Result<(), String> {
    for (imports, call, action) in [
        (
            "import { useMemo as memo } from 'react';",
            "memo(() => true, [])",
            "render",
        ),
        (
            "import * as R from 'react';",
            "R.useState(() => true)",
            "initial render",
        ),
        (
            "import React from 'react';",
            "React.useRef(true)",
            "initial render",
        ),
        (
            "import { useState } from 'react';",
            "useState(true)",
            "initial render",
        ),
        (
            "import { useReducer } from 'react';",
            "useReducer(state => state, true)",
            "initial render",
        ),
        (
            "import { useReducer } from 'react';",
            "useReducer(state => state, 0, () => true)",
            "initial render",
        ),
        (
            "import { useReducer } from 'react';",
            "useReducer(() => true, 0)",
            "dispatch",
        ),
    ] {
        let source = format!(
            "{imports}\nexport function useX() {{
  const value = {call};
  return value;
}}"
        );
        let row = finding(
            &source,
            "true",
            "false",
            "import { renderHook } from '@testing-library/react';
import { expect, test } from 'vitest';
import { useX } from '../src/m';
test('initial value', () => {
  const { result } = renderHook(() => useX());
  expect(result.current).toBeDefined();
});",
        )?;
        assert!(row["static_limit_kind"].is_null(), "{row}");
        assert_ne!(row["classification"], "exposed", "{row}");
        let step = row["recommended_next_step"]
            .as_str()
            .ok_or("missing step")?;
        assert!(step.contains(action) && step.contains("assert"), "{row}");
    }
    Ok(())
}

#[test]
fn a_respelled_memo_literal_keeps_the_no_assertion_step() -> Result<(), String> {
    let row = finding(
        "import { useMemo } from 'react';
export const useX = () => {
  const open = useMemo(() => 'ok', []);
  return { open };
};",
        "'ok'",
        r#""ok""#,
        HOOK_TEST,
    )?;
    assert_eq!(row["classification"], "infection_unknown", "{row}");
    assert!(row["static_limit_kind"].is_null(), "{row}");
    assert!(
        row["recommended_next_step"]
            .as_str()
            .is_some_and(|step| step.contains("no assertion is requested")),
        "{row}"
    );
    Ok(())
}

#[test]
fn other_imports_and_unsupported_hook_arguments_keep_the_limit() -> Result<(), String> {
    let named = "import { useCallback } from 'react';";
    let removed_deps = finding(
        &format!(
            "{named}\nexport function useX() {{
  const open = useCallback(() => setIsOpen(true), []);
  return {{ open }};
}}"
        ),
        ", []",
        "",
        HOOK_TEST,
    )?;
    assert_eq!(
        removed_deps["static_limit_kind"], "missing_import_graph",
        "{removed_deps}"
    );
    for (imports, statement, symbol) in [
        (
            "import { useRef } from 'react'; import { Box } from './api';",
            "const open = useRef(new Box<boolean>(true));",
            "Box",
        ),
        (
            "import { useRef } from 'react'; import { Box as Crate } from './api';",
            "const open = useRef(new Crate (true));",
            "Crate",
        ),
        (
            "import { useCallback } from 'react'; import { save as write } from './api';",
            "const open = useCallback(() => write(true), []);",
            "write",
        ),
        (
            "import { useCallback } from 'react'; import { save } from './api';",
            "const open = useCallback(() => save<boolean>(true), []);",
            "save",
        ),
        (
            "import { useReducer } from 'react';",
            "const open = useReducer(...args, true);",
            "useReducer",
        ),
        (
            "import * as R from 'react';",
            "const open = R.useCallback(() => R.other(true), []);",
            "R.*",
        ),
        (
            "import { useCallback } from './local';",
            "const open = useCallback(() => setIsOpen(true), []);",
            "useCallback",
        ),
        (
            "import { useCallback } from './local'; export { useCallback } from 'react';",
            "const open = useCallback(() => setIsOpen(true), []);",
            "useCallback",
        ),
        (
            "import { other as useCallback } from 'react';",
            "const open = useCallback(() => setIsOpen(true), []);",
            "useCallback",
        ),
        (
            named,
            "const open = useCallback(() => setIsOpen(false), [true]);",
            "useCallback",
        ),
        (
            named,
            "const open = useCallback(() => () => setIsOpen(true), []);",
            "useCallback",
        ),
        (
            named,
            "const open = useCallback(async () => setIsOpen(true), []);",
            "useCallback",
        ),
        (
            named,
            "const open = useCallback(make(true), []);",
            "useCallback",
        ),
        (
            named,
            "const useCallback = wrap;\n  const open = useCallback(() => setIsOpen(true), []);",
            "useCallback",
        ),
        (
            named,
            "const open = useCallback((value = true) => setIsOpen(value), []);",
            "useCallback",
        ),
        (
            "import { useRef } from 'react';",
            "const open = useRef(() => true);",
            "useRef",
        ),
    ] {
        let row = hook_edit(imports, statement)?;
        assert_eq!(row["static_limit_kind"], "missing_import_graph", "{row}");
        assert!(
            row["evidence"]
                .to_string()
                .contains(&format!("imported symbol `{symbol}`")),
            "{row}"
        );
    }
    Ok(())
}

#[test]
fn a_render_alone_does_not_observe_an_uncalled_block_callback() -> Result<(), String> {
    let test = "import { renderHook } from '@testing-library/react';
import { expect, test } from 'vitest';
import { useX } from '../src/m';
test('initial state', () => {
  const { result } = renderHook(() => useX());
  expect(result.current.v).toBe(0);
});";
    for body in [
        "() => { setV(8); }",
        "function () { setV(8); }",
        "() => { setV(8); setV(9); }",
    ] {
        let row = finding(
            &format!(
                "import {{ useCallback, useState }} from 'react';
export function useX() {{
  const [v, setV] = useState(0);
  const go = useCallback({body}, []);
  return {{ v, go }};
}}"
            ),
            "setV(8)",
            "setV(7)",
            test,
        )?;
        assert_eq!(row["classification"], "weakly_exposed", "{row}");
        assert_eq!(
            row["preview_actionability"]["gap_state"], "unknown",
            "{row}"
        );
        assert_eq!(
            row["preview_actionability"]["repair_packet_ready"], false,
            "{row}"
        );
        assert!(row["static_limit_kind"].is_null(), "{row}");
        assert!(
            row["recommended_next_step"]
                .as_str()
                .is_some_and(|step| step.contains("call the returned function")),
            "{row}"
        );
    }
    Ok(())
}

#[test]
fn an_unrelated_state_check_does_not_observe_other_hook_blocks() -> Result<(), String> {
    let test = "import { renderHook } from '@testing-library/react';
import { expect, test } from 'vitest';
import { useX } from '../src/m';
test('initial state', () => {
  const { result } = renderHook(() => useX());
  expect(result.current.v).toBe(0);
});";
    for (hook, action) in [
        (
            "const [v, go] = useReducer((s: number) => { const xs = [s]; xs.push(8);\n    return Math.max(...xs); }, 0);",
            "dispatch",
        ),
        (
            "const [v] = useState(0);\n  const go = useMemo(() => { const xs = [v]; xs.push(8);\n    return Math.max(...xs); }, [v]);",
            "render",
        ),
        (
            "const [v] = useState(0);\n  const [go] = useState(() => { const xs = [v]; xs.push(8);\n    return Math.max(...xs); });",
            "initial render",
        ),
    ] {
        let row = finding(
            &format!(
                "import {{ useReducer, useMemo, useState }} from 'react';
export function useX() {{
  {hook}
  return {{ v, go }};
}}"
            ),
            "push(8)",
            "push(7)",
            test,
        )?;
        assert_eq!(row["classification"], "weakly_exposed", "{row}");
        assert_eq!(
            row["preview_actionability"]["gap_state"], "unknown",
            "{row}"
        );
        assert_eq!(
            row["preview_actionability"]["repair_packet_ready"], false,
            "{row}"
        );
        assert!(row["static_limit_kind"].is_null(), "{row}");
        assert!(
            row["recommended_next_step"]
                .as_str()
                .is_some_and(|step| step.contains(action)),
            "{row}"
        );
    }
    Ok(())
}
