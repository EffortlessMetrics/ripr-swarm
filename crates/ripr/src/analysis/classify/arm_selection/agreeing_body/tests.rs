#![cfg(not(ripr_lib_test_skip = "analysis::classify::arm_selection"))]

use super::super::tests::owner;
use super::ArmBodyChange;

fn read(signature: &str, current: &str, before: &str) -> Option<ArmBodyChange> {
    let body = format!(
        "pub fn f({signature}) -> u32 {{\n    match v {{\n        {current}\n        _ => 0,\n    }}\n}}\n"
    );
    ArmBodyChange::read(&owner(&body, "f"), current, before)
}

#[test]
fn both_bodies_are_evaluated_for_the_spelled_input() -> Result<(), String> {
    for (signature, current, before, input, arguments, agrees) in [
        (
            "v: Option<u32>",
            "Some(a) => a * 2,",
            "Some(a) => a + 2,",
            "Some(2)",
            vec![],
            true,
        ),
        (
            "v: Option<u32>",
            "Some(a) => a * 2,",
            "Some(a) => a + 2,",
            "Some(3)",
            vec![],
            false,
        ),
        (
            "v: Option<u32>",
            "Some(a) => a / 5,",
            "Some(a) => a / 6,",
            "Some(12)",
            vec![],
            true,
        ),
        (
            "v: &Option<u32>",
            "Some(a) => *a * 3,",
            "Some(a) => *a * 2,",
            "Some(0)",
            vec![],
            true,
        ),
        (
            "v: &Option<u32>",
            "Some(a) => 2 * *a,",
            "Some(a) => 3 * *a,",
            "Some(1)",
            vec![],
            false,
        ),
        (
            "v: Kind, k: u32",
            "Kind::B => k * 6,",
            "Kind::B => k * 5,",
            "Kind::B",
            vec!["Kind::B", "0"],
            true,
        ),
        (
            "v: Kind, k: u32",
            "Kind::B => k * 6,",
            "Kind::B => k * 5,",
            "Kind::B",
            vec!["Kind::B", "2"],
            false,
        ),
        (
            "v: Kind, k: &u32",
            "Kind::B => k * 6,",
            "Kind::B => k * 5,",
            "Kind::B",
            vec!["Kind::B", "&0"],
            true,
        ),
        (
            "v: Kind",
            "Kind::P(_, b) => b * 6,",
            "Kind::P(_, b) => b * 5,",
            "Kind::P(9, 0)",
            vec![],
            true,
        ),
        (
            "v: u32",
            "1..=9 => v * 2,",
            "1..=9 => v + 2,",
            "2",
            vec!["2"],
            true,
        ),
        ("v: u32", "n => n * 2,", "n => n + 2,", "2", vec!["2"], true),
        // A value the call does not spell.
        (
            "v: Kind, k: u32",
            "Kind::B => k * 6,",
            "Kind::B => k * 5,",
            "Kind::B",
            vec!["Kind::B", "zero"],
            false,
        ),
        // The test's own `k`, which is not the owner's.
        (
            "v: Kind, k: u32",
            "Kind::B => k * 6,",
            "Kind::B => k * 5,",
            "Kind::B",
            vec!["Kind::B", "k"],
            false,
        ),
        (
            "v: Option<u32>",
            "Some(a) => a * 2,",
            "Some(a) => a + 2,",
            "Some(a + 1)",
            vec![],
            false,
        ),
        // Names of the test that are swapped names of the arm.
        (
            "v: Pair",
            "Pair(a, b) => a * b,",
            "Pair(a, b) => a + b,",
            "Pair(b, a)",
            vec![],
            false,
        ),
        // The type written on the literal.
        (
            "v: Option<u32>",
            "Some(a) => a * 2,",
            "Some(a) => a + 2,",
            "Some(2u32)",
            vec![],
            true,
        ),
    ] {
        let change = read(signature, current, before)
            .ok_or_else(|| format!("premise: `{before}` to `{current}` reads"))?;
        let agreed = change.agrees(input, &arguments);
        if agreed != agrees {
            return Err(format!(
                "`{before}` to `{current}` at {input}, {arguments:?}: {agreed}"
            ));
        }
    }
    Ok(())
}

#[test]
fn bodies_and_names_outside_the_arithmetic_are_not_read() {
    for (signature, current, before) in [
        // The same body, and another arm's old text.
        ("v: Kind", "Kind::B => 6,", "Kind::B => 6,"),
        ("v: Kind", "Kind::B => 6,", "Kind::A => 5,"),
        // A field, a call, a cast and a float.
        (
            "v: Kind, s: S",
            "Kind::B => s.base * 6,",
            "Kind::B => s.base * 5,",
        ),
        (
            "v: Kind, k: u32",
            "Kind::B => g(k) * 6,",
            "Kind::B => g(k) * 5,",
        ),
        (
            "v: Kind, k: u32",
            "Kind::B => k as u32 * 6,",
            "Kind::B => k as u32 * 5,",
        ),
        (
            "v: Kind, k: f64",
            "Kind::B => k * 0.6,",
            "Kind::B => k * 0.5,",
        ),
        // A constant, and bindings that are not placed.
        ("v: Kind", "Kind::B => RATE * 6,", "Kind::B => RATE * 5,"),
        (
            "v: Kind, a: u32",
            "Kind::P { a } => a * 6,",
            "Kind::P { a } => a * 5,",
        ),
        (
            "v: Kind, a: u32",
            "Kind::P((a, _)) => a * 6,",
            "Kind::P((a, _)) => a * 5,",
        ),
        (
            "v: u32, n: u32",
            "n @ 1..=9 => n * 6,",
            "n @ 1..=9 => n * 5,",
        ),
        (
            "v: Kind, mut k: u32",
            "Kind::B => k * 6,",
            "Kind::B => k * 5,",
        ),
    ] {
        assert_eq!(read(signature, current, before), None, "{current}");
    }
}

/// No input tells these bodies apart, so no test could do more than the one
/// that pins the arm.
#[test]
fn bodies_equal_for_every_input_are_not_a_change() {
    for (signature, current, before) in [
        ("v: Kind", "Kind::B => 2 + 4,", "Kind::B => 6,"),
        ("v: Option<u32>", "Some(a) => a + a,", "Some(a) => a * 2,"),
        ("v: Option<u32>", "Some(a) => a * 1,", "Some(a) => a + 0,"),
        (
            "v: Kind, k: u32",
            "Kind::P(a) => k + a,",
            "Kind::P(a) => a + k,",
        ),
    ] {
        assert_eq!(read(signature, current, before), None, "{current}");
    }
    // These meet at most inputs and differ at a few.
    for (current, before) in [
        ("Some(a) => a % 100,", "Some(a) => a % 200,"),
        ("Some(a) => a / 500,", "Some(a) => a / 600,"),
        ("Some(a) => a - 5000,", "Some(a) => a - 6000,"),
        ("Some(_) => 7,", "Some(_) => 6,"),
    ] {
        assert!(
            read("v: Option<u32>", current, before).is_some(),
            "{current}"
        );
    }
}
