//! CommonJS and ES-module inputs to the value witnesses (#17972, #17777).
#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass, Finding};
use std::{error::Error, fs};

struct Change {
    name: &'static str,
    source: &'static str,
    before: &'static str,
    after: &'static str,
    same: &'static str,
    different: &'static str,
    reason: &'static str,
}

const ROUND: Change = Change {
    name: "scale",
    source: "function scale(x) {\n  return Math.round(x / 2);\n}\n",
    before: "Math.round",
    after: "Math.floor",
    same: "scale(4), 2",
    different: "scale(3), 2",
    reason: "rounding mode is not discriminated",
};

const PARSE: Change = Change {
    name: "safeParse",
    source: "function safeParse (text) {\n  let result\n  try {\n    result = JSON.parse(text)\n  } catch {\n    result = undefined\n  }\n  return result\n}\n",
    before: "result = undefined",
    after: "result = null",
    same: r#"safeParse('{"a":1}'), { a: 1 }"#,
    different: "safeParse('{'), undefined",
    reason: "every related test call passes valid JSON",
};

const TEST: &str = "const test = require('node:test')\nconst assert = require('node:assert')\n";

fn check(
    change: &Change,
    esm: bool,
    prefix: &str,
    extra: &str,
    assertion: &str,
) -> Result<Finding, Box<dyn Error>> {
    check_binding(change, esm, prefix, extra, assertion, None)
}

fn check_binding(
    change: &Change,
    esm: bool,
    prefix: &str,
    extra: &str,
    assertion: &str,
    owner_binding: Option<&str>,
) -> Result<Finding, Box<dyn Error>> {
    let name = change.name;
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    let (source, imports) = if esm {
        (
            change.source.replace(
                &format!("function {name}"),
                &format!("export function {name}"),
            ),
            format!(
                "import test from 'node:test'\nimport assert from 'node:assert'\nimport {{ {name} }} from '../src/safe.js'\n"
            ),
        )
    } else {
        (
            format!(
                "'use strict'\n{}module.exports = {{ {name} }}\n",
                change.source
            ),
            match owner_binding {
                Some(binding) => format!("{TEST}{binding}\n"),
                None => format!("{TEST}const {{ {name} }} = require('../src/safe.js')\n"),
            },
        )
    };
    let kind = if esm { "module" } else { "commonjs" };
    fs::write(
        root.join("package.json"),
        format!(r#"{{"type":"{kind}","scripts":{{"test":"node --test"}}}}"#),
    )?;
    let (index, old) = source
        .lines()
        .enumerate()
        .find(|(_, text)| text.contains(change.before))
        .ok_or("missing edit")?;
    let line = index + 1;
    let new = old.replace(change.before, change.after);
    fs::write(root.join("src/safe.js"), source.replace(old, &new))?;
    fs::write(
        root.join("change.diff"),
        format!(
            "diff --git a/src/safe.js b/src/safe.js\n--- a/src/safe.js\n+++ b/src/safe.js\n@@ -{line} +{line} @@\n-{old}\n+{new}\n"
        ),
    )?;
    fs::write(
        root.join("test/safe.test.js"),
        format!(
            "{prefix}{imports}{extra}\ntest('result', () => {{\n  assert.deepStrictEqual({assertion})\n}})\n"
        ),
    )?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.to_path_buf(),
            diff_file: Some(root.join("change.diff")),
            ..CheckInput::default()
        },
        &config,
    )?;
    assert_eq!(report.findings.len(), 1, "{name}");
    report
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| "missing finding".into())
}

#[test]
fn strict_commonjs_sees_the_same_inputs_as_esm() -> Result<(), Box<dyn Error>> {
    for change in [
        ROUND,
        PARSE,
        Change {
            name: "plural",
            source: "function plural(n) {\n  return `${n} item${n === 1 ? \"\" : \"s\"}`;\n}\n",
            before: "n === 1",
            after: "n <= 1",
            same: "plural(2), '2 items'",
            different: "plural(0), '0 items'",
            reason: "two comparisons treat alike",
        },
        Change {
            name: "price",
            source: "const FLAT = 499;\nfunction shipping(n) {\n  return n >= 5000 ? 0 : FLAT;\n}\nfunction price(subtotal, fee) {\n  return subtotal + fee + shipping(subtotal) + FLAT;\n}\n",
            before: " + fee",
            after: "",
            same: "price(6000, 0), 6499",
            different: "price(6000, 5), 6504",
            reason: "additive term `fee`, which is 0",
        },
    ] {
        for (esm, prefix) in [
            (true, ""),
            (false, ""),
            (false, "'use strict'\n"),
            (false, "\"use strict\";\n"),
        ] {
            let miss = check(&change, esm, prefix, "", change.same)?;
            assert_eq!(miss.class, ExposureClass::WeaklyExposed, "{}", change.name);
            assert!(
                miss.missing
                    .iter()
                    .any(|message| message.contains(change.reason)),
                "{:?}",
                miss.missing
            );
            let hit = check(&change, esm, prefix, "", change.different)?;
            assert_eq!(hit.class, ExposureClass::Exposed, "{}", change.name);
        }
    }
    Ok(())
}

#[test]
fn let_var_and_member_commonjs_sees_the_same_inputs_as_esm() -> Result<(), Box<dyn Error>> {
    for change in [ROUND, PARSE] {
        let name = change.name;
        for binding in [
            format!("let {{ {name} }} = require('../src/safe.js')"),
            format!("var {{ {name} }} = require('../src/safe.js')"),
            format!("const {name} = require('../src/safe.js').{name}"),
            format!("let {name} = require('../src/safe.js').{name}"),
            format!("var {name} = require('../src/safe.js').{name}"),
            format!("let {{ {name} }} = require('../src/safe.js');"),
        ] {
            let miss = check_binding(&change, false, "", "", change.same, Some(&binding))?;
            assert_eq!(miss.class, ExposureClass::WeaklyExposed, "{binding}");
            assert!(
                miss.missing
                    .iter()
                    .any(|message| message.contains(change.reason)),
                "{binding} {:?}",
                miss.missing
            );
            let hit = check_binding(&change, false, "", "", change.different, Some(&binding))?;
            assert_eq!(hit.class, ExposureClass::Exposed, "{binding}");
        }
    }
    Ok(())
}

#[test]
fn unrecorded_let_var_and_member_spellings_still_refuse_the_witness() -> Result<(), Box<dyn Error>>
{
    for binding in [
        "const scale = require('../src/safe.js')['scale']",
        "  let { scale } = require('../src/safe.js')",
    ] {
        let finding = check_binding(&ROUND, false, "", "", ROUND.same, Some(binding))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{binding}");
    }
    Ok(())
}

#[test]
fn expressions_and_other_loader_uses_still_refuse_the_witness() -> Result<(), Box<dyn Error>> {
    for (prefix, extra) in [
        ("'use strict'.toString()\n", ""),
        ("'use strict'\n.toString()\n", ""),
        ("'use strict'\n[0]\n", ""),
        ("'use strict'\n+ 1\n", ""),
        ("'use strict'; require('../src/safe.js').scale(3)\n", ""),
        ("", "'use strict'\n"),
        ("'use strict'\n", "scale(3)\n"),
        (
            "'use strict'\n",
            "const other = require('../src/' + 'safe.js')\n",
        ),
        (
            "'use strict'\n",
            "const value = require('../src/safe.js').scale(3)\n",
        ),
    ] {
        let finding = check(&ROUND, false, prefix, extra, ROUND.same)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{prefix}{extra}");
    }
    Ok(())
}
