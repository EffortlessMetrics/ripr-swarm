//! A class exported by name and as `default` too (#23428).

use super::*;

const CART: &str = "class Cart {\n  total(sum: number): number {\n    return sum - 10;\n  }\n}\n";

/// The verdict on a change in `Cart.total`, tested through `import`.
fn class_of(label: &str, source: &str, import: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/cart.ts"), source)?;
    ts_write_file(
        &root.join("src/index.ts"),
        "export { default as Shop } from \"./cart\";\n",
    )?;
    let test = format!(
        "import {{ expect, test }} from \"vitest\";\n{import}\ntest(\"rebate\", () => {{\n  const cart = new Shop();\n  expect(cart.total(110)).toBe(100);\n}});\n"
    );
    ts_write_file(&root.join("tests/cart.test.ts"), &test)?;
    let new_line = "    return sum - 10;";
    let line = source.lines().position(|text| text == new_line);
    let line = line.ok_or_else(|| format!("{label}: changed line absent"))? + 1;
    let changed = |text: &str| crate::analysis::diff::ChangedLine {
        line,
        text: text.to_string(),
        new_side_line: line,
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/cart.ts"),
            added_lines: vec![changed(new_line)],
            removed_lines: vec![changed("    return sum - 20;")],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    let found = result?.findings.into_iter().next();
    found
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

#[test]
fn a_class_with_both_exports_is_reached_through_either() -> Result<(), String> {
    let exported = format!("export {CART}");
    for (label, source) in [
        ("dual-default", format!("{exported}export default Cart;\n")),
        (
            "dual-as-default",
            format!("{exported}export {{ Cart as default }};\n"),
        ),
        (
            "dual-list",
            format!("{CART}export {{ Cart, Cart as default }};\n"),
        ),
    ] {
        for import in [
            "import Shop from \"../src/cart\";",
            "import { Cart as Shop } from \"../src/cart\";",
            "import { Shop } from \"../src/index\";",
        ] {
            let class = class_of(label, &source, import)?;
            assert_eq!(class, ExposureClass::Exposed, "{label} {import}");
        }
    }
    Ok(())
}

#[test]
fn a_default_export_that_is_not_the_class_relates_to_nothing() -> Result<(), String> {
    let other = "class Other {\n  total(): number {\n    return 100;\n  }\n}\n";
    let default = "import Shop from \"../src/cart\";";
    let mocked = "import { vi } from \"vitest\";\nimport Shop from \"../src/cart\";\nvi.mock(\"../src/cart\", () => ({ default: class { total() { return 100; } } }));";
    for (label, source, import) in [
        (
            "dual-other",
            format!("export {CART}{other}export default Other;\n"),
            default,
        ),
        (
            "dual-rebound",
            format!("export {CART}{other}Cart = Other as never;\nexport default Cart;\n"),
            default,
        ),
        (
            "dual-mocked",
            format!("export {CART}export default Cart;\n"),
            mocked,
        ),
    ] {
        let class = class_of(label, &source, import)?;
        assert_ne!(class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
