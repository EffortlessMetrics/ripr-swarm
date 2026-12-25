#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

/// Every assertion asks which exiting helpers its test can name, and the
/// answer reads all imports of the module. It is read once per module.
#[test]
fn a_modules_imports_are_read_once_for_all_its_assertions() {
    let mut source = String::from(
        "fn stop() { std::process::exit(0) }\n#[cfg(test)]\nmod tests {\n    use super::*;\n",
    );
    for index in 0..40 {
        source.push_str(&format!(
            "    #[test]\n    fn t{index}() {{\n        assert_eq!(f({index}), {index});\n        assert!(f(1) == 1);\n    }}\n"
        ));
    }
    source.push_str("}\n");
    EXITING_IMPORT_READS.with(|count| count.set(0));
    let pins = owner_pin_assertions(&source, TRUSTED_MACRO_NAMES);
    assert_eq!(pins.functions.len(), 41, "{:?}", pins.functions.keys());
    // `mod tests` once, and the file for `stop` itself.
    let reads = EXITING_IMPORT_READS.with(std::cell::Cell::get);
    assert!((1..=2).contains(&reads), "{reads}");
}

/// Sibling modules import different helpers, so one module's answer must
/// not serve the other: `a` imports the exiting `stop`, `b` declares its own
/// `stop` that returns.
#[test]
fn sibling_modules_keep_their_own_exiting_helpers() {
    let source = "fn stop() { std::process::exit(0) }\nmod a {\n    use super::stop;\n    #[test]\n    fn in_a() {\n        stop();\n        assert_eq!(f(1), 1);\n    }\n}\nmod b {\n    fn stop() {}\n    #[test]\n    fn in_b() {\n        stop();\n        assert_eq!(f(1), 1);\n    }\n}\n";
    let pins = owner_pin_assertions(source, TRUSTED_MACRO_NAMES);
    let admitted = |name: &str| {
        pins.functions
            .iter()
            .find(|(key, _)| key.2 == name)
            .map(|(_, function)| function.assertions.values().filter(|v| v.is_ok()).count())
    };
    assert_eq!(admitted("in_a"), Some(0));
    assert_eq!(admitted("in_b"), Some(1));
}
