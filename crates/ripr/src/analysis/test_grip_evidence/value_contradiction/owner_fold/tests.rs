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
    assert_eq!(fold.parameters(), 1);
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
        let arguments: &[i128] = if fold.parameters() == 1 { &[5] } else { &[] };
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
        // The receiver itself, a tuple field, a method and macro tokens.
        "fn whole(&self) -> u64 { helper(self) }",
        "fn first(&self) -> u64 { self.0 * 3 }",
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
