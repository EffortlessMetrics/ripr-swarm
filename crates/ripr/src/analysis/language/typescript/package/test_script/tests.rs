#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::test_script;
use crate::analysis::language::typescript::package::{TsFramework, detect_framework_signals};

fn read(scripts: serde_json::Value) -> Option<String> {
    test_script(&serde_json::json!({ "scripts": scripts })).map(str::to_string)
}

const NODE: &str = "vitest --config vitest.node.config.js --run";

#[test]
fn a_chain_of_scripts_reads_the_first_that_runs_the_framework() {
    for test in [
        "pnpm test:node && pnpm test:edge",
        "npm run test:node && npm run test:edge",
        "yarn test:node",
        "pnpm lint && pnpm run test:node",
    ] {
        let scripts = serde_json::json!({
            "test": test,
            "lint": "eslint .",
            "test:edge": "vitest --config vitest.edge.config.js --run",
            "test:node": NODE,
        });
        assert_eq!(read(scripts).as_deref(), Some(NODE), "{test}");
    }
}

#[test]
fn a_test_script_that_does_more_stays_as_written() {
    for test in [
        "vitest",
        "tsc && pnpm test:node",
        "pnpm test:node -u",
        "pnpm -r test:node",
        "pnpm missing",
        "npm test:node",
        "turbo test",
        "pnpm watch",
        "pnpm some",
    ] {
        let scripts = serde_json::json!({
            "test": test,
            "test:node": NODE,
            "watch": "vitest --watch",
            "some": "vitest run src/a.test.ts",
        });
        assert_eq!(read(scripts).as_deref(), Some(test), "{test}");
    }
}

#[test]
fn a_manifest_without_test_reads_a_plain_unit_script() {
    for (name, script) in [
        ("test:lib", "vitest"),
        ("test:unit", "vitest run"),
        ("unit", "jest"),
    ] {
        let manifest = serde_json::json!({ "scripts": { "build": "tsc", name: script } });
        assert_eq!(test_script(&manifest), Some(script), "{name}");
        let framework = if script == "jest" {
            TsFramework::Jest
        } else {
            TsFramework::Vitest
        };
        assert_eq!(
            detect_framework_signals(&manifest.to_string()),
            vec![framework],
            "{name}"
        );
    }
    for (name, script) in [
        ("test:e2e", "vitest"),
        ("test:perf", "vitest"),
        ("node", "vitest"),
        ("lib", "vitest"),
        ("dev:unit", "vitest"),
        ("test:unit", "vitest --config other.ts"),
        ("test:unit", "vitest src"),
        ("test:unit", "tsc && vitest"),
        ("test:unit", "mocha"),
    ] {
        let scripts = serde_json::json!({ name: script });
        assert_eq!(read(scripts), None, "{name}: {script}");
    }
}
