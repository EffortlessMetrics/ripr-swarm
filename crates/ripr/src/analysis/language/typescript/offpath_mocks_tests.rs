use super::import_specifiers;

#[test]
fn import_specifiers_reads_every_import_form() {
    let source = r#"import { a } from "./a";
import "./side";
export * from '../b';
const c = require("./c");
const d = await import(`./d`);
import pkg from "react";
const label = "not a path";
const e = require.resolve("@/e");
"#;
    let specifiers = import_specifiers(source);
    for expected in ["./a", "./side", "../b", "./c", "./d", "react", "@/e"] {
        assert!(
            specifiers.iter().any(|s| s == expected),
            "{expected} missing from {specifiers:?}"
        );
    }
    assert!(!specifiers.iter().any(|s| s == "not a path"));
}

#[test]
fn import_specifiers_survives_a_quote_in_a_comment() {
    let source = "// don't drop the next import\nimport { a } from './a';\n";
    assert!(import_specifiers(source).iter().any(|s| s == "./a"));
}
