use super::*;

fn profile() -> ActivationProfile {
    ActivationProfile {
        owner: "packages/core".into(),
        config_key: "test:default".into(),
        currentness: FactCurrentness::Current,
        file_selection: Selection::Selected,
        only_mode: false,
    }
}

fn rows(source: &str) -> Result<Vec<TestActivationFactV1>, String> {
    project_activation(Path::new("tests/logic.test.ts"), source, profile())
}

#[test]
fn node_and_vitest_share_outcome_law_without_sharing_identity() -> Result<(), String> {
    for (file, runner, mode, language) in [
        (
            "a.test.mjs",
            "node:test",
            "expectFailure",
            DomainLanguageId::JavaScript,
        ),
        ("b.test.ts", "vitest", "fails", DomainLanguageId::TypeScript),
    ] {
        let source = format!(
            r#"
            import {{ test, describe, beforeEach }} from '{runner}';
            describe('suite', () => {{
                beforeEach(() => {{ test('hook', () => {{}}); }});
                test('active', () => {{}});
                test.skip('skipped', () => {{}});
                test.todo('future');
                test('inverted', {{ {mode}: true }}, () => {{}});
                test('dynamic', {{ skip: condition }}, () => {{}});
            }});
        "#
        );
        let facts = project_activation(Path::new(file), &source, profile())?;
        let [active, skipped, pending, inverted, dynamic] = facts.as_slice() else {
            return Err(format!("{facts:?}"));
        };
        assert_eq!(active.identity.language, language);
        assert_eq!(active.identity.framework, runner);
        assert!(
            active.basis.iter().any(|key| key.starts_with("hook:")),
            "{active:?}"
        );
        assert!(active.identity.test.ends_with("suite active"));
        assert!(active.basis.contains("selector:literal_title"));
        assert!(active.oracle_eligibility().may_establish_observation());
        assert_eq!(skipped.activation, Activation::InactiveSkip);
        assert_eq!(pending.activation, Activation::TodoPending);
        assert_eq!(inverted.expected_outcome, ExpectedOutcome::ExpectedFailure);
        assert!(inverted.oracle_eligibility().may_establish_activation());
        assert_eq!(dynamic.activation, Activation::ConditionalUnknown);
        assert!(
            facts[1..]
                .iter()
                .all(|fact| !fact.oracle_eligibility().may_establish_observation())
        );
        assert_eq!(
            facts,
            project_activation(Path::new(file), &source, profile())?
        );
    }
    Ok(())
}

#[test]
fn only_mode_is_separate_from_registration_and_currentness() -> Result<(), String> {
    let source = r#"
        import { test, describe } from 'vitest';
        describe.only('suite', () => { test('focus', () => {}); });
        test('filtered', () => {});
        test.only('focused', () => {});
    "#;
    let file = Path::new("focus.spec.jsx");
    let facts = project_activation(
        file,
        source,
        ActivationProfile {
            only_mode: true,
            ..profile()
        },
    )?;
    assert_eq!(facts.len(), 3);
    assert_eq!(facts[1].selection, Selection::Filtered);
    assert!(facts[1].oracle_eligibility().may_establish_relation());
    assert!(!facts[1].oracle_eligibility().may_establish_activation());
    for i in [0, 2] {
        assert!(facts[i].basis.contains("focused"));
        assert!(facts[i].oracle_eligibility().may_establish_observation());
    }
    for context in [
        ActivationProfile {
            file_selection: Selection::Unknown,
            ..profile()
        },
        ActivationProfile {
            file_selection: Selection::Filtered,
            ..profile()
        },
        ActivationProfile {
            currentness: FactCurrentness::Stale,
            ..profile()
        },
        ActivationProfile {
            config_key: String::new(),
            ..profile()
        },
    ] {
        let withheld = project_activation(file, source, context)?;
        assert!(
            withheld
                .iter()
                .all(|row| !row.oracle_eligibility().may_establish_observation())
        );
        assert_ne!(withheld[0].semantic_digest()?, facts[0].semantic_digest()?);
    }
    Ok(())
}

#[test]
fn vitest_condition_and_inversion_follow_their_own_case() -> Result<(), String> {
    let facts = rows(
        r#"
        import {test, describe} from 'vitest';
        test.runIf(true)('active', () => {});
        test.skipIf(false)('also active', () => {});
        test.runIf(flag)('dynamic', () => {});
        test.fails('negative', () => {});
        describe.skipIf(true)('disabled', () => { test('inner', () => {}); });
        test('indirect', { ...options }, () => {});
        test('unsettled', { fails: flag }, () => {});
    "#,
    )?;
    assert_eq!(facts.len(), 7);
    assert_eq!(facts[2].activation, Activation::ConditionalUnknown);
    assert_eq!(facts[3].expected_outcome, ExpectedOutcome::ExpectedFailure);
    assert_eq!(facts[4].activation, Activation::InactiveSkip);
    assert_eq!(facts[6].expected_outcome, ExpectedOutcome::Unknown);
    for (i, row) in facts.iter().enumerate() {
        assert_eq!(
            row.oracle_eligibility().may_establish_observation(),
            i < 2,
            "{row:?}"
        );
    }
    Ok(())
}

#[test]
fn table_rows_are_distinct_and_unknown_or_empty_tables_add_no_credit() -> Result<(), String> {
    let facts = rows(
        r#"
        import { test } from 'vitest';
        test.each([[1],[2]])('case', n => {});
        test.each([])('empty', n => {});
        test.each(data)('unknown', n => {});
        test.each([...data])('spread', n => {});
        test.for([1])('whole', n => {});
    "#,
    )?;
    assert_eq!(facts.len(), 5);
    assert!(
        facts
            .iter()
            .all(|fact| fact.registration == Registration::Generated)
    );
    assert_ne!(facts[0].identity, facts[1].identity);
    assert!(facts[0].basis.contains("selector:position_only"));
    assert!(
        facts[2]
            .limitations
            .contains("generated_identity_unresolved")
    );
    for (i, row) in facts.iter().enumerate() {
        assert_eq!(
            row.oracle_eligibility().may_establish_observation(),
            matches!(i, 0 | 1 | 4),
            "{row:?}"
        );
    }
    Ok(())
}

#[test]
fn node_options_preserve_their_independent_qualifiers_and_import_alias() -> Result<(), String> {
    let facts = rows(
        r#"
        import { test as check } from 'node:test';
        check({expectFailure: true}, () => {});
        check('ordinary', {skip: false, expectFailure: false}, () => {});
        check('skipped', {skip: true}, () => {});
        check('later', {todo: true}, () => {});
        check('inverted', () => {}, {expectFailure:true});
        check('reason', {skip: 'offline'}, () => {});
        check('future', {todo: 'pending'}, () => {});
    "#,
    )?;
    assert_eq!(facts.len(), 7);
    assert_eq!(facts[0].expected_outcome, ExpectedOutcome::ExpectedFailure);
    assert!(facts[0].limitations.contains("selector_unresolved"));
    assert_eq!(facts[2].activation, Activation::InactiveSkip);
    assert_eq!(facts[3].activation, Activation::TodoPending);
    assert_eq!(facts[4].expected_outcome, ExpectedOutcome::ExpectedFailure);
    assert_eq!(facts[5].activation, Activation::InactiveSkip);
    assert_eq!(facts[6].activation, Activation::TodoPending);
    for (i, row) in facts.iter().enumerate() {
        assert_eq!(
            row.oracle_eligibility().may_establish_observation(),
            i == 1,
            "{row:?}"
        );
    }
    Ok(())
}

#[test]
fn unknown_focus_cannot_select_or_exclude_a_case() -> Result<(), String> {
    let facts = project_activation(
        Path::new("focus.test.js"),
        r#"
        import {it} from 'vitest';
        it('candidate', {only: configured}, () => {});
        it('selected', {only: true}, () => {});
    "#,
        ActivationProfile {
            only_mode: true,
            ..profile()
        },
    )?;
    assert_eq!(facts.len(), 2);
    assert_eq!(facts[0].selection, Selection::Unknown);
    assert!(!facts[0].oracle_eligibility().may_establish_observation());
    assert!(facts[1].oracle_eligibility().may_establish_observation());
    Ok(())
}

#[test]
fn path_and_context_authority_are_case_local() -> Result<(), String> {
    let source = r#"
        import { test } from 'node:test';
        import { it } from 'vitest';
        test('active', t => t.assert.equal(1, 1));
        it('active', ({expect}) => expect(true).toBe(true));
        it('direct', ctx => ctx.expect(true).toBe(true));
        it.for([1])('whole', (n, {expect}) => expect(n).toBe(1));
        it.each([1])('row', value => expect(value).toBe(1));
        it('computed', ctx => ctx['skip']());
        it('alias', ({skip: stop}) => stop());
        it.for([1])('aliased', (n, ctx) => { const t = ctx; t.skip(); });
        test('todo', t => t . todo());
        test('implicit', function () { arguments[0].skip() });
    "#;
    let facts = rows(source)?;
    assert_eq!(facts.len(), 10);
    for (index, fact) in facts.iter().enumerate() {
        assert_eq!(
            fact.oracle_eligibility().may_establish_observation(),
            index < 5,
            "{fact:?}"
        );
    }
    assert_eq!(
        facts,
        project_activation(Path::new("./tests//./logic.test.ts"), source, profile())?
    );
    for invalid in [
        "../logic.test.ts",
        "/absolute.test.ts",
        "src/logic.ts",
        "tests/logic.d.ts",
        "tests/python.py",
    ] {
        assert!(project_activation(Path::new(invalid), source, profile())?.is_empty());
    }
    Ok(())
}

#[test]
fn context_and_hook_skips_withhold_only_the_affected_rows() -> Result<(), String> {
    let facts = rows(
        r#"
        import test, { describe, beforeEach } from 'node:test';
        test('this', function() { this.skip('disabled') });
        describe('disabled', () => {
            beforeEach(t => t.skip('disabled'));
            test('blocked', () => {});
        });
        describe('unreachable', () => {
            test('kept', () => {});
            return;
            beforeEach(t => t.skip('unreachable'));
        });
        test('active', {expectFailure: undefined}, () => {});
        describe('shadow', () => {
            const undefined = true;
            test('inverted', {expectFailure: undefined}, () => {});
        });
        test('other', () => {});
    "#,
    )?;
    assert_eq!(facts.len(), 6, "{facts:?}");
    for (i, row) in facts.iter().enumerate() {
        assert_eq!(
            row.oracle_eligibility().may_establish_observation(),
            matches!(i, 2 | 3 | 5),
            "{row:?}"
        );
        assert_eq!(
            row.basis.iter().any(|key| key.starts_with("hook:")),
            i == 1,
            "{row:?}"
        );
    }
    for prelude in [
        "import {beforeEach as setup} from 'node:test'; setup(t => t.skip());",
        "import {beforeEach} from 'node:test'; beforeEach(prepare);",
        "import {beforeEach} from 'node:test'; beforeEach(function () { this.skip() });",
    ] {
        let with_hook = rows(&format!(
            "import test from 'node:test'; {prelude} test('case', () => {{}});"
        ))?;
        assert_eq!(with_hook.len(), 1);
        assert!(
            !with_hook[0]
                .oracle_eligibility()
                .may_establish_observation(),
            "{prelude}"
        );
    }
    Ok(())
}

#[test]
fn only_matching_bound_hooks_support_a_case() -> Result<(), String> {
    for source in [
        "import {test} from 'vitest'; function beforeEach(fn) {} beforeEach(() => {}); test('case', () => {});",
        "import {test} from 'vitest'; import {beforeEach} from 'node:test'; beforeEach(() => {}); test('case', () => {});",
        "import {test,describe,beforeEach} from 'vitest'; describe('suite', () => { function beforeEach(fn) {} beforeEach(() => {}); test('case', () => {}); });",
    ] {
        let facts = rows(source)?;
        assert_eq!(facts.len(), 1, "{source}");
        assert!(
            !facts[0].basis.iter().any(|key| key.starts_with("hook:")),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn no_ordinary_credit_for_spelling_alone_wrappers_or_another_framework() -> Result<(), String> {
    for source in [
        "function test(name, cb) {} test('local', () => {});",
        "import { test } from 'jest'; test('not ours', () => {});",
        "import { test } from 'vitest'; helper(test('wrapper', () => {}));",
        "import type { test } from 'vitest'; test('type only', () => {});",
        "import { test } from 'vitest'; test.custom('other', () => {});",
        "import { test } from 'node:test'; test('context', t => {t.skip();});",
        "import { test } from 'vitest'; test('options', opts, () => {});",
        "import { test } from 'vitest'; test('generator', function* () { yield 1 });",
        "import { test } from 'vitest'; test.each([get()])('dynamic', item => {});",
        "import { describe } from 'vitest'; import { test } from 'node:test'; describe('mixed', () => { test('other', () => {}); });",
        "import { test, describe } from 'vitest'; describe('guard', () => { if (off) return; test('guarded', () => {}); });",
        "import { test } from 'vitest'; test('unsupported', {['skip']:true}, () => {});",
        "import { describe, test } from 'vitest'; describe('group', (test) => { test('local', () => {}); });",
        "import { describe, test } from 'vitest'; import { test as j } from '@jest/globals'; describe('group', () => { const test = j; test('shadow', () => {}); });",
    ] {
        let facts = rows(source)?;
        assert!(
            !facts
                .iter()
                .any(|row| row.oracle_eligibility().may_establish_observation()),
            "{source}: {facts:?}"
        );
    }
    Ok(())
}
