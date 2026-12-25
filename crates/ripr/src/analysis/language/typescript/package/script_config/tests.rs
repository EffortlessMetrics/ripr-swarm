#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::script_framework_config;
use crate::analysis::language::typescript::package::TsFramework;

fn read(script: &str) -> Option<(TsFramework, String)> {
    script_framework_config(&serde_json::json!({ "scripts": { "test": script } }).to_string())
}

#[test]
fn a_plain_runner_config_keeps_its_path_and_case() {
    assert_eq!(
        read("jest --config ./scripts/jest/Jest.config.js"),
        Some((
            TsFramework::Jest,
            "./scripts/jest/Jest.config.js".to_string()
        ))
    );
    assert_eq!(
        read("cross-env NODE_ENV=test jest -c jest.unit.js --silent"),
        Some((TsFramework::Jest, "jest.unit.js".to_string()))
    );
    assert_eq!(
        read("vitest run --config=vite.test.config.ts"),
        Some((TsFramework::Vitest, "vite.test.config.ts".to_string()))
    );
    assert_eq!(
        read("jest --config 'conf/my jest.js'"),
        Some((TsFramework::Jest, "'conf/my jest.js'".to_string()))
    );
}

#[test]
fn no_config_is_read_from_chains_other_runners_or_inline_json() {
    for script in [
        "jest",
        "jest --coverage",
        "tsc && jest --config a.js",
        "npm run test:unit -- --config a.js",
        "mocha --config .mocharc.yml",
        "jest --config '{\"rootDir\":\"src\"}'",
        "jest --config",
        "sh -c 'jest --config a.js'",
    ] {
        assert_eq!(read(script), None, "{script}");
    }
}
