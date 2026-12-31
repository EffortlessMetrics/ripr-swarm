use super::*;

const ROOTS: [&str; 1] = ["/work/repo"];

fn runs(config: &str, file: &str) -> Option<bool> {
    let source = format!("module.exports = {{ {config} }};\n");
    let selection = js_selection(Path::new("jest.config.js"), &source)?;
    let roots = ROOTS.map(str::to_string);
    Some(may_run(&selection, "", file, &roots))
}

#[test]
fn a_readable_config_bounds_the_run() {
    for (config, file, expected) in [
        ("", "test/m.test.js", true),
        ("", "src/__tests__/m.js", true),
        ("", "test/m.js", false),
        ("testMatch: ['**/*.check.js']", "test/m.check.js", true),
        ("testMatch: ['**/*.check.js']", "test/m.test.js", false),
        (
            "testMatch: ['<rootDir>/unit/**/*.js']",
            "test/m.test.js",
            false,
        ),
        (
            "testPathIgnorePatterns: ['/test/']",
            "test/m.test.js",
            false,
        ),
        ("testPathIgnorePatterns: ['/test/']", "unit/m.test.js", true),
        (
            "testPathIgnorePatterns: ['<rootDir>/test/']",
            "test/m.test.js",
            false,
        ),
        (
            "testPathIgnorePatterns: ['<rootDir>/test/']",
            "unit/test/m.test.js",
            true,
        ),
        (
            "modulePathIgnorePatterns: ['<rootDir>/test']",
            "test/m.test.js",
            false,
        ),
        ("roots: ['<rootDir>/unit', 'src']", "test/m.test.js", false),
        ("roots: ['<rootDir>/unit', 'src']", "src/m.test.js", true),
        ("roots: ['<rootDir>']", "test/m.test.js", true),
        ("preset: 'ts-jest', roots: ['src']", "test/m.test.js", false),
    ] {
        assert_eq!(runs(config, file), Some(expected), "{config} {file}");
    }
}

#[test]
fn an_unreadable_config_is_refused() {
    for config in [
        "testRegex: 'unit'",
        "projects: ['packages/*']",
        "rootDir: '..'",
        "preset: '@acme/jest'",
        "...base",
        "['test' + 'Match']: []",
        "testMatch: [pattern]",
        "testMatch: []",
        "testMatch: ['!**/unit/**']",
        "roots: ['../other']",
        "roots: ['<rootDir>/{a,b}']",
        "roots: ['a'], roots: ['b']",
    ] {
        assert_eq!(runs(config, "test/m.test.js"), None, "{config}");
    }
    let rewritten = "const config = {};\nconfig.roots = ['test'];\nmodule.exports = config;\n";
    assert_eq!(js_selection(Path::new("jest.config.js"), rewritten), None);
}

#[test]
fn only_a_literal_ignore_expression_is_read() {
    let file = "packages/a/test/m.test.js";
    let ignored = |pattern: &str| ignores(pattern, file, "test/m.test.js", true);
    for pattern in [
        "/test/",
        "packages/a",
        "/packages/a/.*",
        "m\\.test\\.js$",
        "m.test.js",
        "<rootDir>/test/",
        "^<rootDir>/test/m",
    ] {
        assert!(ignored(pattern), "{pattern}");
    }
    for pattern in [
        "/unit/",
        "test$",
        "<rootDir>/packages/",
        "(unit|e2e)",
        "/te[a-z]+/",
        "\\btest",
        "^/packages",
        "<rootDir>",
        "/",
        "",
    ] {
        assert!(!ignored(pattern), "{pattern}");
    }
    // A checkout path that is itself an expression changes the match.
    assert!(!ignores("<rootDir>/test/", file, "test/m.test.js", false));
}

/// On Windows the canonical root starts with `\\?\` and the temporary folder
/// often has a short name with `~`. Neither may switch off `<rootDir>`.
#[test]
fn a_windows_checkout_path_reads_root_dir_patterns() -> Result<(), String> {
    use crate::analysis::language::typescript::runner_test_exclude::canonical_spelling;

    let canonical = format!(r"\\?\{}:\work\my repo", 'D');
    let spelled = canonical_spelling(Path::new(&canonical), true);
    assert_eq!(spelled, "D:/work/my repo");
    let source = "module.exports = { modulePathIgnorePatterns: ['<rootDir>/test/'] };\n";
    let selection = js_selection(Path::new("jest.config.js"), source)
        .ok_or_else(|| "the config is readable".to_string())?;
    let run = |root: &str, file: &str| may_run(&selection, "", file, &[root.to_string()]);
    for root in [spelled.as_str(), "D:/work/MYREPO~1"] {
        assert!(!run(root, "test/m.test.js"), "{root}");
        assert!(run(root, "unit/m.test.js"), "{root}");
    }
    // A character with a meaning in an expression still leaves the file in.
    assert!(run("/work/repo(1)", "test/m.test.js"));
    Ok(())
}
