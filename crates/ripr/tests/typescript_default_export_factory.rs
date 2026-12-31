//! RIPR-SPEC-0243 rule 23 / #20493: a method called on a receiver that a
//! factory built is reached when the factory is the module's anonymous
//! default export or its whole CommonJS export, and stays unreached when the
//! module or the test can hand back something else.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const CLASS: &str = "class Box {\n  constructor(v) { this.v = v }\n  toJSON() {\n    return this.v > 0 ? this.v : 0\n  }\n}\n";
const CHANGED: &str = "    return this.v > 0 ? this.v : 0";
const BEFORE: &str = "    return this.v > 0 ? this.v : null";

const ES_IMPORT: &str = "import box from '../src'";
const REQUIRE: &str = "const box = require('../src')";

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

fn workspace() -> Result<Workspace, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-default-export-factory-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    Ok(Workspace(root))
}

/// `(classification, related test count)` for the changed method of `Box`,
/// with `module` as `src/index.<extension>`.
fn read(extension: &str, module: &str, test: &str) -> Result<(String, usize), String> {
    let root = workspace()?;
    let path = format!("src/index.{extension}");
    write_file(&root.0, &path, module)?;
    write_file(&root.0, &format!("test/index.test.{extension}"), test)?;
    write_file(
        &root.0,
        "package.json",
        "{\"devDependencies\":{\"jest\":\"^29\"}}\n",
    )?;
    write_file(
        &root.0,
        "ripr.toml",
        "[languages]\nenabled = [\"typescript\"]\n",
    )?;
    let line = module
        .lines()
        .position(|line| line == CHANGED)
        .ok_or("the changed line is missing from the module")?
        + 1;
    write_file(
        &root.0,
        "change.diff",
        &format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{line},1 +{line},1 @@\n-{BEFORE}\n+{CHANGED}\n"
        ),
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&root.0)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&output.stderr)))?;
    let finding = value["findings"]
        .as_array()
        .and_then(|findings| findings.first())
        .ok_or_else(|| format!("expected a finding: {value}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("no classification: {finding}"))?;
    let related = finding["related_tests"].as_array().map_or(0, Vec::len);
    Ok((class.to_string(), related))
}

fn test_file(import: &str, body: &str) -> String {
    format!("{import}\ntest('toJSON', () => {{ {body} }})\n")
}

const CALL: &str = "const b = box(-1); expect(b.toJSON()).toBe(null)";

#[test]
fn default_and_whole_exported_factories_relate() -> Result<(), String> {
    let const_factory = format!("{CLASS}const box = v => new Box(v)\n");
    let rows = [
        (
            "js",
            format!("export default (v) => new Box(v)\n{CLASS}"),
            ES_IMPORT,
        ),
        (
            "js",
            format!("export default function (v) {{ return new Box(v) }}\n{CLASS}"),
            ES_IMPORT,
        ),
        (
            "js",
            format!("{const_factory}module.exports = box\n"),
            REQUIRE,
        ),
        (
            "js",
            format!("{const_factory}module.exports = box\n"),
            ES_IMPORT,
        ),
        (
            "js",
            format!("module.exports = v => new Box(v)\n{CLASS}"),
            REQUIRE,
        ),
        (
            "js",
            format!("function box(v) {{ return new Box(v) }}\n{CLASS}module.exports = box\n"),
            REQUIRE,
        ),
        (
            "ts",
            format!("{const_factory}export = box\n"),
            "import box = require('../src')",
        ),
    ];
    for (extension, module, import) in rows {
        let (class, related) = read(extension, &module, &test_file(import, CALL))?;
        assert_eq!(related, 1, "{module}{import}: {class}");
        // The test input does not sit on the changed boundary.
        assert_eq!(class, "weakly_exposed", "{module}{import}");
    }
    Ok(())
}

#[test]
fn a_module_that_can_hand_back_something_else_stays_unreached() -> Result<(), String> {
    let other = "class Other { toJSON() { return null } }\n";
    let const_factory = format!("{CLASS}const box = v => new Box(v)\n");
    let es = [
        format!("export default v => v ? new Box(v) : new Other(v)\n{CLASS}{other}"),
        format!("export default v => new Other(v)\n{CLASS}{other}"),
        format!("export default async v => new Box(v)\n{CLASS}"),
        format!("export default function* (v) {{ return new Box(v) }}\n{CLASS}"),
        format!("export default v => wrap(new Box(v))\n{CLASS}"),
        format!("export default (v, Box) => new Box(v)\n{CLASS}"),
    ];
    for module in es {
        let (class, related) = read("js", &module, &test_file(ES_IMPORT, CALL))?;
        assert_eq!((class.as_str(), related), ("no_static_path", 0), "{module}");
    }
    let commonjs = [
        format!(
            "{const_factory}module.exports = box\nif (process.env.X) {{ module.exports = () => null }}\n"
        ),
        format!("{const_factory}if (process.env.X) module.exports = box\n"),
        format!("{const_factory}module.exports = box\nexport const z = 1\n"),
        format!("{const_factory}module.exports = box\nconst m = module\nm.exports = () => null\n"),
        format!("{const_factory}module.exports = {{ box }}\n"),
        format!(
            "{const_factory}module.exports = box\nObject.defineProperty(module.exports, '__esModule', {{ value: true }})\n"
        ),
        format!("{const_factory}module.exports = v => new Other(v)\n{other}"),
        format!("{CLASS}{other}const box = v => new Other(v)\nmodule.exports = box\n"),
    ];
    for module in commonjs {
        let (class, related) = read("js", &module, &test_file(REQUIRE, CALL))?;
        // The whole export is `box` before another statement may replace it, so
        // the test may run `Box.toJSON` (#23638).
        let replaced_later = ["process.env.X) {", "m.exports", "defineProperty"]
            .iter()
            .any(|later| module.contains(later));
        let expected = if replaced_later {
            "static_unknown"
        } else {
            "no_static_path"
        };
        assert_eq!((class.as_str(), related), (expected, 0), "{module}");
    }
    let export_equals = [
        format!("{CLASS}{other}const box = v => new Other(v)\nexport = box\n"),
        format!(
            "{CLASS}function box(v) {{ return new Box(v) }}\n{{ function box() {{ return null }} }}\nexport = box\n"
        ),
        format!("{const_factory}export = box\nmodule.exports = () => null\n"),
    ];
    for module in export_equals {
        let (class, related) = read(
            "ts",
            &module,
            &test_file("import box = require('../src')", CALL),
        )?;
        assert_eq!((class.as_str(), related), ("no_static_path", 0), "{module}");
    }
    Ok(())
}

/// A CommonJS module is a sloppy script, so a function declared in a block
/// rebinds the factory's name when the block runs (Annex B.3.3): `require()`
/// then hands back the block's function and `Box.toJSON` never runs.
#[test]
fn a_rebound_commonjs_factory_name_stays_unreached() -> Result<(), String> {
    let factory = format!("{CLASS}function box(v) {{ return new Box(v) }}\n");
    let fake = "function box() { return { toJSON: () => null } }";
    let rebinds = [
        format!("{{ {fake} }}"),
        format!("if (true) {{ {fake} }}"),
        format!("if (1) {fake}"),
        format!("switch (1) {{ case 1: {fake} }}"),
        format!("label: {fake}"),
        format!("try {{ {fake} }} catch (e) {{}}"),
        "box = () => ({ toJSON: () => null })".to_string(),
        "for (box of [() => ({ toJSON: () => null })]) {}".to_string(),
        "{ var [box] = [() => ({ toJSON: () => null })] }".to_string(),
    ];
    for rebind in rebinds {
        let module = format!("{factory}{rebind}\nmodule.exports = box\n");
        let (class, related) = read("js", &module, &test_file(REQUIRE, CALL))?;
        assert_eq!((class.as_str(), related), ("no_static_path", 0), "{module}");
    }
    // A `const` factory spelled a second time is refused too.
    let module = format!(
        "{CLASS}const box = v => new Box(v)\nfunction other() {{ {fake} }}\nmodule.exports = box\n"
    );
    let (class, related) = read("js", &module, &test_file(REQUIRE, CALL))?;
    assert_eq!((class.as_str(), related), ("no_static_path", 0), "{module}");
    Ok(())
}

#[test]
fn a_destructured_test_local_over_the_factory_import_stays_unreached() -> Result<(), String> {
    let module = format!("export default v => new Box(v)\n{CLASS}");
    let body = format!("const {{ box }} = {{ box: v => ({{ toJSON: () => null }}) }}; {CALL}");
    let (class, related) = read("js", &module, &test_file(ES_IMPORT, &body))?;
    assert_eq!((class.as_str(), related), ("no_static_path", 0), "{body}");
    Ok(())
}

#[test]
fn a_test_local_that_is_not_the_module_export_stays_unreached() -> Result<(), String> {
    let module = format!("{CLASS}const box = v => new Box(v)\nmodule.exports = box\n");
    let rows = [
        test_file("const box = require('../other')", CALL),
        test_file("const { box } = require('../src')", CALL),
        test_file("const box = require('../src')\njest.mock('../src')", CALL),
        test_file(
            "let box = require('../src')\nbox = () => ({ toJSON: () => null })",
            CALL,
        ),
        test_file(REQUIRE, &format!("const box = require('../other'); {CALL}")),
        test_file(REQUIRE, &format!("function box() {{ return {{}} }} {CALL}")),
        format!(
            "{REQUIRE}\ndescribe('d', () => {{\n  const box = require('../other')\n  test('toJSON', () => {{ {CALL} }})\n}})\n"
        ),
    ];
    for test in rows {
        let (class, related) = read("js", &module, &test)?;
        assert_eq!((class.as_str(), related), ("no_static_path", 0), "{test}");
    }
    Ok(())
}

/// A default or aliased import holds another export than the one a
/// `const { box } = ...` load of the same module picks, so that load shadows
/// the import: `Box.toJSON` never runs.
#[test]
fn a_named_load_over_a_default_or_aliased_import_stays_unreached() -> Result<(), String> {
    let fake = "export const box = () => ({ toJSON: () => null })\n";
    let default_module = format!("export default v => new Box(v)\n{CLASS}{fake}");
    let aliased_module = format!("{CLASS}export const mk = v => new Box(v)\n{fake}");
    let aliased_import = "import { mk as box } from '../src'";
    let rows = [
        (&default_module, ES_IMPORT, "require('../src')"),
        (&default_module, ES_IMPORT, "await import('../src')"),
        (&aliased_module, aliased_import, "require('../src')"),
    ];
    for (module, import, load) in rows {
        let test = format!(
            "{import}\ntest('toJSON', async () => {{ const {{ box }} = {load}; {CALL} }})\n"
        );
        let (class, related) = read("js", module, &test)?;
        assert_eq!((class.as_str(), related), ("no_static_path", 0), "{test}");
    }
    // The imports themselves still reach the class method.
    for (module, import) in [
        (&default_module, ES_IMPORT),
        (&aliased_module, aliased_import),
    ] {
        let (_, related) = read("js", module, &test_file(import, CALL))?;
        assert_eq!(related, 1, "{module}{import}");
    }
    Ok(())
}

/// A function expression named like the class shadows it, so `new Box(v)`
/// inside calls the factory again and `Box.toJSON` never runs.
#[test]
fn a_factory_named_like_the_class_stays_unreached() -> Result<(), String> {
    let inline = "function Box(v) { return new Box(v) }";
    let modules = [
        (
            format!("module.exports = {inline}\n{CLASS}"),
            "no_static_path",
        ),
        // The caller walk reads `Box` in `box` by name only (#23638).
        (
            format!("{CLASS}const box = {inline}\nmodule.exports = box\n"),
            "static_unknown",
        ),
    ];
    for (module, expected) in modules {
        let (class, related) = read("js", &module, &test_file(REQUIRE, CALL))?;
        assert_eq!((class.as_str(), related), (expected, 0), "{module}");
    }
    Ok(())
}
