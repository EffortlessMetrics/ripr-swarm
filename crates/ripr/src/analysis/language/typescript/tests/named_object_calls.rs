//! #17493: SWR calls a non-exported callback registrar through a named object.
use super::*;

const OLD: &str = "  return callback();";
const NEW: &str = "  return undefined;";
const DECL: &str = "const subscribe = (callback: () => void) => {\n  return undefined;\n};\n";

fn finding(label: &str, export: &str, test: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("src/registration.ts"),
        &format!("{DECL}{export}\n"),
    )?;
    ts_write_file(
        &root.join("src/index.ts"),
        "export { options } from './registration';\n",
    )?;
    ts_write_file(
        &root.join("jest.config.js"),
        "const config = { moduleNameMapper: { '^project/internal$': '<rootDir>/src/index.ts' } }; export default config;\n",
    )?;
    ts_write_file(&root.join("test/registration.test.ts"), test)?;
    let mut change = changed_with_lines("src/registration.ts", &[(2, NEW)]);
    change.removed_lines = changed_with_lines("src/registration.ts", &[(2, OLD)]).added_lines;
    let analysis = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[change],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    analysis
        .findings
        .into_iter()
        .find(|f| {
            f.probe
                .owner
                .as_ref()
                .is_some_and(|o| o.0.ends_with("::subscribe"))
        })
        .ok_or_else(|| format!("owner absent: {label}"))
}

const EXPORT: &str = "export const options = { onFocus: subscribe };";

#[test]
fn named_member_calls_preserve_the_registration_without_oracle_credit() -> Result<(), String> {
    let direct = "import { options as config } from '../src/registration';\nit('fires', () => { config.onFocus(jest.fn()); });\n";
    let f = finding("esm", EXPORT, direct)?;
    assert_eq!(f.class, ExposureClass::StaticUnknown);
    assert_eq!(f.related_tests.len(), 1);
    assert_eq!(f.related_tests[0].name, "fires");
    assert_eq!(f.related_tests[0].oracle_strength, OracleStrength::Unknown);
    let factory = "function run(kind) { let setup;\n it(`fires ${kind}`, () => {\n    setup = require('project/internal').options.onFocus;\n    setup(jest.fn());\n });\n}\nrun('window');\n";
    let f = finding("unindexed", EXPORT, factory)?;
    assert_eq!(f.class, ExposureClass::StaticUnknown);
    assert!(
        f.stop_reasons
            .contains(&StopReason::TransitiveReachUnresolved)
    );
    assert!(
        f.recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("test/registration.test.ts:3"))
    );
    assert!(f.related_tests.is_empty());
    Ok(())
}

#[test]
fn unrelated_and_replaced_named_bindings_supply_no_test_site() -> Result<(), String> {
    for (label, export, test) in [
        (
            "wrong module",
            EXPORT,
            "import { options } from './other'; it('x', () => options.onFocus(cb));",
        ),
        (
            "wrong key",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => options.onBlur(cb));",
        ),
        (
            "write",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => { options.onFocus = cb; });",
        ),
        (
            "shadow",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => { const options = other; options.onFocus(cb); });",
        ),
        (
            "mock",
            EXPORT,
            "import { options } from '../src/registration'; jest.mock('../src/registration'); it('x', () => options.onFocus(cb));",
        ),
        (
            "wrong alias",
            EXPORT,
            "it('x', () => { const alias = require('project/internal').options.onFocus; other(cb); });",
        ),
        (
            "out of order",
            EXPORT,
            "it('x', () => { let alias; alias(cb); alias = require('project/internal').options.onFocus; });",
        ),
        (
            "overwritten",
            EXPORT,
            "it('x', () => { let alias = require('project/internal').options.onFocus; alias = other; alias(cb); });",
        ),
        (
            "member overwritten",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => { options.onFocus = cb; options.onFocus(); });",
        ),
        (
            "unrelated registration",
            EXPORT,
            "let a; it('first', () => { a = require('project/internal').options.onFocus; }); it('second', () => a(cb));",
        ),
        (
            "nested helper",
            EXPORT,
            "import { options } from '../src/registration'; it('x', () => { const unused = () => options.onFocus(cb); });",
        ),
        (
            "local runner",
            EXPORT,
            "const it = local; it('x', () => require('project/internal').options.onFocus(cb));",
        ),
        (
            "duplicate",
            "export const options = { onFocus: subscribe, onFocus: other };",
            "import { options } from '../src/registration'; it('x', () => options.onFocus(cb));",
        ),
    ] {
        let f = finding(label, export, test)?;
        assert!(
            f.missing
                .iter()
                .all(|m| !m.contains("The test registration at")),
            "{label}: {:?}",
            f.missing
        );
        assert_ne!(f.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
