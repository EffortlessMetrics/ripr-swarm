//! #22201 / RIPR-SPEC-0246 rule 13: when another test reaches the owner through
//! a helper or component, the weakly_exposed missing text notes that fact.

use super::*;

const COMPOSABLE: &str = r#"export function useCounter() {
  const state = { count: 0 }
  const audit = []
  const bump = () => {
    audit.push('bump')
    state.count = state.count + 1
  }
  return { state, audit, bump }
}
"#;

const CLOSURE_COMPOSABLE: &str = r#"export function useLock() {
  let count = 0
  const bump = () => {
    count = count + 1
  }
  return { count, bump }
}
"#;

fn workspace(
    label: &str,
    owner: &str,
    main_test: &str,
    more: &[(&str, &str)],
) -> Result<PathBuf, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("package.json"),
        r#"{"type":"module","devDependencies":{"vitest":"*","vue":"*","@vue/test-utils":"*"}}"#,
    )?;
    ts_write_file(
        &root.join("ripr.toml"),
        "[languages]\nenabled = ['typescript']\n",
    )?;
    ts_write_file(&root.join("src/m.ts"), owner)?;
    ts_write_file(&root.join("test/m.test.ts"), main_test)?;
    for (path, contents) in more {
        ts_write_file(&root.join(path), contents)?;
    }
    Ok(root)
}

fn finding_for_edit(
    label: &str,
    owner: &str,
    line: usize,
    old_line: &str,
    new_line: &str,
    main_test: &str,
    more: &[(&str, &str)],
) -> Result<Finding, String> {
    let trimmed_old = old_line.trim();
    let trimmed_new = new_line.trim();
    let owner_after = owner.replacen(trimmed_old, trimmed_new, 1);
    if owner_after == owner {
        return Err(format!("{label}: edit must change the owner"));
    }
    let root = workspace(label, &owner_after, main_test, more)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/m.ts", &[(line, new_line)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: missing finding at line {line}"))
}

const MAIN_BUMP_ONLY: &str = r#"import { expect, test } from 'vitest'
import { useCounter } from '../src/m'

test('counts', () => {
  const { state, bump } = useCounter()
  bump()
  expect(state.count).toBe(1)
})
"#;

const HELPER_TOTAL: &str = r#"import { useCounter } from '../src/m'
export function total() {
  const { state, bump } = useCounter()
  bump()
  return state.count
}
"#;

const OTHER_TEST_TOTAL: &str = r#"import { expect, test } from 'vitest'
import { total } from './help'

test('total', () => {
  expect(total()).toBe(1)
})
"#;

const MAIN_READ_COUNT_ONLY: &str = r#"import { expect, test } from 'vitest'
import { useLock } from '../src/m'

test('starts at zero', () => {
  expect(useLock().count).toBe(0)
})
"#;

const HELPER_BUMP: &str = r#"import { useLock } from '../src/m'
export function lockedCount() {
  const { bump } = useLock()
  bump()
  return useLock().count
}
"#;

const OTHER_TEST_BUMP: &str = r#"import { expect, test } from 'vitest'
import { lockedCount } from './help'

test('locked', () => {
  expect(lockedCount()).toBe(1)
})
"#;

const OTHER_TEST_DISCLOSURE: &str =
    "Another test file also loads this owner through a helper or component";

fn assert_weak_with_other_test_note(finding: &Finding, label: &str) -> Result<(), String> {
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{label}: {finding:?}"
    );
    let text = finding.missing.join("\n");
    assert!(
        text.contains(OTHER_TEST_DISCLOSURE),
        "{label}: missing other-test note: {text}"
    );
    assert!(
        text.contains("`audit`"),
        "{label}: missing should name the member: {text}"
    );
    Ok(())
}

#[test]
fn a_helper_path_adds_an_other_test_disclosure_but_stays_weakly_exposed() -> Result<(), String> {
    let finding = finding_for_edit(
        "value-helper",
        COMPOSABLE,
        6,
        "audit.push('bump')",
        "    audit.push('bumped')",
        MAIN_BUMP_ONLY,
        &[
            ("test/help.ts", HELPER_TOTAL),
            ("test/other.test.ts", OTHER_TEST_TOTAL),
        ],
    )?;
    assert_weak_with_other_test_note(&finding, "value-helper")
}

#[test]
fn a_closure_helper_path_adds_an_other_test_disclosure() -> Result<(), String> {
    let finding = finding_for_edit(
        "closure-helper",
        CLOSURE_COMPOSABLE,
        4,
        "count = count + 1",
        "    count = count + 2",
        MAIN_READ_COUNT_ONLY,
        &[
            ("test/help.ts", HELPER_BUMP),
            ("test/other.test.ts", OTHER_TEST_BUMP),
        ],
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{finding:?}"
    );
    let text = finding.missing.join("\n");
    assert!(
        text.contains(OTHER_TEST_DISCLOSURE),
        "missing other-test note: {text}"
    );
    Ok(())
}

#[test]
fn a_mounted_component_path_adds_an_other_test_disclosure() -> Result<(), String> {
    const PANEL: &str = r#"<script setup lang="ts">
import { useCounter } from '../src/m'
const { state, bump } = useCounter()
bump()
defineExpose({ value: state.count })
</script>
"#;
    const MAIN: &str = r#"import { mount } from '@vue/test-utils'
import { expect, test } from 'vitest'
import Panel from '../src/Panel.vue'

test('mounts', async () => {
  const w = mount(Panel)
  expect(w.vm.value).toBe(1)
})
"#;
    const OWNER_ONLY: &str = r#"import { expect, test } from 'vitest'
import { useCounter } from '../src/m'

test('counts', () => {
  const { state, bump } = useCounter()
  bump()
  expect(state.count).toBe(1)
})
"#;
    let finding = finding_for_edit(
        "value-component",
        COMPOSABLE,
        6,
        "audit.push('bump')",
        "    audit.push('bumped')",
        OWNER_ONLY,
        &[("src/Panel.vue", PANEL), ("test/panel.test.ts", MAIN)],
    )?;
    assert_weak_with_other_test_note(&finding, "value-component")
}

#[test]
fn an_unrelated_second_test_file_still_lowers_without_other_test_note() -> Result<(), String> {
    let finding = finding_for_edit(
        "unrelated-test",
        COMPOSABLE,
        6,
        "audit.push('bump')",
        "    audit.push('bumped')",
        MAIN_BUMP_ONLY,
        &[(
            "test/other.test.ts",
            r#"import { expect, test } from 'vitest'
test('unrelated', () => {
  expect(1).toBe(1)
})
"#,
        )],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let text = finding.missing.join("\n");
    assert!(
        !text.contains(OTHER_TEST_DISCLOSURE),
        "unrelated test must not trigger load disclosure: {text}"
    );
    Ok(())
}

#[test]
fn a_similar_module_name_that_does_not_load_the_owner_still_lowers() -> Result<(), String> {
    const HELPER: &str = r#"export function total() {
  return 1
}
"#;
    let finding = finding_for_edit(
        "similar-name",
        COMPOSABLE,
        6,
        "audit.push('bump')",
        "    audit.push('bumped')",
        MAIN_BUMP_ONLY,
        &[
            ("test/help.ts", HELPER),
            (
                "test/other.test.ts",
                r#"import { expect, test } from 'vitest'
import { total } from './help'
test('total', () => {
  expect(total()).toBe(1)
})
"#,
            ),
        ],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let text = finding.missing.join("\n");
    assert!(
        !text.contains(OTHER_TEST_DISCLOSURE),
        "non-owner helper must not trigger load disclosure: {text}"
    );
    Ok(())
}

#[test]
fn a_single_related_test_file_without_other_tests_still_lowers() -> Result<(), String> {
    let finding = finding_for_edit(
        "single-file",
        COMPOSABLE,
        6,
        "audit.push('bump')",
        "    audit.push('bumped')",
        MAIN_BUMP_ONLY,
        &[],
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let text = finding.missing.join("\n");
    assert!(
        !text.contains(OTHER_TEST_DISCLOSURE),
        "single related file must not add other-test note: {text}"
    );
    Ok(())
}