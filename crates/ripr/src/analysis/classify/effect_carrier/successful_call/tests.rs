use super::*;
const OWNER: &str = "fn ship(&mut self) -> Result<(), E> {\n if self.empty { return Err(E); }\n self.log.push(Event { sku: sku.to_owned() });\n Ok(())\n}";
#[test]
fn success_requires_the_changed_top_level_push_and_only_error_exits() {
    let admits = |source: &str| successful_path(source, 2, "sku: sku.to_owned()", "log");
    assert!(admits(OWNER));
    assert!(!admits(&OWNER.replace("return Err(E)", "return Ok(())")));
    assert!(!admits(&OWNER.replace(
        " self.log.push(Event { sku: sku.to_owned() });",
        " if self.enabled { self.log.push(Event { sku: sku.to_owned() }); }"
    )));
    assert!(!admits(
        &OWNER.replace(" if self.empty", " guard!(); if self.empty")
    ));
    assert!(!admits(&OWNER.replace("return Err(E)", "return other()?")));
}
#[test]
fn wrapper_and_consumption_names_need_authentication() {
    assert!(source_wrapper_names_closed("fn ordinary() {}"));
    for source in [
        "fn Err<T>(value: T) -> T { value }",
        "struct Result<T, E>(T, E);",
        "fn t() { let Err = identity; }",
        "struct Fake; impl Fake { fn unwrap(self) {} }",
        "use foreign::Result;",
        "#![no_implicit_prelude] fn t() {}",
    ] {
        assert!(!source_wrapper_names_closed(source), "{source}");
    }
}
#[test]
fn consumption_is_direct_eager_and_success_only() {
    let admits = |statement: &str| {
        consumed_call(
            &format!("fn t() {{\n {statement}\n assert_eq!(inv.history(), expected);\n}}"),
            1,
            3,
            "inv",
            "ship",
        )
    };
    assert!(admits("inv.ship().unwrap();"));
    assert!(admits("inv.ship().expect(\"success\");"));
    for refused in [
        "inv.ship().unwrap_err();",
        "let _ = inv.ship();",
        "if enabled { inv.ship().unwrap(); }",
        "(|| inv.ship().unwrap())();",
        "other.ship().unwrap();",
    ] {
        assert!(!admits(refused), "{refused}");
    }
}
