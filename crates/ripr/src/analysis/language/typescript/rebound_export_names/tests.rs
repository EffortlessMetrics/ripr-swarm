use super::*;

fn rebound(source: &str) -> Vec<String> {
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(
        &allocator,
        source,
        oxc_span::SourceType::default().with_module(true),
    )
    .parse();
    assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
    rebound_export_names(&parsed.program.body)
        .into_iter()
        .collect()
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
    ] {
        assert!(rebound(source).is_empty(), "{source}");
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
        "export { flat as price, price as raw };\n",
        // Other spellings of the same write.
        "module.exports = { price() { return 6; } };\n",
        "module.exports = { get price() { return flat; } };\n",
        "exports['price'] = flat;\n",
        "exports.price = exports.cost = flat;\n",
        "module.exports.price = (flat);\n",
        "export { price } from './other';\n",
    ] {
        let names = rebound(source);
        assert!(names.contains(&price[0]), "{source}: {names:?}");
    }
    // Only the slots written with another value are named.
    assert_eq!(
        rebound("module.exports = { price: flat, raw: price, flat };\n"),
        ["price", "raw"]
    );
    assert_eq!(
        rebound("exports.price = exports.cost = flat;\n"),
        ["cost", "price"]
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
            rebound(source).is_empty(),
            "{source}: {:?}",
            rebound(source)
        );
    }
}
