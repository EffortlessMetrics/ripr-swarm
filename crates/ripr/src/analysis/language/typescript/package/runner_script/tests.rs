#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::runner_script;
use crate::analysis::language::typescript::package::TsFramework;
use serde_json::{Value, json};

fn read(scripts: Value) -> Option<(TsFramework, String)> {
    runner_script(&json!({ "scripts": scripts }))
}

#[test]
fn a_test_script_reads_the_first_runner_script_it_calls() {
    for test in [
        "pnpm build && pnpm test:a && pnpm test:b",
        "npm run test:a && npm run test:b",
        "yarn test:a",
        "npm run-script test:a",
    ] {
        assert_eq!(
            read(
                json!({ "test": test, "build": "tsc", "test:a": "jest -c A.js", "test:b": "vitest" })
            ),
            Some((TsFramework::Jest, "jest -c A.js".to_string())),
            "{test}"
        );
    }
}

#[test]
fn a_test_script_that_does_anything_else_reads_no_other_script() {
    for test in [
        "vitest",
        "pnpm test:a || pnpm test:b",
        "pnpm test:a; pnpm test:b",
        "pnpm test:a --watch",
        "pnpm -r test:a",
        "pnpm missing && pnpm test:a",
        "pnpm test && pnpm test:a",
        "NODE_ENV=test pnpm test:a",
        "",
    ] {
        assert_eq!(
            read(json!({ "test": test, "test:a": "vitest", "test:b": "vitest" })),
            None,
            "{test}"
        );
    }
    // The first runner script decides, also when its options cannot be kept.
    assert_eq!(
        read(json!({
            "test": "pnpm test:a && pnpm test:b",
            "test:a": "vitest --project a",
            "test:b": "vitest"
        })),
        None
    );
}

#[test]
fn without_a_test_script_only_a_plain_runner_script_counts() {
    assert_eq!(
        read(json!({ "test:lib": "vitest --run", "test:types": "tsc", "dev": "jest" })),
        Some((TsFramework::Vitest, "vitest --run".to_string()))
    );
    assert_eq!(
        read(json!({ "test:lib": "vitest --retry=3" })),
        Some((TsFramework::Vitest, "vitest --retry=3".to_string()))
    );
    for scripts in [
        json!({ "dev": "vitest" }),
        json!({ "test:lib": "vitest --config a.ts" }),
        json!({ "test:lib": "vitest watch" }),
        json!({ "test:lib": "vitest --globals" }),
        json!({ "test:lib": "TZ=UTC vitest" }),
        json!({ "test:lib": "vitest && tsc" }),
        json!({ "test:lib": "vitest", "test:old": "jest" }),
    ] {
        assert_eq!(read(scripts.clone()), None, "{scripts}");
    }
}
