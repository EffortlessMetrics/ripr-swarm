fn rebound(source: &str) -> super::ModuleReboundExports {
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(
        &allocator,
        source,
        oxc_span::SourceType::default()
            .with_module(true)
            .with_typescript(true),
    )
    .parse();
    assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
    super::module_rebound_exports(&parsed.program.body)
}

fn slot_names(source: &str) -> Vec<String> {
    rebound(source).slots.into_iter().collect()
}

#[test]
fn a_slot_bound_to_its_own_name_is_not_rebound() {
    for source in [
        "module.exports = { price };\n",
        "module.exports = { price: price };\n",
        "module.exports = { 'price': price };\n",
        "exports.price = price;\n",
        "module.exports.price = price;\n",
        "exports['price'] = price;\n",
        "exports.price = price;\nmodule.exports = { price };\n",
        "export { price };\n",
        "export { price as price };\n",
        "function price() {}\n",
        // A type-only export is erased; it never replaces the runtime value.
        "export default price;\ntype Rate = number;\nexport type { Rate as price };\n",
        "export default price;\ntype Rate = number;\nexport { type Rate as price };\n",
        // After `module.exports` is reassigned, a bare `exports.N` write
        // reaches only the orphaned object, before or after the reassignment.
        "module.exports = { price };\nexports.price = flat;\n",
        "exports.price = flat;\nmodule.exports = { price };\n",
        "module.exports = { price };\nexports['price'] = flat;\n",
    ] {
        assert!(slot_names(source).is_empty(), "{source}");
    }
}

#[test]
fn a_slot_bound_to_another_value_is_rebound() {
    let price = ["price".to_string()];
    for source in [
        // #17992 primary case and its listed variants.
        "module.exports = { price: flat, raw: price };\n",
        "module.exports = { price };\nmodule.exports.price = function (q) { return 6; };\n",
        "exports.price = price;\nexports.price = (q) => 6;\n",
        "module.exports = { price: (q) => 6 };\n",
        "exports.price = price;\nmodule.exports = { price: (q) => 6 };\n",
        "module.exports = { price: process.env.RAW ? price : cached };\n",
        "export { flat as price };\n",
        // Other spellings of the same write.
        "module.exports = { price() { return 6; } };\n",
        "module.exports = { get price() { return flat; } };\n",
        "exports['price'] = flat;\n",
        "exports.price = exports.cost = flat;\n",
        "module.exports.price = (flat);\n",
        "export { price } from './other';\n",
        // `exports` re-pointed at the new object keeps bare writes live.
        "exports = module.exports = { price };\nexports.price = flat;\n",
        "module.exports = { price };\nexports = module.exports;\nexports.price = flat;\n",
        // `module.exports.N` reaches the new object either way.
        "module.exports = { price };\nmodule.exports.price = flat;\n",
        // A runtime specifier beside a type-only one still counts.
        "export { type Rate as cost, flat as price };\n",
        // A compound inner assignment yields the slot's existing value, not
        // its right side (#19408): `||=` keeps `flat`, `+=` adds to it.
        "exports.cost = flat;\nexports.price = (exports.cost ||= price);\n",
        "exports.cost = flat;\nexports.price = exports.cost ??= price;\n",
        "exports.cost = flat;\nexports.price = (exports.cost += price);\n",
    ] {
        let names = slot_names(source);
        assert!(names.contains(&price[0]), "{source}: {names:?}");
    }
    let dual_alias = rebound("export { price as raw, flat as price };\n");
    assert_eq!(
        dual_alias
            .slots
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["price", "raw"]
    );
    assert_eq!(
        dual_alias
            .aliased_locals
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["flat", "price"]
    );
    // Only the slots written with another value are named.
    assert_eq!(
        slot_names("module.exports = { price: flat, raw: price, flat };\n"),
        ["price", "raw"]
    );
    assert_eq!(
        slot_names("exports.price = exports.cost = flat;\n"),
        ["cost", "price"]
    );
    // A plain inner assignment still hands its right side to every target.
    assert_eq!(
        slot_names("exports.price = exports.cost = price;\n"),
        ["cost"]
    );
    // The compound write itself is not a plain store, so only the outer slot
    // is named.
    assert_eq!(
        slot_names("exports.price = (exports.cost ||= price);\n"),
        ["price"]
    );
}

#[test]
fn writes_outside_the_known_export_shapes_are_ignored() {
    for source in [
        // An ES module's CommonJS-looking writes do not define its exports.
        "export function other() {}\nmodule.exports = { price: flat };\n",
        // Compound assignment, another object, a nested write, a spread and
        // a computed key are left to the existing rules.
        "exports.price += flat;\n",
        "api.price = flat;\n",
        "function f() { exports.price = flat; }\n",
        "module.exports = { ...other };\n",
        "module.exports = { [key]: flat };\n",
        "exports[key] = flat;\n",
    ] {
        assert!(
            slot_names(source).is_empty(),
            "{source}: {:?}",
            slot_names(source)
        );
    }
}
