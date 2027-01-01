#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::{
    Folded, OwnerFold, TupleComponent, Value, literal_receiver_call, tuple_tail_components,
};
use std::collections::BTreeMap;

fn receiver(fields: &[(&str, i128)]) -> BTreeMap<String, i128> {
    fields
        .iter()
        .map(|(name, value)| ((*name).to_string(), *value))
        .collect()
}

#[test]
fn a_method_folds_through_the_receiver_fields_it_reads() -> Result<(), String> {
    let fold = OwnerFold::read("fn scale(&self, by: u64) -> u64 { self.base * by + self.bias }")
        .ok_or("method reads")?;
    assert!(fold.has_receiver());
    assert_eq!(fold.receiver_fields(), ["base", "bias"]);
    assert_eq!(fold.flat_parameters(), 1);
    assert_eq!(
        fold.at(Some(&receiver(&[("base", 4), ("bias", 1)])), &[3]),
        Some(Folded::Scalar(Value::Int(13)))
    );
    // A field the receiver does not spell, and a call with no receiver.
    assert_eq!(fold.at(Some(&receiver(&[("base", 4)])), &[3]), None);
    assert_eq!(fold.at(None, &[4, 1, 3]), None);
    Ok(())
}

#[test]
fn a_raw_field_name_is_one_field_under_either_spelling() -> Result<(), String> {
    let fold =
        OwnerFold::read("fn double(&self) -> u64 { self.r#type * 3 }").ok_or("method reads")?;
    assert_eq!(fold.receiver_fields(), ["type"]);
    let (fields, _) = literal_receiver_call("Acc { r#type: 4 }.double()", "Acc", "double")
        .ok_or("literal reads")?;
    assert_eq!(
        fold.at(Some(&fields), &[]),
        Some(Folded::Scalar(Value::Int(12)))
    );
    Ok(())
}

#[test]
fn a_method_that_reads_no_field_drops_the_receiver() -> Result<(), String> {
    for text in [
        "fn twice(&self, x: u32) -> u32 { x * 2 }",
        "fn twice(&self) -> u32 { 2 }",
    ] {
        let fold = OwnerFold::read(text).ok_or("method reads")?;
        let arguments: &[i128] = if fold.flat_parameters() == 1 {
            &[5]
        } else {
            &[]
        };
        assert!(
            fold.at(Some(&BTreeMap::new()), arguments).is_some(),
            "{text}"
        );
        assert_eq!(fold.at(None, arguments), None, "{text}");
    }
    Ok(())
}

#[test]
fn a_free_function_takes_no_receiver() -> Result<(), String> {
    let fold = OwnerFold::read("fn twice(x: u32) -> u32 { x * 2 }").ok_or("function reads")?;
    assert!(!fold.has_receiver());
    assert_eq!(fold.at(None, &[5]), Some(Folded::Scalar(Value::Int(10))));
    assert_eq!(fold.at(Some(&BTreeMap::new()), &[5]), None);
    Ok(())
}

#[test]
fn a_receiver_used_as_more_than_a_field_base_is_not_read() {
    for text in [
        // May write the field before the read.
        "fn bump(&mut self) -> u64 { self.base * 3 }",
        "fn bump(mut self) -> u64 { self.base * 3 }",
        // Reads through another type.
        "fn boxed(self: Box<Self>) -> u64 { self.base * 3 }",
        // The receiver itself, a method and macro tokens.
        "fn whole(&self) -> u64 { helper(self) }",
        "fn via(&self) -> u64 { self.base() * 3 }",
        "fn logged(&self) -> u64 { trace!(self.base); self.base * 3 }",
        // A parameter spelled like a generated one would take the
        // field's place in the fold's environment.
        "fn scale(&self, ripr_receiver_field_base: u64) -> u64 { self.base * 3 + ripr_receiver_field_base }",
    ] {
        assert!(OwnerFold::read(text).is_none(), "{text}");
    }
}

#[test]
fn a_tuple_tail_folds_one_component_at_a_time() -> Result<(), String> {
    let text = "fn pair(a: i32) -> (i32, bool) { (a, a >= 0) }";
    let fold = OwnerFold::read(text).ok_or("function reads")?;
    assert_eq!(
        fold.at(None, &[0]),
        Some(Folded::Tuple(vec![Value::Int(0), Value::Bool(true)]))
    );
    assert_eq!(
        tuple_tail_components(text),
        Some(vec![
            TupleComponent {
                text: "fn pair(a: i32) -> i32 { a }".to_string(),
                operand_range: None,
            },
            // A `bool` component is held to the shared `i32` width.
            TupleComponent {
                text: "fn pair(a: i32) -> bool { a >= 0 }".to_string(),
                operand_range: Some((i128::from(i32::MIN), i128::from(i32::MAX))),
            },
        ])
    );
    // No shared parameter width: the `bool` component, and so the
    // tuple, is not read (#16400).
    assert_eq!(
        tuple_tail_components("fn pair(a: i32, b: i64) -> (i64, bool) { (b, a >= 0) }"),
        None
    );
    // The component keeps its declared width: 200 + 100 is no `u8`.
    let narrow =
        OwnerFold::read("fn wide(a: u8) -> (u8, u8) { (a, a + 100) }").ok_or("function reads")?;
    assert_eq!(narrow.at(None, &[200]), None);
    Ok(())
}

#[test]
fn a_tail_that_is_not_a_declared_tuple_has_no_components() {
    for text in [
        // The declared type hides the arity.
        "fn pair(a: i32) -> Pair { (a, a >= 0) }",
        "fn pair(a: i32) -> (i32, bool, u8) { (a, a >= 0) }",
        // One component is a parenthesized value, not a tuple.
        "fn one(a: i32) -> (i32) { (a) }",
        "fn unit(a: i32) { a; }",
    ] {
        assert_eq!(tuple_tail_components(text), None, "{text}");
    }
}

#[test]
fn only_a_record_literal_of_the_self_type_is_a_read_receiver() {
    assert_eq!(
        literal_receiver_call("Acc { base: 0, step: 1 + 1 }.double(3)", "Acc", "double"),
        Some((receiver(&[("base", 0), ("step", 2)]), vec!["3".to_string()]))
    );
    assert_eq!(
        literal_receiver_call("(Acc { base: 0 }).double()", "Acc", "double"),
        Some((receiver(&[("base", 0)]), Vec::new()))
    );
    // A functional update supplies fields the literal does not spell.
    assert_eq!(
        literal_receiver_call("Acc { base: 0, ..rest }.double()", "Acc", "double"),
        Some((receiver(&[("base", 0)]), Vec::new()))
    );
    for operand in [
        // Another type, a qualified path, another method.
        "Twin { base: 0 }.double()",
        "other::Acc { base: 0 }.double()",
        "Acc { base: 0 }.triple()",
        // A receiver whose fields the operand does not show.
        "acc.double()",
        "Acc::new(0).double()",
        "Acc { base }.double()",
        "Acc { base: zero() }.double()",
        "Acc { base: 0, base: 1 }.double()",
        // More than the call.
        "Acc { base: 0 }.double() + 1",
        "Acc { base: 0 }.double().min(1)",
        "wrap(Acc { base: 0 }.double())",
        "Acc { base: 0 }.double::<u8>()",
    ] {
        assert_eq!(
            literal_receiver_call(operand, "Acc", "double"),
            None,
            "{operand}"
        );
    }
}

fn strings(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_string()).collect()
}

/// #14840: a record parameter read only through named fields becomes one
/// parameter per field, and a record literal argument supplies them.
#[test]
fn a_record_parameter_folds_through_the_fields_it_reads() -> Result<(), String> {
    let by_value = OwnerFold::read("fn f(p: P, k: i32) -> i32 { -p.x * k + p.r#y }")
        .ok_or("function reads")?;
    assert!(by_value.has_record_parameters());
    assert_eq!(by_value.flat_parameters(), 3);
    let values = by_value
        .call_values(&strings(&["P { y: 4, x: 2, z: 9 }", "3"]))
        .ok_or("literal reads")?;
    assert_eq!(values, [2, 4, 3]);
    assert_eq!(
        by_value.at(None, &values),
        Some(Folded::Scalar(Value::Int(-2)))
    );
    let by_reference = OwnerFold::read("fn f(p: &P) -> i32 { p.x + 1 }").ok_or("function reads")?;
    assert_eq!(
        by_reference.call_values(&strings(&["&P { x: 4 }"])),
        Some(vec![4])
    );
    // Each argument must be a literal of the declared type, borrowed exactly
    // as the parameter is, spelling every field the body reads as a value.
    for argument in [
        "P { x: 4 }",
        "&mut P { x: 4 }",
        "&Q { x: 4 }",
        "&P { y: 4 }",
        "&P { x }",
        "&P { x: 4, x: 5 }",
        "&P { ..base }",
        "&p",
    ] {
        assert_eq!(
            by_reference.call_values(&strings(&[argument])),
            None,
            "{argument}"
        );
    }
    assert_eq!(
        by_value.call_values(&strings(&["&P { x: 2, y: 4 }", "3"])),
        None
    );
    Ok(())
}

#[test]
fn a_parameter_used_as_more_than_a_field_base_is_not_a_record() {
    for text in [
        "fn f(p: P) -> i32 { p.x + g(p) }",
        "fn f(p: P) -> i32 { p.len() }",
        "fn f(p: P) -> i32 { p.0 }",
        "fn f(p: P) -> i32 { let p = q; p.x }",
        "fn f(mut p: P) -> i32 { p.x }",
        "fn f(p: &mut P) -> i32 { p.x }",
        "fn f(p: m::P) -> i32 { p.x }",
        "fn f(p: P<u8>) -> i32 { p.x }",
        "fn f(p: P) -> i32 { 1 }",
        "fn f(ripr_record_field_0_x: i32, p: P) -> i32 { p.x }",
    ] {
        assert!(
            OwnerFold::read(text).is_none_or(|fold| !fold.has_record_parameters()),
            "{text}"
        );
    }
}

/// Two record parameters whose names and fields join the same way
/// (`p_x.y`, `p.x_y`) still become two parameters.
#[test]
fn record_field_parameters_are_named_by_position() -> Result<(), String> {
    let fold = OwnerFold::read("fn f(p_x: P, p: Q) -> i32 { p_x.y * 10 + p.x_y }")
        .ok_or("function reads")?;
    let values = fold
        .call_values(&strings(&["P { y: 1 }", "Q { x_y: 2 }"]))
        .ok_or("literals read")?;
    assert_eq!(fold.at(None, &values), Some(Folded::Scalar(Value::Int(12))));
    Ok(())
}

/// #17022: a receiver field's declared type is not read, so arithmetic
/// inside a comparison on it (`self.x + 250 > 5` on a `u8` field) has no
/// known width and the fold is unevaluated. A comparison of the bare field
/// and arithmetic in the tail, held to the return width, still fold.
#[test]
fn comparison_arithmetic_on_a_receiver_field_is_not_folded() -> Result<(), String> {
    let fields = receiver(&[("x", 10)]);
    let compared = OwnerFold::read("fn f(&self) -> i32 { if self.x + 250 > 5 { 1 } else { 0 } }")
        .ok_or("method reads")?;
    assert_eq!(compared.at(Some(&fields), &[]), None);
    let bare = OwnerFold::read("fn f(&self) -> i32 { if self.x > 5 { 1 } else { 0 } }")
        .ok_or("method reads")?;
    assert_eq!(
        bare.at(Some(&fields), &[]),
        Some(Folded::Scalar(Value::Int(1)))
    );
    let tail = OwnerFold::read("fn f(&self) -> i32 { self.x + 250 }").ok_or("method reads")?;
    assert_eq!(
        tail.at(Some(&fields), &[]),
        Some(Folded::Scalar(Value::Int(260)))
    );
    Ok(())
}

#[test]
fn a_tuple_field_is_read_from_a_tuple_struct_literal_receiver() -> Result<(), String> {
    // #19009: `2 * 2 == 2 + 2`, so the two versions agree at `Unicode(2)`
    // and differ at `Unicode(5)`.
    let product = OwnerFold::read("fn doubled(&self) -> u32 { self.0 * 2 }")
        .ok_or("the product version is not read")?;
    let sum = OwnerFold::read("fn doubled(&self) -> u32 { self.0 + 2 }")
        .ok_or("the sum version is not read")?;
    assert_eq!(product.receiver_fields(), ["0"]);
    let (two, arguments) = literal_receiver_call("Unicode(2).doubled()", "Unicode", "doubled")
        .ok_or("the tuple-struct literal receiver is not read")?;
    assert_eq!(two, receiver(&[("0", 2)]));
    assert!(arguments.is_empty());
    assert_eq!(product.at(Some(&two), &[]), sum.at(Some(&two), &[]));
    assert_eq!(
        product.at(Some(&two), &[]),
        Some(Folded::Scalar(Value::Int(4)))
    );
    let (five, _) = literal_receiver_call("(Unicode(5)).doubled()", "Unicode", "doubled")
        .ok_or("the parenthesized receiver is not read")?;
    assert_eq!(
        product.at(Some(&five), &[]),
        Some(Folded::Scalar(Value::Int(10)))
    );
    assert_eq!(
        sum.at(Some(&five), &[]),
        Some(Folded::Scalar(Value::Int(7)))
    );
    // A second field is keyed by its own position.
    let (pair, _) = literal_receiver_call("Pair(1, 1 + 2).sum()", "Pair", "sum")
        .ok_or("the two-field receiver is not read")?;
    assert_eq!(pair, receiver(&[("0", 1), ("1", 3)]));
    Ok(())
}

#[test]
fn only_a_tuple_struct_literal_of_the_self_type_is_a_read_receiver() {
    for operand in [
        // Another type, a qualified path, a generic call.
        "Twin(2).doubled()",
        "other::Unicode(2).doubled()",
        "Unicode::<u32>(2).doubled()",
        // A field value the operand does not show.
        "Unicode(n).doubled()",
        "Unicode(two()).doubled()",
        "Unicode(2.0).doubled()",
        // More than the call.
        "Unicode(2).doubled() + 1",
        "wrap(Unicode(2).doubled())",
    ] {
        assert_eq!(
            literal_receiver_call(operand, "Unicode", "doubled"),
            None,
            "{operand}"
        );
    }
    // A field the receiver does not spell leaves the call unread.
    let second = OwnerFold::read("fn second(&self) -> u32 { self.1 * 2 }");
    let one_field = receiver(&[("0", 2)]);
    assert_eq!(second.and_then(|fold| fold.at(Some(&one_field), &[])), None);
}
