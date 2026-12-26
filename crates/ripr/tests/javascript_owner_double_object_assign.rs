//! RIPR-SPEC-0243 / #17990: a CommonJS test file that swaps the changed
//! function through `Object.assign`, the module table or the loader runs the
//! substitute, so no owner-call relation is credited through that file.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER_NEW: &str = "function price(q) {\n  return q * 4;\n}\nmodule.exports = { price };\n";
const DIFF: &str = "diff --git a/lib/calc.js b/lib/calc.js\n--- a/lib/calc.js\n+++ b/lib/calc.js\n@@ -1,4 +1,4 @@\n function price(q) {\n-  return q * 3;\n+  return q * 4;\n }\n module.exports = { price };\n";
const HEAD: &str = "const test = require('node:test');\nconst assert = require('node:assert');\n";
const REQUIRE: &str = "const calc = require('../lib/calc');\n";
const TEST: &str = "test('price', () => {\n  assert.strictEqual(calc.price(2), 6);\n});\n";
const LIMITATION: &str = "typescript_limitation: typescript_spy_fabricated_observer";

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The class of the one finding, and whether it names the replaced-owner
/// limitation, for a test file made of the runner requires and `rest`.
fn read(rest: &str) -> Result<(String, bool), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-js-owner-double-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"name":"calc","version":"1.0.0","scripts":{"test":"node --test"}}"#,
    )?;
    write_file(root, "lib/calc.js", OWNER_NEW)?;
    write_file(root, "test/calc.test.js", &format!("{HEAD}{rest}"))?;
    write_file(root, "change.diff", DIFF)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed owner: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    // Fixture construction: the changed statement is the return on line 2 of
    // the `price` owner.
    assert_eq!(finding["probe"]["file"], "lib/calc.js", "{finding}");
    assert_eq!(finding["probe"]["line"], 2, "{finding}");
    assert_eq!(
        finding["probe"]["owner"], "javascript:lib/calc.js::price",
        "{finding}"
    );
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("missing class: {finding}"))?;
    let limited = finding["evidence"]
        .as_array()
        .ok_or_else(|| format!("missing evidence: {finding}"))?
        .iter()
        .filter_map(Value::as_str)
        .any(|line| line.starts_with(LIMITATION));
    Ok((class.to_string(), limited))
}

fn withheld() -> (String, bool) {
    ("weakly_exposed".to_string(), true)
}

fn exposed() -> (String, bool) {
    ("exposed".to_string(), false)
}

#[test]
fn object_assign_onto_the_required_module_withholds_the_relation() -> Result<(), String> {
    for swap in [
        "Object.assign(calc, { price: () => 6 });\n",
        "Object.assign(calc, { price() { return 6; } });\n",
        "const fakes = { price: () => 6 };\nObject.assign(calc, fakes);\n",
        "Object.assign(calc, { ...{ price: () => 6 } });\n",
    ] {
        assert_eq!(
            read(&format!("{REQUIRE}{swap}{TEST}"))?,
            withheld(),
            "{swap}"
        );
    }
    Ok(())
}

#[test]
fn a_module_table_or_loader_write_withholds_the_relation() -> Result<(), String> {
    let table = format!(
        "require.cache[require.resolve('../lib/calc')] = {{ exports: {{ price: () => 6 }} }};\n{REQUIRE}{TEST}"
    );
    assert_eq!(read(&table)?, withheld(), "{table}");
    let loader = format!(
        "const Module = require('node:module');\nconst real = Module.prototype.require;\nModule.prototype.require = function (id) {{\n  return id === '../lib/calc' ? {{ price: () => 6 }} : real.call(this, id);\n}};\n{REQUIRE}{TEST}"
    );
    assert_eq!(read(&loader)?, withheld(), "{loader}");
    Ok(())
}

/// #21706: a table key that cannot name `lib/calc` leaves the real `price`
/// running.
#[test]
fn a_table_write_under_an_unrelated_key_stays_exposed() -> Result<(), String> {
    let inside = |body: &str| {
        format!(
            "{REQUIRE}test('price', () => {{\n  {body}\n  assert.strictEqual(calc.price(2), 6);\n}});\n"
        )
    };
    for body in [
        "require.cache['unrelated-fake-key'] = { exports: 1 };",
        "require.cache[\"./calculator.js\"] = { exports: 1 };",
        "require.cache[`node_modules/other`] = { exports: 1 };",
        "const fakeName = 'fake-plugin';\n  require.cache[fakeName] = { exports: 1 };\n  assert.ok(fakeName);",
    ] {
        let rest = inside(body);
        assert_eq!(read(&rest)?, exposed(), "{rest}");
    }
    Ok(())
}

#[test]
fn a_table_key_that_may_name_the_owner_module_withholds_the_relation() -> Result<(), String> {
    for swap in [
        "require.cache['../lib/calc'] = { exports: {} };\n",
        "require.cache['lib/Calc.js'] = { exports: {} };\n",
        "require.cache['/srv/app/index.js'] = { exports: {} };\n",
        "require.cache[__dirname + '/../lib/calc.js'] = { exports: {} };\n",
        "require.cache[require('node:path').join(__dirname, '../lib/calc.js')] = { exports: {} };\n",
        "require.cache[`${__dirname}/../lib/calc.js`] = { exports: {} };\n",
        "let key = 'fake';\nrequire.cache[key] = { exports: {} };\n",
        "const key = '../lib/calc';\nrequire.cache[key] = { exports: {} };\n",
        "const key = 'fake';\nfor (const key of [require.resolve('../lib/calc')]) {\n  require.cache[key] = { exports: {} };\n}\n",
        "require.cache[process.env.TARGET] = { exports: {} };\n",
        "const Module = require('node:module');\nModule._resolveFilename = () => 'fake';\nrequire.cache['fake'] = { exports: {} };\n",
    ] {
        let rest = format!("{swap}{REQUIRE}{TEST}");
        assert_eq!(read(&rest)?, withheld(), "{rest}");
    }
    Ok(())
}

/// #21706: a resolver or loader hook, or any reach into the table other than
/// a subscript write or `delete`, can put the substitute under the owner
/// whatever the written key is.
#[test]
fn an_unrelated_key_beside_a_hook_or_another_table_use_withholds() -> Result<(), String> {
    const FAKE: &str = "require.cache['fake'] = { exports: { price: () => 6 } };\n";
    const MODULE: &str = "const Module = require('node:module');\n";
    for swap in [
        "sinon.stub(Module, '_resolveFilename').callsFake(() => 'fake');\n",
        "require('node:test').mock.method(Module, '_resolveFilename', () => 'fake');\n",
        "Module['_findPath'] = () => 'fake';\n",
        "Module._load = (request) => request.endsWith('calc') ? require.cache['fake'].exports : null;\n",
        "Module['_load'] = () => null;\n",
        "Module.registerHooks({ resolve: () => ({ url: 'fake' }) });\n",
        "Module.register('./hooks.mjs');\n",
        "Module._extensions['.js'] = () => null;\n",
        "require.extensions['.js'] = () => null;\n",
        "Module._pathCache['x'] = 'fake';\n",
        "Module._cache[require.resolve('../lib/calc')] = require.cache['fake'];\n",
        "Module._cache[require.resolve('../lib/calc')] = { exports: {} };\n",
        "require.cache[require.resolve('../lib/calc')] = { exports: {} };\n",
        "require.cache[require.resolve('../lib/calc')].exports = { price: () => 6 };\n",
        "const table = require.cache;\ntable[require.resolve('../lib/calc')] = { exports: {} };\n",
        "const { cache } = require;\ncache[require.resolve('../lib/calc')] = { exports: {} };\n",
        "const load = require;\nload.cache[load.resolve('../lib/calc')] = { exports: {} };\n",
        "require['cache'][require.resolve('../lib/calc')] = { exports: {} };\n",
        "const rq = Module.createRequire(__filename);\nrq.cache[require.resolve('../lib/calc')] = { exports: {} };\n",
        "const own = { load: Module.createRequire(__filename) };\nown.load.cache[require.resolve('../lib/calc')] = { exports: {} };\n",
        "Module.createRequire(__filename)['cache'][require.resolve('../lib/calc')] = { exports: {} };\n",
        "const { cache } = Module.createRequire(__filename);\ncache[require.resolve('../lib/calc')] = { exports: {} };\n",
        "Object.assign(require.cache, fakes);\n",
        "require.cache = { ...fakes };\n",
        // fastify's `plugin.test.js` also saves, blanks and restores the
        // table. That is another use of it, so the file stays withheld.
        "const saved = require.cache;\nrequire.cache = undefined;\nrequire.cache = saved;\n",
    ] {
        let rest = format!("{MODULE}{FAKE}{swap}{REQUIRE}{TEST}");
        assert_eq!(read(&rest)?, withheld(), "{rest}");
    }
    Ok(())
}

#[test]
fn unrelated_writes_and_deletes_alone_stay_exposed() -> Result<(), String> {
    for swap in [
        "const expectedPluginName = 'fastify-plugin-name';\nrequire.cache[expectedPluginName] = { exports: () => 1 };\n",
        "require.cache['fake'] = { exports: 1 };\ndelete require.cache['fake'];\ndelete require.cache[require.resolve('../lib/calc')];\n",
        "const Module = require('node:module');\nModule._cache['fake'] = { exports: 1 };\nrequire.cache['fake'] = { exports: 1 };\ndelete Module._cache['fake'];\n",
        "const cache = new Map();\ncache.set('page_loaded', 1);\nrequire.cache['fake'] = { exports: 1 };\n",
    ] {
        let rest = format!("{swap}{REQUIRE}{TEST}");
        assert_eq!(read(&rest)?, exposed(), "{rest}");
    }
    Ok(())
}

#[test]
fn other_members_targets_and_table_deletes_stay_exposed() -> Result<(), String> {
    // Controls: the real `price` still runs in each of these.
    for rest in [
        format!("{REQUIRE}{TEST}"),
        format!("{REQUIRE}Object.assign(calc, {{ other: () => 6 }});\n{TEST}"),
        format!(
            "{REQUIRE}const opts = Object.assign({{}}, {{ price: 1 }}, {{ q: 2 }});\ntest('price', () => {{\n  assert.strictEqual(calc.price(opts.q), 6);\n}});\n"
        ),
        format!(
            "const state = {{ price: 0 }};\n{REQUIRE}Object.assign(state, {{ price: 5 }});\n{TEST}"
        ),
        format!("delete require.cache[require.resolve('../lib/calc')];\n{REQUIRE}{TEST}"),
        format!("{REQUIRE}// Object.assign(calc, {{ price: () => 6 }});\n{TEST}"),
        // A string or template that spells a table or loader write is not one.
        format!("const example = \"require.cache[id] = stub\";\n{REQUIRE}{TEST}"),
        format!("const note = `Module.prototype.require = fake`;\n{REQUIRE}{TEST}"),
        "const { price } = require('../lib/calc');\ntest('price', () => {\n  assert.strictEqual(price(2), 6);\n});\n".to_string(),
    ] {
        assert_eq!(read(&rest)?, exposed(), "{rest}");
    }
    Ok(())
}
