//! The project folder opened through a symlink (#23579).

use super::*;

#[test]
fn a_test_that_loads_the_linked_project_folder_reaches_the_owner() -> Result<(), String> {
    let class = |label: &str, load: &str, main: &str| -> Result<ExposureClass, String> {
        let parent = ts_unique_tempdir(label)?;
        let owner = "function wide(n) {\n  return n + 1;\n}\nmodule.exports = wide;\n";
        let manifest =
            format!(r#"{{"name":"wide","main":"{main}","devDependencies":{{"jest":"^29.0.0"}}}}"#);
        let test = format!(
            "const wide = require(\"{load}\");\ntest(\"wide\", () => {{\n  expect(wide(1)).toBe(2);\n}});\n"
        );
        for (path, source) in [
            ("real/package.json", manifest.as_str()),
            ("real/index.js", owner),
            ("real/test/wide.test.js", &test),
            ("elsewhere/index.js", owner),
        ] {
            ts_write_file(&parent.join(path), source)?;
        }
        let link = |to: &str, at: &str| {
            std::os::unix::fs::symlink(parent.join(to), parent.join(at))
                .map_err(|error| format!("{label}: {error}"))
        };
        link("real", "opened")?;
        link("elsewhere", "real/linked")?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(parent.join("opened")),
            &OraclePolicy::default(),
            &[changed_with_lines("index.js", &[(2, "  return n + 1;")])],
        );
        let _ = std::fs::remove_dir_all(&parent);
        let found = result?.findings.into_iter().next();
        Ok(found
            .ok_or_else(|| format!("{label}: expected a finding"))?
            .class)
    };
    let reached = ExposureClass::Exposed;
    assert_eq!(class("linked-root-file", "../index", "index.js")?, reached);
    assert_eq!(class("linked-root-dots", "..", "index.js")?, reached);
    assert_eq!(class("linked-root-slash", "../", "./index.js")?, reached);
    // A link below the root is not followed to another copy.
    let below = class("linked-root-below", "../linked", "index.js")?;
    assert_eq!(below, ExposureClass::NoStaticPath);
    Ok(())
}
