//! RIPR-SPEC-0248 rule 4 readers: the changed property, the module symbol
//! declaration, the owner's returned object and the clone wrapper.

use super::*;

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

const OWNER: &str = "export function parse(input: string): Parsed {\n  const protocol = read(input);\n  return {\n    host: input,\n    [tag]: !protocol,\n  };\n}";

#[test]
fn reads_only_a_one_line_computed_identifier_property() {
    let read = ts_symbol_key_property;
    assert_eq!(read("    [tag]: !protocol,").as_deref(), Some("tag"));
    assert_eq!(read("[ tag ] : f(a, b),").as_deref(), Some("tag"));
    for refused in [
        "    [tag]: !protocol",
        "    [tag]: {",
        "    [tag]: f(",
        "    host: !protocol,",
        "    [\"tag\"]: 1,",
        "    [a.b]: 1,",
        "    [tag]() {},",
        "    [tag],",
        "    [tag]: ,",
    ] {
        assert_eq!(read(refused), None, "{refused}");
    }
}

#[test]
fn module_symbol_const_requires_one_top_level_symbol_declaration() {
    let ok = |source: &str| ts_module_symbol_const(source, "tag");
    assert!(ok("const tag = Symbol.for(\"a:b\");\n"));
    assert!(ok("export const tag = Symbol(\"a\");\n"));
    for refused in [
        "let tag = Symbol(\"a\");\n",
        "const tag = \"a\";\n",
        "  const tag = Symbol(\"a\");\n",
        "const tag = Symbol(\"a\");\nfunction f(tag) {}\nconst tag = 1;\n",
        "import { tag } from \"./x\";\nconst tag = Symbol(\"a\");\n",
        "const tag = Symbol(\"a\"), other = 1;\n",
        "const Symbol = makeSymbol;\nconst tag = Symbol(\"a\");\n",
        "declare const tag: unique symbol;\n",
        "const other = Symbol(\"a\");\n",
    ] {
        assert!(!ok(refused), "{refused}");
    }
}

#[test]
fn owner_must_return_the_object_directly_and_only_key_the_symbol() {
    assert!(ts_owner_returns_symbol_key(&lines(OWNER), 4, "tag"));
    // The key read elsewhere in the owner, a shadowing parameter, a nested
    // object, a nested block or a non-returned literal all refuse.
    let read = OWNER.replace("const protocol = read(input);", "const x = input[tag];");
    assert!(!ts_owner_returns_symbol_key(&lines(&read), 4, "tag"));
    let shadow = OWNER.replace("(input: string)", "(input: string, tag: string)");
    assert!(!ts_owner_returns_symbol_key(&lines(&shadow), 4, "tag"));
    let local = OWNER.replace("const protocol", "const tag");
    assert!(!ts_owner_returns_symbol_key(&lines(&local), 4, "tag"));
    let not_returned = OWNER.replace("return {", "const o = {");
    assert!(!ts_owner_returns_symbol_key(
        &lines(&not_returned),
        4,
        "tag"
    ));
    let nested = OWNER.replace("return {", "return { inner: {");
    assert!(!ts_owner_returns_symbol_key(&lines(&nested), 4, "tag"));
    let in_block = OWNER.replace("  return {", "  if (x) {\n  return {");
    assert!(!ts_owner_returns_symbol_key(&lines(&in_block), 5, "tag"));
}

#[test]
fn clone_argument_is_the_whole_wrapped_expression() {
    assert_eq!(
        ts_structured_clone_argument("structuredClone(parse(x))"),
        Some("parse(x)")
    );
    assert_eq!(ts_structured_clone_argument("structuredClone(a)(b)"), None);
    assert_eq!(ts_structured_clone_argument("parse(x)"), None);
    assert_eq!(ts_structured_clone_argument("structuredClone(a).b"), None);
}
