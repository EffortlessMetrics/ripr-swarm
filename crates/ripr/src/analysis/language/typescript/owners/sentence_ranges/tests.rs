#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::is_sentence;

#[test]
fn a_sentence_holds_no_code() {
    for text in [
        "Async function has too many arguments. Use the 'done' argument.",
        "Cannot load the module %s",
    ] {
        assert!(is_sentence(text), "{text}");
    }
    for text in [
        "arguments",
        "module",
        " module ",
        "module.exports = x",
        "swap(module); x",
        "arguments[2] .exports",
        "a\nmodule",
    ] {
        assert!(!is_sentence(text), "{text}");
    }
}
