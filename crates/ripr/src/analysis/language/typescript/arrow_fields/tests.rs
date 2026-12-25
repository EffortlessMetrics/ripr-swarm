use super::super::owners::extract_owners;
use super::super::types::TypeScriptMethodKind;
use crate::domain::OwnerKind;
use std::path::Path;

/// `class::name` of every owner `source` gives, in source order.
fn owned(source: &str) -> Vec<String> {
    extract_owners(Path::new("src/cart.ts"), source)
        .iter()
        .map(|owner| {
            format!(
                "{}::{}",
                owner.class_name.as_deref().unwrap_or("-"),
                owner.name
            )
        })
        .collect()
}

#[test]
fn an_arrow_field_is_an_owner_like_a_method() -> Result<(), String> {
    let source = "export class Cart {\n  count = 0;\n\n  add = (n: number): number => {\n    this.count += n;\n    return this.count;\n  }\n\n  #reset = async () => {\n    this.count = 0;\n  }\n}\n";
    let owners = extract_owners(Path::new("src/cart.ts"), source);
    let [add, reset] = owners.as_slice() else {
        return Err(format!("{owners:?}"));
    };
    assert_eq!((add.name.as_str(), reset.name.as_str()), ("add", "#reset"));
    for owner in [add, reset] {
        assert_eq!(owner.owner_kind, OwnerKind::Method);
        assert_eq!(owner.method_kind, TypeScriptMethodKind::Ordinary);
        assert_eq!(owner.class_name.as_deref(), Some("Cart"));
    }
    assert_eq!((add.start_line, add.end_line), (4, 7));
    assert_eq!(add.params, ["n"]);
    Ok(())
}

#[test]
fn a_default_exported_class_names_its_arrow_fields_as_its_methods() {
    let field = "{\n  add = (n) => n + 1;\n}\n";
    assert_eq!(
        owned(&format!("export default class {field}")),
        ["default::add"]
    );
    assert_eq!(
        owned(&format!("export default class Cart {field}")),
        ["Cart::add"]
    );
}

/// A call of the name may run another function, so the field is no owner.
#[test]
fn a_field_that_may_hold_another_function_is_no_owner() {
    for members in [
        // Another member of the name.
        "add = (n) => n + 1;\n  add = (n) => n + 2;",
        "add = (n) => n + 1;\n  'add' = (n) => n + 2;",
        "add = (n) => n + 1;\n  get add() { return 1; }",
        // Written again.
        "add = (n) => n + 1;\n  constructor(f) { this.add = f; }",
        "add = (n) => n + 1;\n  constructor() { this.add = wrap(this.add); }",
        "#add = (n) => n + 1;\n  constructor(f) { this.#add = f; }",
        "add = (n) => n + 1;\n  constructor(k, f) { this[k] = f; }",
        "add = (n) => n + 1;\n  constructor(o) { Object.assign(this, o); }",
        // Not a plain instance arrow.
        "static add = (n) => n + 1;",
        "@bound add = (n) => n + 1;",
        "add = wrap((n) => n + 1);",
    ] {
        let owners = owned(&format!("export class Cart {{\n  {members}\n}}\n"));
        assert!(
            !owners.iter().any(|name| name.ends_with("add")) || members.contains("get add"),
            "{members}: {owners:?}"
        );
    }
}

/// CommonJS export readers follow classes that hold only methods.
#[test]
fn a_commonjs_file_keeps_its_arrow_fields_unread() {
    let class = "class Cart {\n  add = (n) => n + 1;\n}\n";
    assert!(owned(&format!("{class}exports.Cart = Cart;\n")).is_empty());
    assert_eq!(
        owned(&format!("{class}export {{ Cart }};\n")),
        ["Cart::add"]
    );
}
