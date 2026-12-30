#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::super::classifier::CLOSE_SEARCH_BYTES_READ;
use super::{
    MAX_ARGUMENT_BYTES, PrototypeWrites, WHOLE_SOURCE_NAME_READS, prototype_writes,
    prototype_written_dynamically as written, source_prototype_member_writes,
};

#[test]
fn prototype_shaped_writes_are_recognised() {
    for src in [
        "const p = N.prototype; const k = 'first'; p[k] = f;",
        "Object.assign(N.prototype, { first });",
        "const m = 'first'; sinon.stub(N.prototype, m);",
        "jest.spyOn(N.prototype, `fir${'st'}`);",
        "N.prototype.constructor = Sub;",
        "N.prototype = {};",
        "Object.setPrototypeOf(inst, { first });",
        "inst.__proto__ = { first };",
        "Object.assign(Object.getPrototypeOf(inst), { first });",
        "Object.getPrototypeOf(inst)[k] = f;",
        "const q = N.prototype; const p = q; p[k] = f;",
        "const { prototype: p } = N;",
        // #18322: a read-only name reached through an alias or a rebound
        // receiver is the mutator it aliases.
        "const create = Object.assign; create(N.prototype, { first: () => 42 });",
        "const Object = { create: Reflect.set }; Object.create(N.prototype, { first });",
        "const assert = { equal: Object.assign }; assert.equal(N.prototype, { first });",
        "import assert from './patch'; assert.equal(N.prototype, { first });",
        "helpers.Object.create(N.prototype, { first });",
        // #18840 review: only an unrebound intrinsic method is borrowed.
        "const Object = { prototype: { toString: { call: Object.assign } } };\nObject.prototype.toString.call(N.prototype, { first });",
    ] {
        assert!(written(src), "{src}");
    }
}

/// #18840 review: a string-literal key names the one member written, so it
/// is recorded by name instead of withholding every method.
#[test]
fn a_literal_key_names_only_that_member() {
    for src in [
        "Object.defineProperty(N.prototype, 'first', { value: f });",
        "N.prototype['first'] = f;",
        "const p = N.prototype; p[\"first\"] = f;",
        "Reflect.set(N.prototype, 'first', f);",
        "jest.replaceProperty(N.prototype, 'first', f);",
        "const spy = vi.spyOn; spy(N.prototype, 'first');",
        "sinon.stub(N.prototype, `first`).returns(2);",
    ] {
        let writes = prototype_writes(src);
        assert!(!writes.dynamic, "{src}");
        assert_eq!(writes.named, vec!["first".to_string()], "{src}");
    }
    let both = prototype_writes(
        "jest.spyOn(N.prototype, 'other');\nObject.assign(N.prototype, { first });",
    );
    assert!(both.dynamic);
    assert_eq!(both.named, vec!["other".to_string()]);
}

#[test]
fn unrelated_prototype_mentions_are_not_writes() {
    for src in [
        "const s = Array.prototype.slice.call(xs);",
        "Object.prototype.hasOwnProperty.call(o, 'k');",
        "// prototype note\nconst [a, b] = x;",
        "const [a, b] = x; Object.assign({}, o); Reflect.metadata('k', v);",
        "let xs: string[] = []; arr[i] = v; Array.prototype.slice.call(xs);",
        "expect(Object.getPrototypeOf(x)).toBe(N.prototype);",
        "const o = Object.create(N.prototype, {});",
        "const d = Object.getOwnPropertyDescriptor(N.prototype, 'first');",
        "import assert from 'node:assert';\nassert.strictEqual(N.prototype, p);",
        "import * as assert from 'assert/strict';\nassert.equal(N.prototype, p);",
        "const assert = require('node:assert');\nassert.deepEqual(N.prototype, p);",
        // #18840 review: a borrowed read-only method reads its argument.
        "Object.prototype.hasOwnProperty.call(N.prototype, 'first');",
        "Object.prototype.isPrototypeOf.call(N.prototype, inst);",
        "Object.prototype.propertyIsEnumerable.apply(N.prototype, ['first']);",
    ] {
        assert_eq!(
            prototype_writes(src),
            super::PrototypeWrites::default(),
            "{src}"
        );
    }
}

/// #19460: the source-side scan counts member writes only.
#[test]
fn source_member_writes_skip_reparenting_and_name_alias_members() {
    use super::source_prototype_member_writes as source;
    for src in [
        "Object.assign(N.prototype, { first });",
        "var k = 'first'; Object.getPrototypeOf(new N([]))[k] = f;",
        "var k = 'first'; N.prototype[k] = f;",
        "var { prototype } = N; prototype.first = f;",
    ] {
        assert!(source(src).dynamic, "{src}");
    }
    for src in [
        "var p = N.prototype; p.first = f;",
        "var p = N.prototype; p.first ||= f;",
        "N.prototype['first'] = f;",
        "Object.defineProperty(N.prototype, 'first', { value: f });",
    ] {
        let writes = source(src);
        assert!(!writes.dynamic, "{src}");
        assert_eq!(writes.named, ["first"], "{src}");
    }
    for src in [
        // Re-parenting replaces no member.
        "Object.setPrototypeOf(this, new.target.prototype);",
        "Object.setPrototypeOf(this, N.prototype);",
        "this.__proto__ = N.prototype;",
        // A class's `prototype` property is not writable.
        "N.prototype = {};",
        // Reads.
        "var p = N.prototype; var f = p.first; if (p.first === f) {}",
        "var slice = Array.prototype.slice;",
        "var o = Object.create(N.prototype, {});",
        "class N { first() {} }",
    ] {
        let writes = source(src);
        assert!(!writes.dynamic && writes.named.is_empty(), "{src}");
    }
}

/// #19486: a prototype handed to other code, a late alias, and a member
/// written on any prototype-shaped base.
#[test]
fn source_member_writes_follow_escapes_late_aliases_and_any_prototype_base() {
    use super::source_prototype_member_writes as source;
    for src in [
        "function patch(p) { p.first = f; } patch(N.prototype);",
        "function patch(n, p) { p[n] = f; } patch('first', N.prototype);",
        "var p = N.prototype; function patch(q) { q.first = f; } patch(p);",
        "patch(Object.getPrototypeOf(new N([])));",
        "patch(new N([]).__proto__);",
        "[N.prototype].forEach(function (p) { p.first = f; });",
        "return [1, N.prototype];",
    ] {
        assert!(source(src).dynamic, "{src}");
    }
    for src in [
        "function patch(C) { C.prototype.first = f; } patch(N);",
        "[N].forEach(function (C) { C.prototype.first = f; });",
        "var p; p = N.prototype; p.first = f;",
        "var p;\np = N.prototype;\np.first = f;",
        "let p: any; p = N.prototype as any; (p as any).first = f;",
        "new N([]).__proto__.first = f;",
        "new N([]).constructor.prototype.first = f;",
        "Object.getPrototypeOf(new N([])).first = f;",
        "N.install = function () { this.prototype.first ??= f; };",
        // A variable may alias the class.
        "class N {} var C = N; C.prototype.first = f;",
    ] {
        let writes = source(src);
        assert!(!writes.dynamic, "{src}");
        assert_eq!(writes.named, ["first"], "{src}");
    }
    for src in [
        // Calls that hand the prototype to no writer.
        "var names = Object.keys(N.prototype);",
        "var parent = Object.getPrototypeOf(N.prototype);",
        "Object.freeze(N.prototype);",
        "var copy = Object.assign({}, N.prototype);",
        "var o = Object.create(N.prototype);",
        "Object.setPrototypeOf(this, N.prototype);",
        // Not calls, not array literals.
        "if (N.prototype) {}",
        "var t = typeof (N.prototype);",
        "var same = Object.getPrototypeOf(this) === N.prototype;",
        "var m = table[N.prototype];",
        "function N(prototype) {}",
        // A class handed to a call that writes no prototype member.
        "register(N);",
        // Reads and writes below a member.
        "var p; p = N.prototype; var f = p.first;",
        "N.prototype.first.calls = 0;",
        "var same = N.prototype.first == null;",
        "this.p = N.prototype; this.p.first = f;",
        "let p: Proto = make(); Proto.first = f;",
        // A declared name's prototype belongs to the statement rules.
        "class N {} N.prototype.first = wrap(N.prototype.first);",
        "function Other() {} Other.prototype.first = f;",
        "import Base from './base'; Base.prototype.first = f;",
        "class N {} (N.prototype as any).first = wrap(N.prototype.first);",
        "console.log(typeof N.prototype);",
    ] {
        let writes = source(src);
        assert!(!writes.dynamic && writes.named.is_empty(), "{src}");
    }
    // A rebound intrinsic receiver is not the intrinsic.
    assert!(source("var Object = mine; Object.keys(N.prototype);").dynamic);
}

/// The whole-source name questions a scan computes, and its result.
fn counted<T>(scan: impl FnOnce() -> T) -> (usize, T) {
    let before = WHOLE_SOURCE_NAME_READS.with(std::cell::Cell::get);
    let result = scan();
    (
        WHOLE_SOURCE_NAME_READS.with(std::cell::Cell::get) - before,
        result,
    )
}

/// A file of `calls` statements that each ask whether `Object`, `Reflect`
/// and `assert` are rebound and whether `Cart` is declared.
fn repeated_question_source(calls: usize, tail: &str) -> String {
    let mut source = String::from("class Cart { total() { return 1; } }\n");
    for index in 0..calls {
        source.push_str(&format!(
            "Object.create(Cart.prototype, d{index});\n\
             Object.keys(Cart.prototype);\n\
             Reflect.ownKeys(Cart.prototype);\n\
             assert.equal(Cart.prototype, d{index});\n\
             Object.prototype.hasOwnProperty.call(Cart.prototype, 'total');\n\
             Cart.prototype.m{index} = f;\n"
        ));
    }
    source.push_str(tail);
    source
}

#[test]
fn a_scan_reads_the_source_once_per_name_whatever_the_call_count() {
    let (few_reads, few) =
        counted(|| source_prototype_member_writes(&repeated_question_source(3, "")));
    let (many_reads, many) =
        counted(|| source_prototype_member_writes(&repeated_question_source(300, "")));
    assert_eq!(few, PrototypeWrites::default());
    assert_eq!(many, PrototypeWrites::default());
    assert!(few_reads > 0, "the fixture asks no whole-source question");
    assert_eq!(
        few_reads, many_reads,
        "whole-source reads grew with the number of calls"
    );

    let (few_reads, _) = counted(|| prototype_writes(&repeated_question_source(3, "")));
    let (many_reads, _) = counted(|| prototype_writes(&repeated_question_source(300, "")));
    assert!(few_reads > 0, "the fixture asks no whole-source question");
    assert_eq!(few_reads, many_reads);
}

#[test]
fn a_scan_asks_each_distinct_name_once_across_its_sub_scans() {
    // `Object`, `Reflect` and `assert` rebound, `Cart` declared: four
    // questions, although the call scan and the escape scan both ask about
    // `Object` and `assert`.
    let source = repeated_question_source(5, "");
    let (reads, _) = counted(|| source_prototype_member_writes(&source));
    assert_eq!(reads, 4);
    // `prototype_writes` runs no declared-name scan and no escape scan, and
    // its call scan asks only for the receivers it exempts.
    let (reads, _) = counted(|| prototype_writes(&source));
    assert_eq!(reads, 2);
}

#[test]
fn a_remembered_answer_is_the_answer_of_the_source_it_was_read_from() {
    // The same calls with the receiver rebound at the end of the file: the
    // calls before the binding lose their exemption too.
    let rebound = repeated_question_source(40, "const Object = fake;\n");
    let writes = source_prototype_member_writes(&rebound);
    assert!(writes.dynamic, "a rebound `Object.create` may write");

    let kept = repeated_question_source(40, "");
    assert!(!source_prototype_member_writes(&kept).dynamic);

    // `Cart` not declared in the file: each member write is named, in order.
    let undeclared = kept.replacen("class Cart", "class Basket", 1);
    let named = source_prototype_member_writes(&undeclared).named;
    let expected: Vec<String> = (0..40).map(|index| format!("m{index}")).collect();
    assert_eq!(named, expected);

    // One answer per name, not one answer for every name: `Cart` is declared
    // and `Tray` is not, whichever is asked first.
    for (first, second) in [("Cart", "Tray"), ("Tray", "Cart")] {
        let mixed = format!(
            "class Cart {{}}\n{first}.prototype.a = f;\n{second}.prototype.b = f;\n\
             {first}.prototype.c = f;\n"
        );
        let named = source_prototype_member_writes(&mixed).named;
        let expected: Vec<&str> = if first == "Tray" {
            vec!["a", "c"]
        } else {
            vec!["b"]
        };
        assert_eq!(named, expected, "{first} asked first");
    }
    // The same for the rebound question: `Reflect` is rebound and asked
    // first, `Object` is not, so `Object.keys` keeps its exemption and only a
    // `Reflect.ownKeys` call on the prototype may write.
    let one_rebound = "class Cart {}\nReflect.ownKeys(x);\nObject.keys(Cart.prototype);\n\
                       const Reflect = fake;\n";
    assert!(!source_prototype_member_writes(one_rebound).dynamic);
    let other_rebound = "class Cart {}\nObject.keys(Cart.prototype);\n\
                         Reflect.ownKeys(Cart.prototype);\nconst Reflect = fake;\n";
    assert!(source_prototype_member_writes(other_rebound).dynamic);
}

/// The bytes a scan's close searches read, and its result.
fn close_search_bytes<T>(scan: impl FnOnce() -> T) -> (usize, T) {
    let before = CLOSE_SEARCH_BYTES_READ.with(std::cell::Cell::get);
    let result = scan();
    (
        CLOSE_SEARCH_BYTES_READ.with(std::cell::Cell::get) - before,
        result,
    )
}

/// `jest.spyOn(N.prototype, 'm' <spaces>)` whose close parenthesis sits
/// `close_offset` bytes after the call's `(`.
fn spy_call_closing_at(close_offset: usize) -> String {
    let arguments = "N.prototype, 'm'";
    format!(
        "jest.spyOn({arguments}{});",
        " ".repeat(close_offset - arguments.len())
    )
}

#[test]
fn a_call_close_at_the_argument_limit_is_read_and_one_past_it_is_dynamic() {
    // Close exactly at the limit: the member is named.
    let at_limit = prototype_writes(&spy_call_closing_at(MAX_ARGUMENT_BYTES));
    assert_eq!(at_limit.named, ["m"]);
    assert!(!at_limit.dynamic);
    // One byte further: a dynamic write, as before the search was bounded.
    let past_limit = prototype_writes(&spy_call_closing_at(MAX_ARGUMENT_BYTES + 1));
    assert!(past_limit.named.is_empty());
    assert!(past_limit.dynamic);
    // A call that never closes, and one whose quote never closes.
    assert!(prototype_writes("jest.spyOn(N.prototype, 'm'").dynamic);
    assert!(prototype_writes("jest.spyOn(N.prototype, 'm);").dynamic);
    // Text after a close within the limit does not move it: an unclosed
    // quote later in the file leaves the call read.
    let then_unclosed = format!("{}\nconst s = 'open", spy_call_closing_at(40));
    let writes = prototype_writes(&then_unclosed);
    assert_eq!(writes.named, ["m"]);
    assert!(!writes.dynamic);
}

#[test]
fn a_call_close_search_stops_on_a_character_boundary() {
    // A two-, three- and four-byte character straddling the limit, inside a
    // string argument: the close after it is past the limit, and the search
    // does not split the character.
    for wide in ['\u{e9}', '\u{20ac}', '\u{1f600}'] {
        for lead in 1..wide.len_utf8() {
            // `lead` bytes of the character sit at or before the limit.
            let head = "N.prototype, '";
            let fill = MAX_ARGUMENT_BYTES + 1 - lead - head.len();
            let source = format!("jest.spyOn({head}{}{wide}');", "a".repeat(fill));
            let writes = prototype_writes(&source);
            assert!(writes.dynamic, "{wide:?} with {lead} byte(s) inside");
            assert!(writes.named.is_empty());
        }
        // The character ending exactly at the limit's last byte, then the
        // close at the limit: read.
        let head = "N.prototype, 'm', ";
        let source = format!(
            "jest.spyOn({head}{}{wide});",
            " ".repeat(MAX_ARGUMENT_BYTES - head.len() - wide.len_utf8())
        );
        let writes = prototype_writes(&source);
        assert_eq!(writes.named, ["m"], "{wide:?} ending at the limit");
        assert!(!writes.dynamic);
    }
}

#[test]
fn nested_wrapping_calls_are_not_each_read_to_their_close() {
    // `depth` calls each wrap the same large body, so each one's close lies
    // past the limit, near the end of the file.
    let depth = 200;
    let mut source = "wrap(function () {\n".repeat(depth);
    for index in 0..5000 {
        source.push_str(&format!("  check(value{index}, compute(value{index}));\n"));
    }
    source.push_str(&"});\n".repeat(depth));
    source.push_str("N.prototype.keep = 1;\n");
    let body_bytes = source.len() - depth * "wrap(function () {\n});\n".len();
    assert!(body_bytes > 10 * MAX_ARGUMENT_BYTES);

    let (read, writes) = close_search_bytes(|| prototype_writes(&source));
    // A wrapping call closes past the limit: dynamic, as before.
    assert!(writes.dynamic);
    // Each `wrap(` reads at most the limit; `function (` and the body's
    // calls close within their own few bytes, less than the source in all.
    // Unbounded, the `wrap(` calls alone read `depth` times the body.
    let bound = depth * (MAX_ARGUMENT_BYTES + 4) + source.len();
    assert!(bound < depth * body_bytes / 4);
    assert!(read <= bound, "{read} bytes read, bound {bound}");

    // A call that never closes reads the limit, not the rest of the file.
    let unclosed = format!(
        "jest.spyOn(N.prototype, compute{}",
        " ".repeat(40 * MAX_ARGUMENT_BYTES)
    );
    let (read, writes) = close_search_bytes(|| prototype_writes(&unclosed));
    assert!(writes.dynamic);
    assert!(read <= MAX_ARGUMENT_BYTES + 4, "{read} bytes read");
}

/// #21710: only allowlisted `Class.prototype` reads waive the old refusal.
#[test]
fn same_file_class_prototype_allowlisted_reads_are_not_mutations() {
    use super::same_file_class_prototype_may_be_mutated as mutated;
    for src in [
        "class Num { min() {} }\nfunction create() { return new Num(); }\ncreate.prototype = Num.prototype;\n",
        "class Num { min() {} }\nfunction create() { return new Num(); }\ncreate.prototype = Num.prototype;\nexport const other = 1;\n",
        "class Num { min() {} }\nfunction create() { return new Num(); }\ncreate.prototype = Num.prototype\nexport function later() {}\n",
        "class Num { min() {} }\nother.prototype = Num.prototype;\n",
        "class Num { min() {} }\nObject.create(Num.prototype);\n",
        "class Num { min() {} }\nimport assert from 'node:assert';\nassert.strictEqual(Num.prototype, p);\n",
        "class Num { min() {} }\nObject.keys(Num.prototype);\n",
        "class Num { min() {} }\nconst p = Object.getPrototypeOf(Num.prototype);\n",
        "class Num { min() {} }\nfunction create() {}\ncreate.prototype = Num.prototype;\nObject.keys(create.prototype);\n",
        "export class Num { min(n: number) { return n * 2; } }\nexport function create() { return new Num(); }\ncreate.prototype = Num.prototype;\n",
        "export class Num { min() {} }\nexport function create() { return new Num(); }\n\ncreate.prototype = Num.prototype;\n",
        "export class Num { min() {} }\nexport function create() { return new Num(); }\n// wire factory prototype\ncreate.prototype = Num.prototype;\n",
        "class Num { min() {} }\nfunction create() { return new Num(); }\ncreate.prototype = Num.prototype;\nexport default create;\n",
        "class Num { min() {} }\nfunction create() { return new Num(); }\n{\ncreate.prototype = Num.prototype;\n}\n",
        "class Num { min() {} }\nfunction create() { return new Num(); }\ncreate.prototype = Num.prototype;;\n",
        "class Num { min() {} }\nfunction create() { return new Num(); }\n;create.prototype = Num.prototype;\n",
    ] {
        assert!(!mutated(src, "Num"), "{src}");
    }
}

#[test]
fn same_file_class_prototype_disallowed_mentions_still_mutate() {
    use super::same_file_class_prototype_may_be_mutated as mutated;
    let patched = "(): any => 9";
    for src in [
        "class Num { min() {} }\nNum.prototype.min = () => true;\n",
        "class Num { min() {} }\nNum.prototype = {};\n",
        "class Num { min() {} }\nObject.assign(Num.prototype, { min: () => true });\n",
        "class Num { min() {} }\nNum.prototype.min.calls = 0;\n",
        "class Num { min() {} }\nvar p; p = Num.prototype;\n",
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nconst o = {{ p: Num.prototype }}; o.p.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nconst p = 1 ? Num.prototype : null; p.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\n(Num.prototype || {{}}).min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nfunction proto() {{ return Num.prototype; }} proto().min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nconst proto = () => Num.prototype; proto().min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nclass Hold {{ static p: any = Num.prototype; }} Hold.p.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nconst h: any = {{}}; h.p = Num.prototype; h.p.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nfunction patch(t: any = Num.prototype) {{ t.min = {patched}; }} patch();\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nconst p = Num.prototype satisfies any; p.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nconst p: any = Num.prototype;\np.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min(n) {{ return n * 2; }} }}\nconst nest = {{ inner: {{ ref: Num.prototype }} }}; Object.values(nest)[0].ref.min = {patched};\n"
        ),
        "class Num { min() {} }\nother.prototype = Num.prototype;\nother.prototype.min = () => true;\n",
        "class Num { min() {} }\nfunction create() {}\ncreate.prototype = Num.prototype; (create.prototype as any).min = () => true;\n",
        "class Num { min() {} }\nfunction create() {}\ncreate.prototype = Num.prototype;\n(create.prototype as any).min = () => true;\n",
        "class Num { min() {} }\nfunction create() {}\ncreate.prototype = Num.prototype export const other = 1;\n",
        "class Num { min() {} }\nfunction create() {}\ncreate.prototype = Num.prototype;\ncreate.prototype[\"min\"] = () => true;\n",
        "class Num { min() {} }\nfunction create() {}\ncreate.prototype = Num.prototype;\nObject.assign(create.prototype, { min: () => true });\n",
        "class Num { min() {} }\nfunction create() {}\ncreate.prototype = Num.prototype;\nObject.defineProperty(create.prototype, 'min', { value: () => true });\n",
        "class Num { min() {} }\nfunction create() {}\ncreate.prototype = Num.prototype;\nconst p = create.prototype;\np.min = () => true;\n",
        "class Num { min() {} }\nfunction create() {}\n(create as any).prototype = Num.prototype;\n",
        "class Num { min() {} }\nfunction create() {}\ncreate!.prototype = Num.prototype;\n",
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\n(create as any).prototype.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\n(create() as any).constructor.prototype.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\n(new Num() as any).constructor.prototype.min = {patched};\n"
        ),
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\n(create as any)['prototype'].min = {patched};\n"
        ),
        "class Num { min() {} }\nfunction create() {}\n(create as any).prototype = Num.prototype;\n(create as any).prototype.min = () => true;\n",
        "class Num { min() {} }\na.b.prototype = Num.prototype;\n",
        "class Num { min() {} }\nfunction create() {}\n(create).prototype = Num.prototype;\n",
        "class Num { min() {} }\nfunction create() {}\nconst q = create.prototype = Num.prototype;\n",
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\n(create as any)[`prototype`].min = {patched};\n"
        ),
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\n(create as any)[ 'prototype' ].min = {patched};\n"
        ),
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\n(create as any)['proto' + 'type'].min = {patched};\n"
        ),
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\nconst key = 'prototype'; (create as any)[key].min = {patched};\n"
        ),
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\nReflect.get(create, 'prototype').min = {patched};\n"
        ),
        &format!(
            "class Num {{ min() {{}} }}\nfunction create() {{}}\ncreate.prototype = Num.prototype;\nfor (const n of Object.getOwnPropertyNames(create)) if (n.startsWith('proto')) (create as any)[n].min = {patched};\n"
        ),
    ] {
        assert!(mutated(src, "Num"), "{src}");
    }
}
