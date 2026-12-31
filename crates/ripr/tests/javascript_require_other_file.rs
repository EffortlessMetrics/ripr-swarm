//! #22594: a CommonJS test may load another file than the changed module
//! although the path spells its name. Its exact assertion then passes on both
//! versions of the code and is no evidence. Each layout was run with
//! `node --test` on both versions.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PARSE_JS: &str =
    "function parse(x) {\n  if (x > 2) return 1;\n  return 0;\n}\nmodule.exports = parse;\n";
const DIFF: &str = "diff --git a/lib/parse.js b/lib/parse.js
--- a/lib/parse.js
+++ b/lib/parse.js
@@ -1,5 +1,5 @@
 function parse(x) {
-  if (x > 3) return 1;
+  if (x > 2) return 1;
   return 0;
 }
 module.exports = parse;
";
const OTHER: &str = "module.exports = () => 1;\n";

struct Subject(PathBuf);

impl Drop for Subject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed condition when the test runs `setup`, requires
/// `specifier` and pins the result, beside the files of `extra`.
fn class(setup: &str, specifier: &str, extra: &[&str]) -> Result<String, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let subject = Subject(std::env::temp_dir().join(format!(
        "ripr-js-require-other-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let test = format!(
        "const test = require('node:test');\nconst assert = require('node:assert');\n{setup}const parse = require('{specifier}');\ntest('p', () => {{ assert.strictEqual(parse(3), 1); }});\n"
    );
    let mut files = vec![
        (
            "package.json",
            r#"{"name":"p","scripts":{"test":"node --test"}}"#,
        ),
        ("lib/parse.js", PARSE_JS),
        ("test/p.test.js", test.as_str()),
        ("change.diff", DIFF),
    ];
    files.extend(extra.iter().map(|path| (*path, OTHER)));
    for (name, body) in files {
        let path = subject.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, body).map_err(|e| e.to_string())?;
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(&subject.0)
        .arg("--diff")
        .arg(subject.0.join("change.diff"))
        .output()
        .map_err(|e| e.to_string())?;
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    json["findings"][0]["classification"]
        .as_str()
        .map(ToString::to_string)
        .ok_or_else(|| format!("no finding in: {json}"))
}

#[test]
fn a_require_that_loads_another_file_earns_no_credit() -> Result<(), String> {
    for (setup, specifier, extra) in [
        ("", "../lib/parse/", &["lib/parse/index.js"][..]),
        ("", "../lib/parse", &["lib/parse"]),
        (
            "require('node:module')._load = () => () => 1;\n",
            "../lib/parse",
            &[],
        ),
        (
            "const Module = require('module');\nModule._resolveFilename = () => './fake.js';\n",
            "../lib/parse",
            &[],
        ),
    ] {
        let class = class(setup, specifier, extra)?;
        if class == "exposed" {
            return Err(format!(
                "`{specifier}` after `{setup}` beside {extra:?}: {class}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_require_that_loads_the_changed_file_keeps_its_credit() -> Result<(), String> {
    for (setup, specifier, extra) in [
        ("", "../lib/parse", &[][..]),
        ("", "../lib/parse", &["lib/parse/index.js"]),
        ("", "../lib/parse.js", &["lib/parse"]),
        (
            "const Module = require('module');\nconst load = Module._load;\nModule._load = function (request) {\n  if (request === 'vscode') return {};\n  return load.apply(this, arguments);\n};\n",
            "../lib/parse",
            &[],
        ),
    ] {
        let class = class(setup, specifier, extra)?;
        if class != "exposed" {
            return Err(format!(
                "`{specifier}` after `{setup}` beside {extra:?}: {class}"
            ));
        }
    }
    Ok(())
}
