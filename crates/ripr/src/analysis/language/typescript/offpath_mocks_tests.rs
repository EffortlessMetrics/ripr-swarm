use super::{bare_package_name, has_computed_module_load, import_specifiers, is_node_builtin};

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

#[test]
fn computed_module_loads_are_detected() {
    for source in [
        "const h = require(`./handlers/${kind}`);\n",
        "const h = require('./handlers/' + kind);\n",
        "const h = require(name);\n",
        "const m = await import(path);\n",
        "const m = await import (`./m/${x}.js`);\n",
        "const p = require.resolve(dir);\n",
        "const pages = import.meta.glob(\"./pages/*.ts\");\n",
        "const ctx = require.context(\"./handlers\", false, /\\.ts$/);\n",
    ] {
        assert!(has_computed_module_load(source), "{source}");
    }
    for source in [
        "import { a } from './a';\nimport './side';\n",
        "const c = require(\"./c\");\nconst d = await import(`./d`);\n",
        "const e = require.resolve('@/e', { paths: [here] });\n",
        "type T = import('./t').T;\n",
        "obj.require(x); my_import(y);\n",
    ] {
        assert!(!has_computed_module_load(source), "{source}");
    }
}

#[test]
fn bare_package_name_reads_plain_and_scoped_names() {
    assert_eq!(bare_package_name("lodash"), Some("lodash"));
    assert_eq!(bare_package_name("lodash/get"), Some("lodash"));
    assert_eq!(
        bare_package_name("@testing-library/react"),
        Some("@testing-library/react")
    );
    assert_eq!(bare_package_name("@scope/pkg/sub/path"), Some("@scope/pkg"));
    assert_eq!(bare_package_name("@data"), Some("@data"));
    assert_eq!(bare_package_name("datastore"), Some("datastore"));
    for not_bare in [
        "./store",
        "../x",
        "/abs",
        "@/lib",
        "~/x",
        "#internal",
        "$lib/x",
        "",
    ] {
        assert_eq!(bare_package_name(not_bare), None, "{not_bare}");
    }
}

#[test]
fn node_builtins_are_read_without_the_prefix() {
    assert!(is_node_builtin("fs"));
    assert!(is_node_builtin("path"));
    assert!(!is_node_builtin("datastore"));
    assert!(!is_node_builtin("lodash"));
}
