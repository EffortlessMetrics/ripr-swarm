//! RIPR-SPEC-0248 rule 5 readers: the changed property, the module symbol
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
    assert_eq!(
        read("[ tag ] : a === \"x,y\" ? 1 : 2.5,").as_deref(),
        Some("tag")
    );
    assert_eq!(
        read("    [tag]: typeof a !== b && !c || d,").as_deref(),
        Some("tag")
    );
    for refused in [
        // A second property on the line is visible to the clone.
        "    [tag]: !protocol, host: input,",
        "    [tag]: !protocol, ...rest,",
        // A value that can run code or throw is observable without the key.
        "    [tag]: f(a),",
        "    [tag]: a.b,",
        "    [tag]: a?.b,",
        "    [tag]: a ?? b,",
        "    [tag]: a[0],",
        "    [tag]: n++,",
        "    [tag]: (n = 1),",
        // Coercing operators throw on a bigint or run an operand's `valueOf`.
        "    [tag]: +input,",
        "    [tag]: -input,",
        "    [tag]: ~input,",
        "    [tag]: a + b,",
        "    [tag]: a * b,",
        "    [tag]: a < b,",
        "    [tag]: c <= d,",
        "    [tag]: a == b,",
        "    [tag]: a != b,",
        "    [tag]: a | b,",
        "    [tag]: a & b,",
        "    [tag]: a &&= b,",
        "    [tag]: a ||= b,",
        "    [tag]: a <<= b,",
        "    [tag]: a => a,",
        "    [tag]: `${a}`,",
        "    [tag]: await a,",
        "    [tag]: new A,",
        "    [tag]: a in b,",
        "    [tag]: a ? b,",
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
    assert!(ok("const tag = Symbol();\n"));
    assert!(ok("const tag = Symbol.for( 'a b' );\n"));
    for refused in [
        "let tag = Symbol(\"a\");\n",
        "const tag = \"a\";\n",
        "  const tag = Symbol(\"a\");\n",
        "const tag = Symbol(\"a\");\nfunction f(tag) {}\nconst tag = 1;\n",
        "import { tag } from \"./x\";\nconst tag = Symbol(\"a\");\n",
        "const tag = Symbol(\"a\"), other = 1;\n",
        "const Symbol = makeSymbol;\nconst tag = Symbol(\"a\");\n",
        "import { Symbol } from \"./keys\";\nconst tag = Symbol(\"a\");\n",
        "const tag = Symbol.for(\"a\").toString();\n",
        "const tag = Symbol(\"a\").description;\n",
        "const tag = Symbol(\"a\") || make();\n",
        "function p() {}\nconst tag = Symbol.for(\"a\", p());\n",
        "function p() {}\nconst tag = Symbol(p());\n",
        "function p() {}\nconst tag = Symbol.for((\"a\", p(), \"x\"));\n",
        "const tag = Symbol(name);\n",
        "const tag = Symbol;\n",
        "import {\n  Symbol,\n} from \"./keys\";\nconst tag = Symbol(\"a\");\n",
        "const { Symbol } = require(\"./keys\");\nconst tag = Symbol(\"a\");\n",
        "globalThis.Symbol = make;\nconst tag = Symbol(\"a\");\n",
        "const tag = Symbol(\"a\");\nconst other = Symbol(\"b\");\n",
        "declare const tag: unique symbol;\n",
        "const other = Symbol(\"a\");\n",
        "const tag = Symbol(\"a\");\nglobalThis.structuredClone = keep;\n",
        "const tag = Symbol(\"a\");\nconst copy = structuredClone;\n",
        "const tag = Symbol(\"a\");\nObject.defineProperty(globalThis, name, d);\n",
        "const tag = Symbol(\"a\");\nglobal.copy = keep;\n",
        "const tag = Symbol(\"a\");\nself.copy = keep;\n",
        "const tag = Symbol(\"a\");\nwindow.copy = keep;\n",
        "const tag = Symbol(\"a\");\nglobal\\u0054his.copy = keep;\n",
        "const tag = Symbol(\"a\");\nvi.stubGlobal(\"structuredClone\", keep);\n",
        "const tag = Symbol(\"a\");\nvi.stubGlobal(name, keep);\n",
        "const tag = Symbol(\"a\");\n// structuredClone drops it\n",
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
    // An array-pattern parameter spelled like a computed key shadows the
    // module's symbol with a string.
    let pattern = OWNER.replace(
        "(input: string)",
        "(input: string, [tag]: string[] = [\"k\"])",
    );
    assert_ne!(pattern, OWNER);
    assert!(!ts_owner_returns_symbol_key(&lines(&pattern), 4, "tag"));
    // The owner returns a member of the literal, not the literal.
    for tail in [
        "  }[alias];\n}",
        "  }.host;\n}",
        "  } === x;\n}",
        "  }, 5;\n}",
    ] {
        let indexed = OWNER.replace("  };\n}", tail);
        assert_ne!(indexed, OWNER);
        assert!(
            !ts_owner_returns_symbol_key(&lines(&indexed), 4, "tag"),
            "{tail}"
        );
    }
    let no_semicolon = OWNER.replace("  };\n}", "  }\n}");
    assert!(ts_owner_returns_symbol_key(&lines(&no_semicolon), 4, "tag"));
    let in_block = OWNER.replace("  return {", "  if (x) {\n  return {");
    assert!(!ts_owner_returns_symbol_key(&lines(&in_block), 5, "tag"));
}

#[test]
fn value_names_must_be_bound_in_the_owner_before_the_property() {
    let bound = |owner: &str, at: usize, line: &str| {
        ts_value_names_are_owner_bindings(&lines(owner), at, line)
    };
    // A top-level `const` of the body, literals and `typeof`.
    assert!(bound(OWNER, 4, "    [tag]: !protocol,"));
    assert!(bound(
        OWNER,
        4,
        "    [tag]: protocol === \"a\" && protocol,"
    ));
    assert!(bound(
        OWNER,
        4,
        "    [tag]: typeof protocol !== \"x\" || 2.5,"
    ));
    // A parameter is not read: the header can spell the name in a type.
    assert!(!bound(OWNER, 4, "    [tag]: input,"));
    let return_type = OWNER.replace("): Parsed {", "): (a: number, later: number) => object {");
    assert_ne!(return_type, OWNER);
    assert!(!bound(&return_type, 4, "    [tag]: later,"));
    assert!(bound(OWNER, 4, "    [tag]: null,"));
    let destructured = OWNER.replace(
        "const protocol = read(input);",
        "const [, protocol = \"\", auth] = read(input);",
    );
    assert!(bound(&destructured, 4, "    [tag]: !protocol,"));
    // A name after the first `=` of the declarators (a default) is not read.
    assert!(!bound(&destructured, 4, "    [tag]: !protocol && auth,"));
    // An undeclared name, a name declared after the return, a name declared
    // in a nested block, a renamed property and a type member are not bound.
    assert!(!bound(OWNER, 4, "    [tag]: protocl,"));
    assert!(!bound(OWNER, 4, "    [tag]: typeof protocl,"));
    assert!(!bound(OWNER, 4, "    [tag]: read,"));
    let later = OWNER.replace("  };\n}", "  };\n  const later = 1;\n}");
    assert_ne!(later, OWNER);
    assert!(!bound(&later, 4, "    [tag]: later,"));
    let nested = OWNER.replace(
        "const protocol = read(input);",
        "if (input) { const inner = 1; }",
    );
    assert!(!bound(&nested, 4, "    [tag]: inner,"));
    let nested_lines = OWNER.replace(
        "  const protocol = read(input);",
        "  if (input) {\n  const inner = 1;\n  }",
    );
    assert!(!bound(&nested_lines, 6, "    [tag]: inner,"));
    let renamed = OWNER.replace(
        "const protocol = read(input);",
        "const { source: target } = read(input);",
    );
    assert!(!bound(&renamed, 4, "    [tag]: source,"));
    assert!(!bound(&renamed, 4, "    [tag]: target,"));
    // A name scoped to a block, loop, function or catch clause on a line that
    // starts with a declaration keyword is not bound at the top level.
    for line in [
        "let q; if (input) { let protocol; }",
        "let q; (function protocol() {});",
        "let q; for (let protocol = 0; protocol < 1; protocol++) {}",
        "let q; for (const protocol of [1]) { }",
        "let q; try {} catch (protocol) {}",
        "let q; function f(protocol) {}",
        "let q; if (input) { const { protocol } = { protocol: 1 }; }",
        "let q: number; type protocol = string;",
        "let protocol;",
        "const q = 1; { const protocol = 2; }",
        "const enum E { A, protocol = 2 }",
        "let q, protocol = read(input);",
        "const protocol: string = read(input);",
    ] {
        let owner = OWNER.replace("const protocol = read(input);", line);
        assert_ne!(owner, OWNER);
        assert!(!bound(&owner, 4, "    [tag]: protocol,"), "{line}");
    }
    let braces = OWNER.replace(
        "const protocol = read(input);",
        "let { protocol } = read(input);",
    );
    assert!(bound(&braces, 4, "    [tag]: protocol,"));
    let initializer = OWNER.replace("read(input)", "later");
    assert!(!bound(&initializer, 4, "    [tag]: later,"));
    // A line that is not a keyed property at all.
    assert!(!bound(OWNER, 4, "    host: input,"));
}

#[test]
fn a_module_with_top_level_code_refuses() {
    let inert = ts_module_only_declares;
    assert!(inert(
        "import { decode } from \"./encoding\";\nimport type { T } from './t';\n\nconst tag = Symbol.for(\"a:b\");\nexport const RE = /\\/([^/]+)$/i;\nconst N = 10;\nconst S = \"s\";\n\n// a comment\nexport interface Parsed extends Base<T> {\n  host: string;\n}\n\nexport type Path = Pick<Parsed, \"host\" | \"hash\">;\n\nexport function parse(input = \"\", proto?: string): Parsed {\n  return { host: input };\n}\n\nexport async function load(\n  input: string,\n): Promise<string | undefined> {\n  return input;\n}\nfunction bare(x) {\n}\n"
    ));
    // A regular expression beside a comment that quotes code in backticks.
    assert!(inert(
        "const RE = /\\/([^/]+)$/;\n\n/**\n * If `{ strict: true }` is passed, `x` is used.\n */\nfunction f(a) {\n  return a;\n}\n// see `g`\n"
    ));
    for refused in [
        "S.for = (k) => k;\n",
        "const S = (Object.getOwnPropertySymbols(Array.prototype)[0] as any).constructor;\n",
        "  S.for = (k) => k;\n",
        "for (const k of Object.keys(me)) { me[k] = wrap(me[k]); }\n",
        "import * as me from \"./parse\";\n",
        "import \"./patch\";\n",
        "import me from \"./parse\";\n",
        "import { a } from \"./a\"; patch();\n",
        "export * from \"./other\";\n",
        "export { parse };\n",
        "export default parse;\n",
        "class K { static { patch(); } }\n",
        "enum E { A = patch() }\n",
        "const x = 1 in b;\n",
        "const x = 1 instanceof B;\n",
        "const x = patch();\n",
        "const x = [patch()];\n",
        "const x = { a: patch() };\n",
        "const x = `${patch()}`;\n",
        "const x: string = \"a\";\n",
        "let x = 1;\n",
        "function f() {} S.for = function (k) { return k; }\n",
        "function f() {}; patch();\n",
        "function f(): (a: number) => void {}\n",
        "export const parse = (input: string) => input;\n",
        "type X = A; patch();\n",
        "if (x) { patch(); }\n",
        "(me as any)[\"p\\x61rse\"] = wrapper;\n",
        "function f() {\n",
        "}\n",
    ] {
        assert!(!inert(refused), "{refused}");
    }
}

#[test]
fn a_module_that_can_rebind_the_owner_refuses() {
    let rebinds = |module: &str| ts_module_may_rebind_owner(module, "parse");
    assert!(!rebinds(
        "export function parse(input: string) {\n  return parse(input);\n}\n"
    ));
    assert!(!rebinds(
        "export const parse = (input: string) => input;\nparse(1);\n"
    ));
    assert!(!rebinds(
        "function parse(x) {}\n// parse = other\nconst s = \"parse it\";\n"
    ));
    for refused in [
        "function parse(x) {}\nconst orig = parse;\n",
        "function parse(x) {}\n[parse] = [wrapper];\n",
        "function parse(x) {}\nparse = wrapper;\n",
        "let parse = (x) => x;\n",
        "function parse(x) {}\nexport { parse };\n",
        "function parse(x) {}\nexport default parse;\n",
        "function other(x) {}\n",
        "function parse(x) {}\nmodule.exports[\"parse\"] = wrapper;\n",
        "function parse(x) {}\nconst s = \"parse\";\n",
        "function parse(x) {}\nconst s = 'parse';\n",
        "function parse(x) {}\nexports[name] = wrapper;\n",
        "function parse(x) {}\nconst m = require(path);\n",
        "function parse(x) {}\nReflect.set(me, name, wrapper);\n",
        "function parse(x) {}\nObject.defineProperty(me, name, d);\n",
    ] {
        assert!(rebinds(refused), "{refused}");
    }
}

#[test]
fn an_accessor_or_this_in_the_owner_refuses() {
    // `structuredClone` evaluates a string-keyed getter, which can read the
    // symbol-keyed property through `this` without spelling the key.
    for property in [
        "    get enabled() { return this[slot]; },",
        "    get enabled() { return 1; },",
        "    get [name]() { return 1; },",
        "    set enabled(v) {},",
        "    enabled: this,",
        "    get\tenabled() { return parse(input)[slot]; },",
    ] {
        let owner = OWNER.replace("    host: input,", property);
        assert_ne!(owner, OWNER);
        assert!(
            !ts_owner_returns_symbol_key(&lines(&owner), 4, "tag"),
            "{property}"
        );
    }
    // A member call named `get`, and the words inside a string, are not an
    // accessor.
    for property in [
        "    host: params.get(input),",
        "    host: params.set(input, 1),",
        "    host: \"get this\",",
    ] {
        let owner = OWNER.replace("    host: input,", property);
        assert_ne!(owner, OWNER);
        assert!(
            ts_owner_returns_symbol_key(&lines(&owner), 4, "tag"),
            "{property}"
        );
    }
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

#[test]
fn any_other_use_of_the_clone_name_in_the_test_file_refuses() {
    let rebinds = ts_file_may_rebind_structured_clone;
    assert!(!rebinds(
        "test('a', () => {\n  expect(structuredClone(parse(1))).toEqual({});\n});\n"
    ));
    for refused in [
        "const structuredClone = (x) => ({ ...x });\nexpect(structuredClone(parse(1)));\n",
        "function structuredClone(x) { return x; }\nexpect(structuredClone(parse(1)));\n",
        "vi.stubGlobal(\"structuredClone\", keep);\nexpect(structuredClone(parse(1)));\n",
        "globalThis.structuredClone = keep;\nexpect(structuredClone(parse(1)));\n",
        "expect(utils.structuredClone(parse(1)));\n",
        "const run = (structuredClone) => structuredClone(parse(1));\n",
        "// structuredClone drops symbols\nexpect(structuredClone(parse(1)));\n",
    ] {
        assert!(rebinds(refused), "{refused}");
    }
}

#[test]
fn a_test_file_that_can_read_the_key_refuses() {
    let reads = |source: &str| ts_file_may_read_symbol_key(source, "tag");
    assert!(!reads(
        "test('a', () => {\n  expect(structuredClone(parse(1))).toEqual({ tagged: 1 });\n});\n"
    ));
    for refused in [
        "beforeEach(() => {\n  expect(parse(1)[tag]).toBe(false);\n});\n",
        "const r0 = parse(1);\nif (r0[tag] !== false) throw new Error(\"bad\");\n",
        "expect(Object.getOwnPropertySymbols(parse(1))).toEqual([]);\n",
        "expect(Reflect.ownKeys(parse(1))).toEqual([]);\n",
    ] {
        assert!(reads(refused), "{refused}");
    }
}

#[test]
fn hooks_and_snapshots_in_the_test_file_refuse() {
    let outside = ts_file_may_assert_outside_tests;
    assert!(!outside(
        "test('before each row', () => {\n  expect(structuredClone(parse(1))).toEqual({});\n});\n"
    ));
    for refused in [
        "beforeEach(() => {\n  expect(parse(1)).toEqual({});\n});\n",
        "afterEach(() => check(parse(1)));\n",
        "beforeAll(setup);\n",
        "afterAll(teardown);\n",
        "test('a', () => {\n  expect(direct(1)).toMatchSnapshot();\n});\n",
        "test('a', () => {\n  expect(direct(1)).toMatchInlineSnapshot();\n});\n",
    ] {
        assert!(outside(refused), "{refused}");
    }
}

#[test]
fn assertion_entry_words_count_nested_and_unrecorded_assertions() {
    let count = ts_assertion_entry_words;
    assert_eq!(
        count("{\n  expect(structuredClone(parse(1))).toEqual({});\n}"),
        1
    );
    assert_eq!(
        count(
            "{\n  expect(structuredClone(parse(1))).toEqual({});\n  [1].forEach(() => { expect(direct(1)).toEqual({}); });\n}"
        ),
        2
    );
    assert_eq!(
        count("{\n  assert.deepEqual(direct(1), {});\n  assertShape(direct(1));\n}"),
        2
    );
    // A string or comment naming the word is not an assertion.
    assert_eq!(count("{\n  // expect nothing\n  log(\"expect\");\n}"), 0);
    assert_eq!(count("{\n  expected(1);\n  unexpect(2);\n}"), 0);
}

#[test]
fn owner_mentions_are_counted_across_the_whole_test_file() {
    let count = |source: &str| ts_file_owner_mentions(source, &["parse"]);
    let clone_test = "test('p', () => {\n  expect(structuredClone(parse(1))).toEqual({});\n});\n";
    let header = "import { expect, test } from 'vitest';\nimport { parse } from '../src';\n";
    assert_eq!(count(&format!("{header}{clone_test}")), 1);
    // A string or comment naming the owner is not a mention.
    assert_eq!(
        count(&format!("{header}// parse the input\n{clone_test}")),
        1
    );
    for extra in [
        "const r = parse(1);\n",
        "const p = parse;\n",
        "const get = () => parse(1);\n",
        "const f = m.parse;\n",
        "const { parse: g } = require('../src');\n",
        "before(() => { r = parse(1); });\n",
        "import('../src').then((m) => m.parse(1));\n",
        "import {\n  parse,\n} from '../src';\n",
        "import { parse as again } from '../src'; const p = parse;\n",
    ] {
        assert!(
            count(&format!("{header}{extra}{clone_test}")) > 1,
            "{extra}"
        );
    }
}

#[test]
fn indirect_access_to_module_exports_refuses() {
    let indirect = ts_file_may_reach_exports_indirectly;
    assert!(!indirect(
        "import { expect, test } from 'vitest';\nimport { parse } from '../src';\nimport type { Parsed } from '../src';\ntest('p', () => {\n  expect(structuredClone(parse(1))).toEqual({});\n});\n"
    ));
    for refused in [
        "import * as m from '../src';\n",
        "import parse2 from '../src/parse';\n",
        "import parse2, { parse } from '../src/parse';\n",
        "import { default as parse2 } from '../src/parse';\n",
        "const m = await import('../src');\n",
        "const m = require('../src');\n",
        "const m = await vi.importActual('../src');\n",
        "const m = jest.requireActual('../src');\n",
        "const f = Reflect.get(m, 'parse');\n",
        "export * as m from '../src';\n",
        "import\tparse2 from '../src/parse';\n",
        "import\nparse2 from '../src/parse';\n",
        "import { expect } from 'vitest'; import parse2 from '../src/parse';\n",
        "import type from '../src/parse';\n",
        "const mods = import.meta.glob('../src/parse.ts', { eager: true });\n",
        "import '../src/setup';\n",
    ] {
        assert!(indirect(refused), "{refused}");
    }
}
