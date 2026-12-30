use super::*;

#[test]
fn a_script_runs_the_files_it_names_with_the_config_ripr_read() {
    for (script, runs) in [
        ("vitest", true),
        ("vitest run --reporter verbose", true),
        ("tsc && npx vitest run", true),
        ("vitest run test/a.test.ts", true),
        ("vitest run test/", true),
        ("jest 'test/.*\\.ts$'", true),
        ("vitest run --config ./vitest.config.ts", true),
        ("vitest run test/b.test.ts", false),
        ("eslint . && vitest run other/", false),
        ("vitest run --config ./custom.ts", false),
        ("jest -c custom.js", false),
        ("jest --config=custom.js", false),
        ("jest --setupFiles ./setup.js", false),
        ("vitest --root packages/a", false),
        ("mocha --config custom.js", true),
    ] {
        let read = |config: &Path| config == Path::new("vitest.config.ts");
        assert_eq!(
            script_runs(script, "test/a.test.ts", read),
            runs,
            "{script}"
        );
    }
}
