//! #20858: a finding lowered because every tested input returns the same
//! value on both versions offers no target shape. The shape would repeat a
//! tested call, and the new test would pass on both versions too.

use super::*;

fn edit(label: &str, old: &str, new: &str, assertion: &str) -> Result<Finding, String> {
    let signature = "export function price(qty: number, rate: number = 1): number {";
    let source = format!("{signature}\n{new}\n}}\n");
    let test = format!(
        "import {{ test, expect }} from 'vitest';\nimport {{ price }} from '../src/price';\ntest('price', () => {{ {assertion} }});\n"
    );
    finding_for(label, &source, 2, old, new, &test)
}

fn discriminators(finding: &Finding) -> Vec<&str> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.as_str())
        .collect()
}

#[test]
fn an_edit_no_tested_input_shows_offers_no_target_shape() -> Result<(), String> {
    for (label, old, new, assertion) in [
        (
            "neutral-operand",
            "  return qty * rate;",
            "  return qty / rate;",
            "expect(price(4, 1)).toBe(4);",
        ),
        (
            "rounding-swap",
            "  return Math.floor(qty);",
            "  return Math.round(qty);",
            "expect(price(4)).toBe(4);",
        ),
        (
            "operand-comparison",
            "  return Number(qty <= 5);",
            "  return Number(qty < 5);",
            "expect(price(3)).toBe(1);",
        ),
        (
            "falsy-fallback",
            "  return qty ?? 7;",
            "  return qty || 7;",
            "expect(price(3)).toBe(3);",
        ),
        (
            "dropped-operand",
            "  return qty && rate;",
            "  return qty;",
            "expect(price(1, 1)).toBe(1);",
        ),
    ] {
        let finding = edit(label, old, new, assertion)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert!(
            discriminators(&finding).is_empty(),
            "{label}: {:?}",
            discriminators(&finding)
        );
        assert!(
            !has_evidence(&finding, "actionability_category: complete_repair_packet"),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn a_shape_that_does_show_the_change_is_still_offered() -> Result<(), String> {
    for (label, old, new, assertion) in [
        // The tested input shows the change; only the assertion is weak.
        (
            "weak-assertion",
            "  return qty - 10;",
            "  return qty - 20;",
            "expect(price(30)).toBeGreaterThan(0);",
        ),
        // The assertions compare one call with another, so an independent
        // expected value on the same call notices the change.
        (
            "relational-assertion",
            "  return qty - 10;",
            "  return qty - 20;",
            "expect(price(30)).toBe(price(30));",
        ),
    ] {
        let finding = edit(label, old, new, assertion)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
        assert_eq!(
            discriminators(&finding),
            ["return value == qty - 20"],
            "{label}"
        );
    }
    // A changed comparison names the input to add, not a tested one.
    let boundary = edit(
        "boundary",
        "  return qty > 1;",
        "  return qty >= 1;",
        "expect(price(5)).toBe(true);",
    )?;
    assert_eq!(boundary.class, ExposureClass::WeaklyExposed);
    assert_eq!(discriminators(&boundary), ["qty == 1"]);
    Ok(())
}
