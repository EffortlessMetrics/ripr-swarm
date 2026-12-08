//! #17392: on an effect seam, a test that binds the owner's return to a local
//! (`const result = day(0); expect(result)`) observes the same return value
//! as the inline `expect(day(0))`, not the changed effect. Both read
//! `weakly_exposed`; an assertion on the effect's own state still credits.
//! Each case pins the parsed observed expression before the class.

use super::nested_callback_tests::settings_finding_in;
use super::*;

const SOURCE: &str = concat!(
    "export const log: string[] = [];\n",
    "export function day(v: number): number {\n",
    "  log.push(\"b\");\n",
    "  return v + 1;\n",
    "}\n",
);
const LINE: (usize, &str) = (3, "  log.push(\"b\");");
const REMOVED: &str = "  log.push(\"a\");";
const HEAD: &str = "import { day, log } from \"../src/settings\";\n";

fn observed_of(test: &str) -> Vec<String> {
    extract_tests(Path::new("tests/settings.test.ts"), test)
        .iter()
        .flat_map(|test| test.assertions.iter())
        .filter_map(|assertion| assertion.observed_expression.clone())
        .collect()
}

fn class_of(label: &str, body: &str, observed: &str) -> Result<ExposureClass, String> {
    let test = format!("{HEAD}{body}\n");
    assert_eq!(observed_of(&test), vec![observed.to_string()], "{label}");
    let finding = settings_finding_in(label, SOURCE, LINE, &test, REMOVED)?;
    assert_eq!(finding.probe.family, ProbeFamily::SideEffect, "{label}");
    Ok(finding.class)
}

#[test]
fn a_local_bound_to_the_owner_call_reads_the_return_not_the_effect() -> Result<(), String> {
    for (label, body, observed) in [
        (
            "inline",
            "test('day', () => { expect(day(0)).toBe(1); });",
            "day(0)",
        ),
        (
            "const-local",
            "test('day', () => { const result = day(0); expect(result).toBe(1); });",
            "result",
        ),
        (
            "let-local",
            "test('day', () => { let result = day(0); expect(result).toBe(1); });",
            "result",
        ),
        (
            "awaited-local",
            "test('day', async () => { const result = await day(0); expect(result).toBe(1); });",
            "result",
        ),
    ] {
        assert_eq!(
            class_of(label, body, observed)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn an_observer_of_the_effect_state_keeps_its_credit() -> Result<(), String> {
    for (label, body, observed) in [
        (
            "effect-state",
            "test('day', () => { day(0); expect(log).toEqual([\"a\"]); });",
            "log",
        ),
        // The local holds the effect's state, not the owner's return.
        (
            "state-local",
            "test('day', () => { day(0); const entries = log; expect(entries).toEqual([\"a\"]); });",
            "entries",
        ),
        // Rewritten after the owner call: the read is not the owner return.
        (
            "rewritten-local",
            "test('day', () => { let result = day(0); result = log.length; expect(result).toBe(1); });",
            "result",
        ),
    ] {
        assert_eq!(
            class_of(label, body, observed)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}
