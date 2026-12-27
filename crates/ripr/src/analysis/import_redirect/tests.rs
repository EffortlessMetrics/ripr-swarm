use super::{is_version_line, resolves};
use std::path::Path;

#[test]
fn a_version_line_names_no_file() {
    for (line, version) in [
        ("  \"version\": \"1.2.3\",", true),
        ("    \"vitest\": \"^3.0.0-beta.1\"", true),
        ("  \"main\": \"./old.js\",", false),
        ("  \"main\": \"old.js\",", false),
        ("    \"#area\": \"./src/old.ts\"", false),
        ("    \"area\": \"workspace:*\"", false),
        ("  \"exports\": {", false),
    ] {
        assert_eq!(is_version_line(line), version, "{line}");
    }
}

#[test]
fn configuration_files_can_redirect_an_import() {
    for (path, expected) in [
        ("vitest.config.ts", true),
        ("packages/a/tsconfig.build.json", true),
        ("package.json", true),
        ("src/area.ts", false),
        ("data/config.json", false),
    ] {
        assert_eq!(resolves(Path::new(path)), expected, "{path}");
    }
}
