use super::{has_computed_module_load, import_specifiers};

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
fn import_specifiers_keeps_a_relative_path_with_a_space() {
    let source = r#"import Panel from '../src/My Panel.vue';
const x = await import("./My Panel.vue");
"#;
    let specifiers = import_specifiers(source);
    for expected in ["../src/My Panel.vue", "./My Panel.vue"] {
        assert!(
            specifiers.iter().any(|s| s == expected),
            "{expected} missing from {specifiers:?}"
        );
    }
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
