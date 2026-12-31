//! A getter whose property a test sets as well (#23432).

use super::*;

const CART: &str = "export class Cart {\n  _sum = 1;\n  get total(): number {\n    return this._sum;\n  }\n  set total(sum: number) {\n    this._sum = sum;\n  }\n}\n";
const READ: &str =
    "test(\"total\", () => {\n  const cart = new Cart();\n  expect(cart.total).toBe(1);\n});\n";

/// The verdict on a change in the getter `Cart.total`.
fn class_of(label: &str, source: &str, tests: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/cart.ts"), source)?;
    let test = format!(
        "import {{ expect, test, vi }} from \"vitest\";\nimport {{ Cart }} from \"../src/cart\";\n{tests}"
    );
    ts_write_file(&root.join("tests/cart.test.ts"), &test)?;
    let changed = |text: &str| crate::analysis::diff::ChangedLine {
        line: 4,
        text: text.to_string(),
        new_side_line: 4,
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/cart.ts"),
            added_lines: vec![changed("    return this._sum;")],
            removed_lines: vec![changed("    return this._sum + 1;")],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    let found = result?.findings.into_iter().next();
    found
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

/// The setter runs and the getter stays, in the same test or in another.
#[test]
fn a_test_that_sets_the_property_still_reads_the_getter() -> Result<(), String> {
    let beside = format!(
        "{READ}test(\"set\", () => {{\n  const other = new Cart();\n  other.total = 4;\n  expect(other.total).toBe(4);\n}});\n"
    );
    let cases = [
        ("getter-read", READ.to_string()),
        (
            "getter-read-set-read",
            READ.replace(
                "toBe(1);\n",
                "toBe(1);\n  cart.total = 3;\n  expect(cart.total).toBe(3);\n",
            ),
        ),
        (
            "getter-set-read",
            READ.replace(
                "  expect(cart.total).toBe(1)",
                "  cart.total = 3;\n  expect(cart.total).toBe(3)",
            ),
        ),
        ("getter-set-elsewhere", beside),
    ];
    for (label, tests) in cases {
        assert_eq!(
            class_of(label, CART, &tests)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

/// The target of a plain `=` runs the setter only.
#[test]
fn a_test_that_only_sets_the_property_does_not_read_the_getter() -> Result<(), String> {
    for (label, line) in [
        (
            "getter-only-set",
            "cart.total = 50;\n  const other = { total: 50 };\n  expect(other.total).toBe(50);",
        ),
        (
            "getter-set-value",
            "const set = (cart.total = 50);\n  expect(set).toBe(50);",
        ),
        ("getter-set-in-check", "expect((cart.total = 50)).toBe(50);"),
        (
            "getter-set-field",
            "cart.total = 50;\n  expect(cart._sum).toBe(50);",
        ),
    ] {
        let tests = READ.replace("expect(cart.total).toBe(1);", line);
        assert_eq!(
            class_of(label, CART, &tests)?,
            ExposureClass::NoStaticPath,
            "{label}"
        );
    }
    let compound = READ.replace(
        "expect(cart.total).toBe(1);",
        "cart.total += 2;\n  expect(cart._sum).toBe(3);",
    );
    assert_ne!(
        class_of("getter-compound", CART, &compound)?,
        ExposureClass::NoStaticPath
    );
    Ok(())
}

/// A spy, a new property and a setter that defines one hide the getter.
#[test]
fn a_getter_that_is_really_replaced_relates_to_nothing() -> Result<(), String> {
    let set = |line: &str| {
        READ.replace(
            "  expect(cart.total).toBe(1);",
            &format!("  cart.total = 3;\n{line}  expect(cart.total).toBe(3);"),
        )
    };
    let lazy = CART.replace(
        "    this._sum = sum;",
        "    Object.defineProperty(this, \"total\", { value: sum });",
    );
    assert_ne!(lazy, CART);
    let cases = [
        (
            "getter-spied",
            CART,
            set("  vi.spyOn(cart, \"total\", \"get\").mockReturnValue(3);\n"),
        ),
        (
            "getter-defined",
            CART,
            set("  Object.defineProperty(cart, \"total\", { value: 3 });\n"),
        ),
        (
            "getter-prototype",
            CART,
            set("  Cart.prototype.total = 3;\n"),
        ),
        ("getter-setter-defines", &lazy, set("")),
    ];
    for (label, source, tests) in cases {
        assert_ne!(
            class_of(label, source, &tests)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}
