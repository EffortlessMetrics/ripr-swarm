//! #20202: what one compared operand holds on each version of the owner.
//!
//! The operand rows below differ only in what surrounds the call, so a rule
//! that masks every method call, or credits every one, fails one of the lists.

use super::{
    Operand, OperandFiles, asserted_operand_hides_change, integer, method_value, parse_operand,
    rebinds_a_read_name,
};
use crate::analysis::facts::FunctionSummary;
use std::path::PathBuf;

const LIBRARY: &str = "pub fn discount(price: u32) -> u32 {\n    if price >= 100 { price - 10 } else { price }\n}\npub fn inner(price: u32) -> u32 {\n    discount(price)\n}\npub fn checkout(price: u32) -> u32 {\n    inner(price * 2)\n}\npub fn local(price: u32) -> u32 {\n    let paid = price;\n    discount(paid)\n}\n";

/// Whether the last assertion of `test_body` hides the change, read through
/// `forwarders`. `konst` stands for a helper that ignores its argument.
fn hides(forwarders: &[&str], test_body: &str) -> Result<bool, String> {
    let source = format!(
        "{LIBRARY}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {test_body}\n    }}\n}}\n"
    );
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
        &PathBuf::from("src/lib.rs"),
        &source,
    )?;
    let function = |name: &str| -> Result<&FunctionSummary, String> {
        facts
            .functions
            .iter()
            .find(|function| function.name == name)
            .ok_or_else(|| format!("{name} is indexed"))
    };
    let forwarders = forwarders
        .iter()
        .map(|name| function(name))
        .collect::<Result<Vec<_>, _>>()?;
    let test = facts.tests.first().ok_or("the test is indexed")?;
    let assertion = test.assertions.last().ok_or("the assertion is indexed")?;
    Ok(asserted_operand_hides_change(
        function("discount")?,
        &forwarders,
        Some(("price > 100", "price >= 100")),
        test,
        &assertion.text,
        OperandFiles {
            helper_ignores_argument: &|name| name == "konst",
            rebind_a_read_name: &|returned| rebinds_a_read_name(&source, returned),
            returned_value_change: false,
            old_owner: None,
            owner_source: None,
            owner_file_changed_lines: None,
            index: None,
        },
    ))
}

#[test]
fn an_expression_with_one_value_on_both_versions_hides_the_change() -> Result<(), String> {
    for operand in [
        "discount(100).min(1)",
        "(discount(100) as i32).signum()",
        "discount(100).to_string().len().min(1)",
        "Some(discount(100).min(1))",
        "discount(100).checked_div(1000)",
        "discount(100).rem_euclid(10)",
        "u32::min(discount(100), 1)",
        "std::cmp::min(1, discount(100))",
        "discount(100) >> 7",
        "if discount(100) > 5 { 1 } else { 2 }",
        "Some(discount(100)).is_some()",
        "discount(100).is_power_of_two()",
        "(discount(100), 7).1",
        "[discount(100), 7][1]",
        "[discount(100), 7][0].min(1)",
        "{ discount(100); 7 }",
        "match discount(100) { _ => 2 }",
        "konst(discount(100))",
        // The input is not spelled, and the value is dropped whatever it is.
        "(discount(input()), 7).1",
    ] {
        let body = format!("assert_eq!({operand}, expected());");
        assert!(hides(&[], &body)?, "{body}");
    }
    Ok(())
}

#[test]
fn an_expression_that_keeps_the_versions_apart_hides_nothing() -> Result<(), String> {
    for operand in [
        "discount(100)",
        "discount(100).min(95)",
        "discount(100).clamp(1, 95)",
        "(discount(100) as i32 - 95).signum()",
        "discount(100) as u8",
        "discount(100).to_string().len()",
        "std::cmp::min(95, discount(100))",
        "discount(100) >> 1",
        "discount(100).checked_div(10)",
        "u32::max(discount(100), 95)",
        "u32::wrapping_add(discount(100), 5)",
        "[discount(100), 1][0]",
        "(discount(100), 1)",
        "Some(discount(100)).unwrap()",
    ] {
        let body = format!("assert_eq!({operand}, expected());");
        assert!(!hides(&[], &body)?, "{body}");
    }
    Ok(())
}

#[test]
fn a_path_call_is_read_like_the_bare_call() -> Result<(), String> {
    // #20208. The path is not resolved. An assertion on another function of
    // that name earns no credit, so there is none to take from it.
    for path in ["shop", "crate", "super", "shop::fees", "Shop", "discount"] {
        for (operand, expected) in [
            ("CALL.min(1)", true),
            ("CALL / 1000", true),
            ("(CALL as i32).signum()", true),
            ("(CALL, 7).1", true),
            ("CALL", false),
            ("CALL.min(95)", false),
            ("CALL.min(1) + CALL", false),
            ("CALL.min(1) + discount(100)", false),
        ] {
            let operand = operand.replace("CALL", &format!("{path}::discount(100)"));
            let body = format!("assert_eq!({operand}, expected());");
            assert_eq!(hides(&[], &body)?, expected, "{body}");
        }
    }
    assert!(hides(
        &["inner", "checkout"],
        "assert_eq!(shop::checkout(50).min(1), 1);"
    )?);
    Ok(())
}

#[test]
fn a_local_the_operand_names_is_read_where_it_is_bound() -> Result<(), String> {
    for (body, expected) in [
        ("let got = discount(100).min(1); assert_eq!(got, 1);", true),
        ("let got = discount(100); assert_eq!(got.min(1), 1);", true),
        (
            "let price = 100; assert_eq!(discount(price).min(1), 1);",
            true,
        ),
        (
            "let got = discount(100).min(95); assert_eq!(got, 90);",
            false,
        ),
        // A masked local beside another call: that call decides.
        (
            "let low = discount(100).min(1); assert_eq!(low + low, 2);",
            true,
        ),
        (
            "let low = discount(100).min(1); assert_eq!(discount(100).min(low), 1);",
            true,
        ),
        (
            "let low = discount(100).min(1); assert_eq!(low + discount(100), 91);",
            false,
        ),
        (
            "let low = discount(100).min(1); assert_eq!((low, discount(100)), (1, 90));",
            false,
        ),
        (
            "let low = discount(100).min(1); let got = discount(100); assert_eq!(got - low, 89);",
            false,
        ),
        (
            "let got = discount(100); assert_eq!(got.min(95), 90);",
            false,
        ),
    ] {
        assert_eq!(hides(&[], body)?, expected, "{body}");
    }
    Ok(())
}

#[test]
fn a_wrapper_call_runs_each_wrapper_body() -> Result<(), String> {
    // `checkout(50)` hands `inner` 100, so only that input reaches the edge.
    let chain = ["inner", "checkout"];
    for (operand, expected) in [
        ("checkout(50).min(1)", true),
        ("inner(100).min(1)", true),
        ("checkout(50).min(95)", false),
        ("checkout(50)", false),
        ("checkout(100).min(1)", false),
    ] {
        let body = format!("assert_eq!({operand}, expected());");
        assert_eq!(hides(&chain, &body)?, expected, "{body}");
    }
    Ok(())
}

#[test]
fn what_is_not_read_hides_nothing() -> Result<(), String> {
    for body in [
        // The input reaches no difference: another reading says so.
        "assert_eq!(discount(5).min(1), 1);",
        // Two calls, or two operands holding one.
        "assert_eq!(discount(100).min(1) + discount(100), 91);",
        "assert_eq!(discount(100).min(1), discount(100).min(1));",
        // An input or a function the test does not spell.
        "assert_eq!(discount(input()).min(1), 1);",
        "assert_eq!(clip(discount(100)), 1);",
        "assert_eq!(match discount(100) { 90 => 1, _ => 2 }, 1);",
        "assert_eq!([discount(100), 1].iter().sum::<u32>(), 91);",
        "assert_eq!([discount(100), 1][at()], 1);",
        // A subtraction that panics on one version only.
        "assert_eq!((discount(100) - 95).min(1), 1);",
        "assert_eq!({ let _ = 95 - discount(100); 7 }, 7);",
        "assert_eq!(konst(95 - discount(100)), 7);",
        "assert_eq!(match 95 - discount(100) { _ => 7 }, 7);",
        // A generic or a qualified type, a shadowed name and a rebound local.
        "assert_eq!(shop::discount::<u32>(100).min(1), 1);",
        "assert_eq!(<Shop as Deal>::discount(100).min(1), 1);",
        "fn discount(price: u32) -> u32 { price } assert_eq!(discount(100).min(1), 1);",
        "let mut got = discount(100).min(1); got += 1; assert_eq!(got, 2);",
        // A loop variable and a `cfg`ed binding may hold another value.
        "let got = discount(100).min(1); for got in [discount(200).min(1)] { assert_eq!(got, 1); }",
        "#[cfg(any())] let price = 100; assert_eq!(discount(price).min(1), 1);",
        // The macro's tokens may hold a second call.
        "assert_eq!(format!(\"{}\", discount(100)).len().min(1), 1);",
    ] {
        assert!(!hides(&[], body)?, "{body}");
    }
    // A wrapper with a statement is not evaluated.
    assert!(!hides(&["local"], "assert_eq!(local(100).min(1), 1);")?);
    Ok(())
}

#[test]
fn a_file_that_gives_a_read_name_another_meaning_is_not_read() {
    for item in [
        "type u8 = u16;",
        "mod std { pub mod cmp {} }",
        "use crate::fake::core;",
        "use crate::Wide as u32;",
        "fn Some(n: u32) -> Option<u32> { None }",
        "enum Maybe { Some(u32), No }",
        "trait Show { fn to_string(self) -> String; }",
        "fn broken(",
    ] {
        assert!(rebinds_a_read_name(item, false), "{item}");
        assert!(
            rebinds_a_read_name(&format!("#[test]\nfn t() {{ {item} }}\n"), false),
            "{item}"
        );
    }
    assert!(!rebinds_a_read_name(
        "use std::cmp::min;\nuse core::fmt;\ntype Price = u32;\nstruct Spread { std: f64 }\nimpl Spread { fn std(&self) -> f64 { let std = self.std; std } }\nimpl Clone for Spread { fn clone(&self) -> Self { todo() } }\nfn low(v: Option<u32>) -> u32 { match v { Some(n) => n, None => 0u32 } }\n",
        false
    ));
}

#[test]
fn a_returned_value_also_reads_the_names_it_is_spelled_with() {
    for item in [
        "enum Mode { None, Fast }",
        "use crate::fake::Vec;",
        "struct String;",
        "macro_rules! vec { () => {} }",
        "trait Own { fn to_owned(self) -> u32; }",
    ] {
        assert!(rebinds_a_read_name(item, true), "{item}");
        assert!(!rebinds_a_read_name(item, false), "{item}");
    }
    assert!(!rebinds_a_read_name(
        "use std::{vec::Vec, string::String};\nextern crate alloc;\nuse alloc::vec;\n",
        true
    ));
}

#[test]
fn methods_hold_their_results_to_the_receivers_type() {
    let int = |value, ty| Operand::Int {
        value,
        ty: Some(ty),
    };
    let one = |name, left: Operand, right| {
        method_value(
            name,
            left,
            &[Operand::Int {
                value: right,
                ty: None,
            }],
        )
    };
    assert_eq!(one("saturating_sub", int(5, "u8"), 9), Some(int(0, "u8")));
    assert_eq!(one("wrapping_sub", int(5, "u8"), 9), Some(int(252, "u8")));
    assert_eq!(
        one("checked_sub", int(5, "u8"), 9),
        Some(Operand::Maybe(None))
    );
    assert_eq!(one("pow", int(16, "u8"), 2), None);
    assert_eq!(one("div_euclid", int(-128, "i8"), -1), None);
    // The width of a pointer-sized type is not known here.
    assert_eq!(one("wrapping_sub", int(5, "usize"), 9), None);
    // It does not matter where every width gives one result.
    let usize = |value| int(value, "usize");
    assert_eq!(one("saturating_mul", usize(5), 9), Some(usize(45)));
    assert_eq!(
        one("wrapping_add", int(5, "isize"), 9),
        Some(int(14, "isize"))
    );
    assert_eq!(one("saturating_sub", usize(5), 9), Some(usize(0)));
    assert_eq!(one("checked_sub", usize(5), 9), Some(Operand::Maybe(None)));
    assert_eq!(one("saturating_mul", usize(4_000_000_000), 9), None);
    assert_eq!(
        one(
            "saturating_sub",
            int(-2_000_000_000, "isize"),
            2_000_000_000
        ),
        None
    );
    assert_eq!(method_value("signum", int(5, "u8"), &[]), None);
    assert_eq!(
        method_value("signum", int(-5, "i8"), &[]),
        Some(int(-1, "i8"))
    );
    assert_eq!(integer(5_000_000_000, Some("usize")), None);
}

/// A file of 2,000 tests asks for the receiver at every assertion, so one owner
/// in one source is read once, and another owner or source is read anew.
#[test]
fn a_receiver_is_read_once_for_an_owner_and_its_source() -> Result<(), String> {
    use super::receiver::Receiver;
    use std::rc::Rc;
    let source = "pub struct Cart { items: u32 }\nimpl Cart {\n    pub fn total(&self) -> u32 { self.items * 2 }\n    pub fn half(&self) -> u32 { self.items / 2 }\n}\npub fn plain(items: u32) -> u32 { items }\n";
    let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
        &PathBuf::from("src/lib.rs"),
        source,
    )?;
    let function = |name: &str| {
        facts
            .functions
            .iter()
            .find(|function| function.name == name)
            .ok_or_else(|| format!("{name} is indexed"))
    };
    fn files(source: &str) -> OperandFiles<'_> {
        OperandFiles {
            helper_ignores_argument: &|_| false,
            rebind_a_read_name: &|_| false,
            returned_value_change: true,
            old_owner: None,
            owner_source: Some(source),
            owner_file_changed_lines: None,
            index: None,
        }
    }
    let read = |name: &str, source: &str| -> Result<_, String> {
        Receiver::of(function(name)?, files(source)).ok_or_else(|| format!("{name} has a receiver"))
    };
    let first = read("total", source)?;
    assert!(Rc::ptr_eq(&first, &read("total", source)?));
    assert!(!Rc::ptr_eq(&first, &read("half", source)?));
    let longer = format!("{source}\n");
    let moved = read("half", &longer)?;
    assert!(Rc::ptr_eq(&moved, &read("half", &longer)?));
    assert!(Receiver::of(function("plain")?, files(source)).is_none());
    assert!(!Rc::ptr_eq(&first, &read("total", source)?));
    Ok(())
}

/// A custom assertion macro, or a test that is being typed, can leave text
/// after an operand's first expression.
#[test]
fn text_after_an_operand_is_no_operand() -> Result<(), String> {
    for text in ["1 => 2", "1 \"note\"", "paid; 1", "paid)", ""] {
        assert!(parse_operand(text).is_none(), "{text}");
    }
    let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
    assert!(parse_operand(&deep).is_none());
    assert_eq!(
        parse_operand(" (paid.min(1)) ").map(|expr| expr.to_string()),
        Some("paid.min(1)".to_owned())
    );
    assert!(!hides(
        &["inner", "checkout"],
        "assert_eq!(checkout(50).min(1) => 1);"
    )?);
    assert!(hides(
        &["inner", "checkout"],
        "assert_eq!(checkout(50).min(1), 1);"
    )?);
    Ok(())
}

#[test]
fn a_constant_is_not_another_variant() {
    for (right, another) in [("T::Low", true), ("T::High", false), ("T::LOW", false)] {
        let [left, right] = ["T::High", right].map(|path| Operand::Path(path.to_string()));
        assert_eq!(left.is_another_variant(&right), another);
    }
}
