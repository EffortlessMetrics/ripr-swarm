#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{
    PrototypeWrites, WHOLE_SOURCE_NAME_READS, prototype_writes,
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

/// #21710: reading `Class.prototype` must not count as replacing methods on it.
#[test]
fn same_file_class_prototype_reads_are_not_mutations() {
    use super::same_file_class_prototype_may_be_mutated as mutated;
    for src in [
        "class Num { min() {} }\nfunction create() { return new Num(); }\ncreate.prototype = Num.prototype;\n",
        "class Num { min() {} }\nother.prototype = Num.prototype;\n",
        "class Num { min() {} }\nexpect(Num.prototype).toBe(create.prototype);\n",
        "class Num { min() {} }\nconst copy = Object.assign({}, Num.prototype);\n",
        "class Num { min() {} }\nObject.create(Num.prototype);\n",
        "class Num { min() {} }\nimport assert from 'node:assert';\nassert.strictEqual(Num.prototype, p);\n",
        "class Num { min() {} }\nvar p; p = Num.prototype; var f = p.min;\n",
        "class Num { min() {} }\nNum.prototype.min.calls = 0;\n",
    ] {
        assert!(!mutated(src, "Num"), "{src}");
    }
}

#[test]
fn same_file_class_prototype_writes_still_mutate() {
    use super::same_file_class_prototype_may_be_mutated as mutated;
    for src in [
        "class Num { min() {} }\nNum.prototype.min = () => true;\n",
        "class Num { min() {} }\nNum.prototype = {};\n",
        "class Num { min() {} }\na = Num.prototype = {};\n",
        "class Num { min() {} }\nObject.assign(Num.prototype, { min: () => true });\n",
        "class Num { min() {} }\nObject.defineProperty(Num.prototype, 'min', { value: () => true });\n",
        "class Num { min() {} }\nReflect.defineProperty(Num.prototype, 'min', { value: () => true });\n",
        "class Num { min() {} }\ndelete Num.prototype.min;\n",
        "class Num { min() {} }\nNum.prototype['min'] = () => true;\n",
        "class Num { min() {} }\nconst p = Num.prototype; p.min = () => true;\n",
        "class Num { min() {} }\nvar { prototype: p } = Num; p.min = () => true;\n",
        "class Num { min() {} }\nfunction patch(x) { x.min = () => true; } patch(Num.prototype);\n",
        "class Num { min() {} }\nother.prototype = Num.prototype; other.prototype.min = () => true;\n",
    ] {
        assert!(mutated(src, "Num"), "{src}");
    }
}
