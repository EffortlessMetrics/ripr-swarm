use super::{MacroBody, collect_macros, collect_modules, declares, resolve_renames};
use std::collections::{BTreeMap, BTreeSet};

fn modules(source: &str) -> (Vec<String>, Vec<(String, String)>) {
    let (mut modules, mut renames) = (BTreeSet::new(), Vec::new());
    collect_modules(source, &mut modules, &mut renames);
    resolve_renames(&mut modules, &renames, |keyword, name| {
        declares(source, keyword, name)
    });
    // Left over: a CamelCase target no source here declares.
    renames.retain(|(target, _)| super::starts_uppercase(target) && !modules.contains(target));
    (modules.into_iter().collect(), renames)
}

#[test]
fn only_a_module_declaration_or_rename_names_a_module() {
    for (source, names) in [
        ("mod Consts;", vec!["Consts"]),
        ("pub mod Kind { pub const A: u8 = 1; }", vec!["Kind"]),
        ("mod r#Consts;", vec!["Consts"]),
        ("mod consts;", vec![]),
        ("// mod Kind;\nconst S: &str = \"mod Kind\";", vec![]),
        ("struct Remod; type mod_Kind = u8;", vec![]),
        ("use crate::other as Stuff;", vec!["Stuff"]),
        ("use crate::other::{self as Stuff, Thing};", vec!["Stuff"]),
        ("extern crate other as Stuff;", vec!["Stuff"]),
        // A cast names a type, not a module.
        ("fn f(n: u8) -> Wide { n as Wide }", vec![]),
        ("use crate::other as stuff;", vec![]),
        // The whole identifier counts, not its ASCII start.
        ("mod Kindé {}", vec!["Kindé"]),
        ("fn f() { émod Kind }", vec![]),
        // An enum with a lowercase name stays one under its new name, unless
        // a module shares the name.
        ("enum kind { A } pub use kind as Kind;", vec![]),
        (
            "enum kind { A } mod kind {} use kind as Kind;",
            vec!["Kind"],
        ),
        ("// enum other\nuse crate::other as Stuff;", vec!["Stuff"]),
    ] {
        assert_eq!(
            modules(source),
            (names.iter().map(|n| n.to_string()).collect(), vec![]),
            "{source}"
        );
    }
    // Whether a CamelCase target is a module depends on the other files.
    assert_eq!(
        modules("use crate::Consts as Stuff;"),
        (vec![], vec![("Consts".to_string(), "Stuff".to_string())])
    );
}

fn macros(source: &str) -> BTreeMap<String, MacroBody> {
    let mut definitions = BTreeMap::new();
    collect_macros(source, &mut definitions);
    definitions
}

#[test]
fn a_macro_binds_a_constant_only_through_an_item_that_can_hold_one() {
    for (rules, binds) in [
        ("() => { const A: u8 = 1; }", true),
        ("() => { static A: u8 = 1; }", true),
        ("() => { use crate::other::A; }", true),
        ("($i:item) => { $i }", true),
        ("($($t:tt)*) => { $($t)* }", true),
        ("($t:ty) => { impl T for $t {} }", false),
        ("() => { pub fn item() -> u8 { 1 } }", false),
    ] {
        let found = macros(&format!("mod inner {{ macro_rules! m {{ {rules} }} }}"));
        assert_eq!(
            found.get("m").map(|body| body.binds),
            Some(binds),
            "{rules}"
        );
    }
    let outer = macros("macro_rules! m { () => { $crate::d!(); } }");
    assert_eq!(
        outer
            .get("m")
            .map(|body| (body.binds, body.invokes.contains("d"))),
        Some((false, true))
    );
}
