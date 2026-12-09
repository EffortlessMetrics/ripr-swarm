//! #18084: CommonJS package entries written in common aliasing forms forward
//! a class the way `module.exports = { Command }` does. A test that
//! `require('../')`s the entry and constructs `Command` runs
//! `src/command.js`, so an edited method there is not `no_static_path`. The
//! controls pin entries that must stay unlinked: a missing name, a shadowed
//! `Object`, an orphaned bare `exports`, a second `exports` write, an opaque
//! `Object.assign` argument and a twice-written name.

use super::*;

/// A class owner exported by name; line 5 (`this._name = s;`) changes.
const OWNER: &str = "class Command {\n  constructor(n) { this._name = n || ''; }\n  name(s) {\n    if (s === undefined) return this._name;\n    this._name = s;\n    return this;\n  }\n}\nexports.Command = Command;\n";
const TEST: &str = "const { Command } = require('../');\n\ntest('name set', () => {\n  const program = new Command();\n  program.name('foo');\n  expect(program.name()).toBe('foo');\n});\n";
const BIND: &str = "const { Command } = require('./src/command.js');\n";

fn class_for_entry(label: &str, entry: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"r\",\"version\":\"1.0.0\",\"main\":\"index.js\"}\n",
    )?;
    ts_write_file(&root.join("src/command.js"), OWNER)?;
    ts_write_file(&root.join("index.js"), entry)?;
    ts_write_file(&root.join("tests/direct.test.js"), TEST)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/command.js",
            &[(5, "    this._name = s;")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("{label}: expected a finding"))?;
    Ok(finding.class)
}

#[test]
fn aliased_entries_forward_the_class_to_its_tests() -> Result<(), String> {
    for (label, entry) in [
        (
            "cjs-alias-instance",
            format!(
                "{BIND}exports = module.exports = new Command();\nexports.Command = Command;\n"
            ),
        ),
        (
            "cjs-alias-object",
            format!("{BIND}exports = module.exports = {{}};\nexports.Command = Command;\n"),
        ),
        (
            "cjs-alias-assign",
            format!("{BIND}module.exports = Object.assign(new Command(), {{ Command }});\n"),
        ),
        (
            "cjs-alias-forward",
            "module.exports = require('./src/command.js');\n".to_string(),
        ),
    ] {
        let class = class_for_entry(label, &entry)?;
        if class == ExposureClass::NoStaticPath {
            return Err(format!("{label}: entry did not forward the class"));
        }
    }
    Ok(())
}

#[test]
fn entries_that_may_not_export_the_class_stay_unlinked() -> Result<(), String> {
    for (label, entry) in [
        // The entry never exports `Command`.
        (
            "cjs-alias-other-name",
            "exports = module.exports = new Command();\nexports.Other = Command;\n",
        ),
        // `Object` is a local, so `Object.assign` is not the builtin.
        (
            "cjs-alias-shadowed-object",
            "const Object = { assign: (a) => a };\nmodule.exports = Object.assign(new Command(), { Command });\n",
        ),
        // Without the rebinding, a bare `exports.NAME` lands on the orphaned
        // object.
        (
            "cjs-alias-orphaned",
            "module.exports = new Command();\nexports.Command = Command;\n",
        ),
        // A second `exports` write is not accounted for.
        (
            "cjs-alias-rewritten",
            "exports = module.exports = {};\nexports = {};\nexports.Command = Command;\n",
        ),
        // A non-literal `Object.assign` argument may hold any key.
        (
            "cjs-alias-opaque-assign",
            "const other = {};\nmodule.exports = Object.assign({}, other, { Command });\n",
        ),
        // The last literal wins, so the name written twice is not the class.
        (
            "cjs-alias-twice",
            "module.exports = Object.assign(new Command(), { Command }, { Command: 1 });\n",
        ),
    ] {
        let class = class_for_entry(label, &format!("{BIND}{entry}"))?;
        if class != ExposureClass::NoStaticPath {
            return Err(format!("{label}: expected no_static_path, got {class:?}"));
        }
    }
    Ok(())
}
