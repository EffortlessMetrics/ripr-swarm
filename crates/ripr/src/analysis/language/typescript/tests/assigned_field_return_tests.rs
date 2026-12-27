//! A changed write to a parameter's field that the owner's return never
//! carries (#17555). Each case extracts the real owner and names the line.

use super::assigned_field_return::assigned_parameter_field_unreturned;
use super::*;

fn read(source: &str, changed: &str) -> Option<(String, String)> {
    let owner = extract_owners(Path::new("src/cart.ts"), source)
        .into_iter()
        .find(|owner| owner.name == "addItem")?;
    let line = source.lines().position(|text| text == changed)? + 1;
    assigned_parameter_field_unreturned(&owner, line, changed)
}

const WRITE: &str = "  cart.dirty = true;";

fn owner_with(returned: &str) -> String {
    format!(
        "export function addItem(cart: Cart, item: string): number {{\n  cart.items.push(item);\n{WRITE}\n  {returned}\n}}\n"
    )
}

#[test]
fn a_parameter_field_the_return_does_not_carry_is_read() {
    assert_eq!(
        read(&owner_with("return cart.items.length;"), WRITE),
        Some(("cart".to_string(), "dirty".to_string()))
    );
    let nested = "export function addItem(cart: Cart, item: string): number {\n  cart.meta.dirty = true;\n  return cart.items.length;\n}\n";
    assert_eq!(
        read(nested, "  cart.meta.dirty = true;"),
        Some(("cart".to_string(), "dirty".to_string()))
    );
}

#[test]
fn a_return_or_later_read_that_can_carry_the_write_is_not_read() {
    assert_eq!(read(&owner_with("return cart;"), WRITE), None);
    assert_eq!(read(&owner_with("return summarize(cart);"), WRITE), None);
    assert_eq!(read(&owner_with("return { ...cart };"), WRITE), None);
    assert_eq!(read(&owner_with("return cart.dirty ? 1 : 0;"), WRITE), None);
    assert_eq!(read(&owner_with("return cart[key];"), WRITE), None);
    // A later method call runs with the whole object as `this`.
    assert_eq!(read(&owner_with("return cart.total();"), WRITE), None);
    assert_eq!(
        read(&owner_with("return cart.items.join(\",\");"), WRITE),
        None
    );
    assert_eq!(read(&owner_with("return cart.summary?.();"), WRITE), None);
}

#[test]
fn a_nested_write_whose_intermediate_object_can_carry_it_is_not_read() {
    let nested = |before: &str, returned: &str| {
        format!(
            "export function addItem(cart: Cart, item: string): number {{\n{before}  cart.meta.dirty = true;\n  {returned}\n}}\n"
        )
    };
    for (before, returned) in [
        ("", "return cart.meta;"),
        ("", "return { ...cart.meta };"),
        ("", "return summarize(cart.meta);"),
        ("  const meta = cart.meta;\n", "return count(meta);"),
    ] {
        assert_eq!(
            read(&nested(before, returned), "  cart.meta.dirty = true;"),
            None,
            "{before}{returned}"
        );
    }
}

#[test]
fn an_alias_taken_before_the_write_is_not_read() {
    let source = "export function addItem(cart: Cart, item: string): number {\n  const saved = cart;\n  cart.dirty = true;\n  return count(saved);\n}\n";
    assert_eq!(read(source, WRITE), None);
}

#[test]
fn an_owner_without_a_return_is_not_read() {
    let source = "export function addItem(cart: Cart, item: string): void {\n  cart.items.push(item);\n  cart.dirty = true;\n}\n";
    assert_eq!(read(source, WRITE), None);
}

#[test]
fn only_plain_writes_to_a_recorded_parameter_are_read() {
    let other = "export function addItem(cart: Cart, item: string): number {\n  state.dirty = true;\n  return cart.items.length;\n}\n";
    assert_eq!(read(other, "  state.dirty = true;"), None);
    for changed in [
        "  cart.count += 1;",
        "  cart.dirty === true;",
        "  cart.dirty <= limit;",
        "  cart[\"dirty\"] = true;",
        "  cart?.dirty = true;",
        "  cart = other;",
    ] {
        let source = format!(
            "export function addItem(cart: Cart, item: string): number {{\n{changed}\n  return cart.items.length;\n}}\n"
        );
        assert_eq!(read(&source, changed), None, "{changed}");
    }
}

#[test]
fn only_an_assertion_consumed_by_the_owner_call_observes_only_the_owner() {
    use super::assigned_field_return::observes_only_owner_call as only;
    use super::classifier::ts_mask_literals_and_comments as mask;
    for observed in [
        "addItem(cart, 'x')",
        "addItem(cart, 'x').length",
        "addItem(cart, `(${n})`) . total",
        "addItem(cart, [1, (2)])",
    ] {
        assert!(only(&mask(observed), "addItem"), "{observed}");
    }
    // #17679 review: the assertion reads the written field after the call.
    for observed in [
        "addItem(cart, 'x') > 0 && cart.dirty",
        "addItem(cart, 'x'), cart.dirty",
        "addItem(cart, 'x').then(() => cart.dirty)",
        "addItem(cart, 'x')[cart.key]",
        "addItem(cart, 'x') + 1",
        "addItemLater(cart)",
        "addItem(cart",
        "cart.dirty",
    ] {
        assert!(!only(&mask(observed), "addItem"), "{observed}");
    }
}
