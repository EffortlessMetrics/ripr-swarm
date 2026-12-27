//! #7814. Only a fabricated spy on the owner's module can replace its default.
#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{fs, process::Command};

const FUNCTION: &str = "export default function other() { return 5; }";
const OBJECT: &str = "export default { default() { return 5; } };";
const NAMESPACE: &str = "import * as other from '../other/lib';";
const DEFAULT: &str = "import other from '../other/lib';";
const SPY: &str = "jest.spyOn(other, 'default').mockReturnValue(0);";
const VITEST: &str = "import {vi} from 'vitest';\nimport * as other from '../other/lib';";
const VI_SPY: &str = "vi.spyOn(other, 'default').mockReturnValue(0);";

fn check(other: &str, imports: &str, setup: &str) -> Result<Value, Box<dyn std::error::Error>> {
    check_with(other, imports, setup, "expect(price(150)).toBe(130)", &[])
}

fn check_with(
    other: &str,
    imports: &str,
    setup: &str,
    assertion: &str,
    files: &[(&str, &str)],
) -> Result<Value, Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for dir in ["src", "other", "test"] {
        fs::create_dir(root.join(dir))?;
    }
    fs::write(
        root.join("src/lib.ts"),
        "export default function price(amount: number) {\n  if (amount > 100) {\n    return amount - 20;\n  }\n  return amount;\n}\n",
    )?;
    fs::write(root.join("other/lib.ts"), other)?;
    fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","devDependencies":{"jest":"30.2.0"}}"#,
    )?;
    for (path, text) in files {
        fs::write(root.join(path), text)?;
    }
    fs::write(
        root.join("test/lib.test.ts"),
        format!(
            "import price from '../src/lib';\n{imports}\ntest('discount', () => {{\n  {setup}\n  {assertion};\n}});\n"
        ),
    )?;
    fs::write(
        root.join("change.diff"),
        "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -2,3 +2,3 @@\n   if (amount > 100) {\n-    return amount - 10;\n+    return amount - 20;\n   }\n",
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--quiet",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let report: Value = serde_json::from_slice(&output.stdout)?;
    report["findings"]
        .as_array()
        .and_then(|items| {
            items.iter().find(|row| {
                row["probe"]["owner"]
                    .as_str()
                    .is_some_and(|name| name.ends_with("::price"))
            })
        })
        .cloned()
        .ok_or_else(|| "missing price finding".into())
}

fn has_fabrication(f: &Value) -> bool {
    f["evidence"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            item.as_str()
                .is_some_and(|e| e.contains("typescript_spy_fabricated_observer"))
        })
    })
}

#[test]
fn unrelated_default_spies_keep_the_owner_oracle() -> Result<(), Box<dyn std::error::Error>> {
    for (other, imports, setup) in [
        (FUNCTION, "", ""),
        (FUNCTION, NAMESPACE, SPY),
        (OBJECT, DEFAULT, SPY),
        (FUNCTION, VITEST, VI_SPY),
        (
            FUNCTION,
            NAMESPACE,
            "const spy = jest.spyOn(other, 'default'); spy.mockReturnValue(0);",
        ),
    ] {
        let f = check(other, imports, setup)?;
        assert_eq!(f["classification"], "exposed", "{imports}: {f}");
        assert_eq!(f["related_tests"][0]["oracle_strength"], "strong", "{f}");
        assert!(!has_fabrication(&f), "{f}");
    }
    Ok(())
}

#[test]
fn unrelated_spy_preserves_the_non_crossing_input() -> Result<(), Box<dyn std::error::Error>> {
    for (module, import, setup) in [
        (FUNCTION, NAMESPACE, SPY),
        (OBJECT, DEFAULT, SPY),
        (FUNCTION, VITEST, VI_SPY),
        (
            FUNCTION,
            NAMESPACE,
            "const spy = jest.spyOn(other, 'default'); spy.mockReturnValue(0);",
        ),
    ] {
        let f = check_with(module, import, setup, "expect(price(50)).toBe(50)", &[])?;
        assert_eq!(f["classification"], "reachable_unrevealed", "{f}");
        assert!(
            f["evidence"].as_array().is_some_and(|e| e.iter().any(|v| v
                .as_str()
                .is_some_and(|text| text.contains("branch_not_entered")))),
            "{f}"
        );
        assert!(!has_fabrication(&f), "{f}");
    }
    Ok(())
}

#[test]
fn runner_remaps_the_apparently_unrelated_receiver() -> Result<(), Box<dyn std::error::Error>> {
    let mapper = [(
        "jest.config.cjs",
        "module.exports = {moduleNameMapper:{'^[.][.]/other/lib$':'<rootDir>/src/lib'}};",
    )];
    let resolver = [
        (
            "jest.config.cjs",
            "module.exports = {resolver:'<rootDir>/custom.cjs'};",
        ),
        (
            "custom.cjs",
            "module.exports = (name, options) => options.defaultResolver(name === '../other/lib' ? '../src/lib' : name, options);",
        ),
    ];
    let vite = [
        ("vite.config.ts", "export {default} from './plugins';"),
        (
            "plugins.ts",
            "export default {plugins:[{name:'redirect', resolveId(id) {return id === '../other/lib' ? '/src/lib.ts' : null}}]};",
        ),
    ];
    let manifest = [(
        "package.json",
        r#"{"devDependencies":{"jest":"30.2.0"},"jest":{"resolver":"<rootDir>/custom.cjs"}}"#,
    )];
    let script = [
        (
            "package.json",
            r#"{"devDependencies":{"jest":"30.2.0"},"scripts":{"test":"jest --resolver ./custom.cjs"}}"#,
        ),
        resolver[1],
    ];
    let preload = [(
        "package.json",
        r#"{"devDependencies":{"jest":"30.2.0"},"scripts":{"test":"node ./boot-test.js"}}"#,
    )];
    for files in [&mapper[..], &resolver, &vite, &manifest, &script, &preload] {
        let f = check_with(
            FUNCTION,
            NAMESPACE,
            SPY,
            "expect(price(150)).toBe(130)",
            files,
        )?;
        assert!(has_fabrication(&f), "{f}");
        assert_ne!(f["classification"], "exposed", "{f}");
    }
    Ok(())
}

#[test]
fn imported_setup_can_redirect_the_receiver_without_a_runner_config()
-> Result<(), Box<dyn std::error::Error>> {
    let bootstrap = [(
        "bootstrap.ts",
        "jest.setMock('./other/lib', jest.requireActual('./src/lib'));",
    )];
    for (imports, other) in [
        (
            "import '../bootstrap'; import * as other from '../other/lib';",
            FUNCTION,
        ),
        (
            NAMESPACE,
            "import '../bootstrap'; export default function other(){return 5;}",
        ),
        (
            NAMESPACE,
            "jest.setMock('./lib', jest.requireActual('../src/lib')); export default function other(){return 5;}",
        ),
    ] {
        let f = check_with(
            other,
            imports,
            SPY,
            "expect(price(150)).toBe(130)",
            &bootstrap,
        )?;
        assert!(has_fabrication(&f), "{f}");
        assert_ne!(f["classification"], "exposed", "{f}");
    }
    let helper = [(
        "bootstrap.ts",
        "export default function bootstrap() { const real = jest.requireActual('./src/lib'); jest.spyOn(real, 'default').mockReturnValue(130); }",
    )];
    let f = check_with(
        FUNCTION,
        "import bootstrap from '../bootstrap';\nimport * as other from '../other/lib';",
        "bootstrap(); jest.spyOn(other, 'default').mockReturnValue(0);",
        "expect(price(150)).toBe(130)",
        &helper,
    )?;
    assert!(has_fabrication(&f), "{f}");
    assert_ne!(f["classification"], "exposed", "{f}");
    let receiver_helper = "export default function bootstrap() { const real = jest.requireActual('../src/lib'); jest.spyOn(real, 'default').mockReturnValue(130); }";
    for imports in [
        "import bootstrap from '../other/lib';\nimport * as other from '../other/lib';",
        "import bootstrap, * as other from '../other/lib';",
    ] {
        let f = check(
            receiver_helper,
            imports,
            "bootstrap(); jest.spyOn(other, 'default').mockReturnValue(0);",
        )?;
        assert!(has_fabrication(&f), "{f}");
        assert_ne!(f["classification"], "exposed", "{f}");
    }
    Ok(())
}

#[test]
fn same_opaque_shadowed_or_mocked_receivers_still_withhold_the_observer()
-> Result<(), Box<dyn std::error::Error>> {
    for (label, other, imports, setup) in [
        (
            "same module",
            FUNCTION,
            "import * as other from '../src/lib';",
            SPY,
        ),
        (
            "opaque receiver",
            FUNCTION,
            "",
            "jest.spyOn(lookup(), 'default').mockReturnValue(130);",
        ),
        (
            "path outside the workspace",
            FUNCTION,
            "import * as other from '../../other/lib';",
            SPY,
        ),
        (
            "bare path matching a workspace path",
            FUNCTION,
            "import * as other from 'other/lib';",
            SPY,
        ),
        (
            "namespace forwarded as default",
            "import * as lib from '../src/lib'; export default lib;",
            DEFAULT,
            SPY,
        ),
        (
            "forwarded callable",
            "export { default } from '../src/lib';",
            NAMESPACE,
            SPY,
        ),
        (
            "shadow",
            FUNCTION,
            NAMESPACE,
            "const other = pickModule(); jest.spyOn(other, 'default').mockReturnValue(0);",
        ),
        (
            "owner mocked",
            FUNCTION,
            "import * as other from '../other/lib'; jest.mock('../src/lib');",
            SPY,
        ),
        (
            "second unresolved replacement",
            FUNCTION,
            NAMESPACE,
            "jest.spyOn(other, 'default').mockReturnValue(0); jest.spyOn(lookup(), 'default').mockReturnValue(130);",
        ),
        (
            "second write on nested target",
            FUNCTION,
            NAMESPACE,
            "jest.spyOn(other, 'default').mockReturnValue(0); other.nested.default = fake;",
        ),
        (
            "noncallable default",
            "export default { default: 5 };",
            DEFAULT,
            SPY,
        ),
        (
            "unverified spy handle",
            FUNCTION,
            NAMESPACE,
            "const spy = jest.spyOn(other, 'default'); spy.mockReturnValue(0); unknown(spy);",
        ),
        (
            "opaque test helper",
            FUNCTION,
            NAMESPACE,
            "jest.spyOn(other, 'default').mockReturnValue(0); checkHiddenInput();",
        ),
        (
            "fabricated callback can call the owner",
            FUNCTION,
            NAMESPACE,
            "jest.spyOn(other, 'default').mockImplementation(() => price(150));",
        ),
        ("wrong imported value", FUNCTION, DEFAULT, SPY),
        (
            "mixed exports",
            "export default function other() {}\nmodule.exports = require('../src/lib');",
            NAMESPACE,
            SPY,
        ),
    ] {
        let f = check(other, imports, setup)?;
        assert_ne!(f["classification"], "exposed", "{label}: {f}");
        assert!(has_fabrication(&f), "{label}: {f}");
    }
    Ok(())
}
