//! The reader against the results JavaScript gives (Node 22), and the inputs
//! it must refuse.

use super::pattern::Pattern;
use super::*;
use std::rc::Rc;

/// The value of `expression` as text, `None` when it is not read.
fn read(expression: &str) -> Option<String> {
    let source = format!("({expression});");
    parse_on_worker(Path::new("m.ts"), &source, |path, source, allocator| {
        let program = parsed(path, source, allocator)?;
        let [Statement::ExpressionStatement(only)] = program.body.as_slice() else {
            return None;
        };
        budget::start();
        let mut run = Run::new();
        let frame = run.frame(None, true, Vec::new());
        run.value(&only.expression, frame)?.written()
    })
    .ok()
    .flatten()
}

#[test]
fn built_in_calls_and_written_places_have_the_value_javascript_gives_them() {
    let cases = [
        (r#""abcabc".includes("a", 4)"#, r#"false"#),
        (r#""abc".startsWith("b", 1)"#, r#"true"#),
        (r#""abc".endsWith("b", 2)"#, r#"true"#),
        (r#""abc".startsWith("a", undefined)"#, r#"true"#),
        (r#"[1, , 3].length"#, r#"3"#),
        (r#"[1, , 3][1]"#, r#"undefined"#),
        (r#"[...[1, , 3]]"#, r#"[1, undefined, 3]"#),
        (r#"[...Array(2)]"#, r#"[undefined, undefined]"#),
        (r#"Array(3).fill(0)"#, r#"[0, 0, 0]"#),
        (r#"new Array(2).fill("a").join("-")"#, r#""a-a""#),
        (r#"new Array(1, 2)"#, r#"[1, 2]"#),
        (r#"Array.of(7)"#, r#"[7]"#),
        (r#"Array.from("ab")"#, r#"["a", "b"]"#),
        (
            r#"Array.from({ length: 3 }, (_, i) => i * 2)"#,
            r#"[0, 2, 4]"#,
        ),
        (r#"Array.from([1, 2], (x) => x + 1)"#, r#"[2, 3]"#),
        (r#"Number.isSafeInteger(9007199254740992)"#, r#"false"#),
        (r#"Number.isSafeInteger(-5)"#, r#"true"#),
        (r#"Number.isSafeInteger("5")"#, r#"false"#),
        (r#"Number.MAX_VALUE > 1e300"#, r#"true"#),
        (r#"Number.isNaN(Number.NaN)"#, r#"true"#),
        (r#"Math.pow(2, 10)"#, r#"1024"#),
        (r#"Math.sqrt(2)"#, r#"1.4142135623730951"#),
        (r#"Object.is(NaN, NaN)"#, r#"true"#),
        (r#"Object.is(0, -0)"#, r#"false"#),
        (r#"Object.is("a", "a")"#, r#"true"#),
        (
            r#"Object.assign({ a: 1 }, { b: 2 }, null, { a: 3 })"#,
            r#"{ a: 3, b: 2 }"#,
        ),
        (r#""a" instanceof String"#, r#"false"#),
        (r#"[1] instanceof Array"#, r#"true"#),
        (r#"[1] instanceof Object"#, r#"true"#),
        (r#"({}) instanceof Array"#, r#"false"#),
        (r#"/a/ instanceof RegExp"#, r#"true"#),
        (r#"((a) => a === a)([1])"#, r#"true"#),
        (r#"((a) => [a].includes(a))({ x: 1 })"#, r#"true"#),
        (r#"[1] === [1]"#, r#"false"#),
        (r#"({}) == ({})"#, r#"false"#),
        (
            r#"((a) => { const b = [1, 2]; b[0] = a; b[2] = 5; return b; })(9)"#,
            r#"[9, 2, 5]"#,
        ),
        (
            r#"((a) => { const b = { n: 1 }; b.n++; ++b.n; return b.n-- + b.n; })()"#,
            r#"5"#,
        ),
        (
            r#"((a) => { const b = [3]; b[0]--; return b; })()"#,
            r#"[2]"#,
        ),
        (r#"[].constructor === Array"#, r#"true"#),
        (r#"Object([1, 2])"#, r#"[1, 2]"#),
        (
            r#"("a=1".match(/(.)=(.)/) || []).splice(1)"#,
            r#"["a", "1"]"#,
        ),
        (r#"[1, 2].toString()"#, r#""1,2""#),
        (r#"({ a: 1 }).toString()"#, r#""[object Object]""#),
        (r#"true.toString()"#, r#""true""#),
        (
            r#"JSON.stringify({ a: "x\"\n", b: [1, undefined, NaN], c: undefined, d: { e: null } }) === '{"a":"x\\"\\n","b":[1,null,null],"d":{"e":null}}'"#,
            "true",
        ),
        (r#"((k) => ({ [k]: 1, a: 2 })[k])(Symbol.for("k"))"#, "1"),
        (r#"Symbol.for("a") === Symbol.for("a")"#, "true"),
        (r#"typeof Symbol.for("a")"#, r#""symbol""#),
        (r#"decodeURIComponent("a%20b%3D")"#, r#""a b=""#),
        (
            r#"((s) => { try { return decodeURIComponent(s); } catch { return s; } })("%41")"#,
            r#""A""#,
        ),
        (
            r#"`${[1, [2, null]]} ${{ a: 1 }}`"#,
            r#""1,2, [object Object]""#,
        ),
        (r#"[1] + 2"#, r#""12""#),
        (
            r#"((n) => { try { if (n > 1) { throw new Error("x"); } return n; } catch (e) { return -1; } })(2)"#,
            "-1",
        ),
        (r#"String.raw`a/\d`.length"#, "4"),
    ];
    for (expression, expected) in cases {
        assert_eq!(read(expression).as_deref(), Some(expected), "{expression}");
    }
}

#[test]
fn a_place_without_a_value_or_an_array_two_names_hold_is_not_read() {
    for expression in [
        "Array(3).map(() => 1)",
        "((s) => { try { return decodeURIComponent(s); } catch { return s; } })(\"%\")",
        "((s) => { try { return decodeURIComponent(s); } catch { return s; } })(\"%E4%F6\")",
        "[1, , 3].join()",
        "((a) => { const b = a; b[0] = 1; return a; })([2])",
        "((a) => Object.assign(a, { b: 1 }))({})",
        "((a) => { const b = []; b[3] = a; return b; })(1)",
        "Array(-1)",
        "Object(1)",
        "\"isPrototypeOf\" in {}",
        "((a) => a)([]) instanceof Array.from",
    ] {
        assert_eq!(read(expression), None, "{expression}");
    }
}

/// Every expression reads as written beside it.
fn assert_values(cases: &[(&str, &str)]) {
    let misses: Vec<String> = cases
        .iter()
        .filter_map(|(expression, expected)| {
            let found = read(expression);
            (found.as_deref() != Some(*expected))
                .then(|| format!("{expression}: expected {expected}, read {found:?}"))
        })
        .collect();
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

#[test]
fn collections_and_built_in_classes_have_the_value_javascript_gives_them() {
    assert_values(&[
        ("[...new Set([3, 1, 3, 2])]", "[3, 1, 2]"),
        ("new Set([NaN, NaN, 0, -0]).size", "2"),
        (
            "(() => { const s = new Set(); s.add(1).add(2); s.delete(1); return [...s, s.has(1), s.has(2)]; })()",
            "[2, false, true]",
        ),
        (
            r#"(() => { const m = new Map(); m.set("a", 1).set("b", 2).set("a", 3); return [...m]; })()"#,
            r#"[["a", 3], ["b", 2]]"#,
        ),
        (
            r#"(() => { const m = new Map([["a", 1]]); m.set("b", 2); m.delete("a"); return [m.size, m.get("a"), m.get("b")]; })()"#,
            "[1, undefined, 2]",
        ),
        (
            r#"(() => { const m = new Map([["a", 1], ["b", 2]]); const out = []; m.forEach((v, k) => { out.push(k + v); }); return out; })()"#,
            r#"["a1", "b2"]"#,
        ),
        (
            r#"(() => { const out = []; for (const [k, v] of new Map([["a", 1], ["b", 2]])) { out.push(v + k); } return out; })()"#,
            r#"["1a", "2b"]"#,
        ),
        (
            "(() => { const s = new Set([1]); const add = (t) => { t.add(2); }; add(s); return s.size; })()",
            "2",
        ),
        (r#"Array.from(new Map([["a", 1]]).keys())"#, r#"["a"]"#),
        (
            "Array.from(new Set([1, 2]).values(), (x) => x * 2)",
            "[2, 4]",
        ),
        (r#"[...new Map([["a", 1]]).entries()]"#, r#"[["a", 1]]"#),
        (
            "(() => { const s = new Set([1, 2]); s.clear(); return s.size; })()",
            "0",
        ),
        (
            "(() => { const k = { a: 1 }; const m = new Map([[k, 1]]); return [m.has(k), m.has({ a: 1 })]; })()",
            "[true, false]",
        ),
        (r#"new Set("aab").size"#, "2"),
        (
            r#"Array.from({ length: 2, 0: "a", 1: "b" })"#,
            r#"["a", "b"]"#,
        ),
        (
            r#"Array.from({ length: 3, 1: "b" })"#,
            r#"[undefined, "b", undefined]"#,
        ),
        ("(function () { return arguments.length; })(1, 2)", "2"),
        (
            "(function () { return Array.from(arguments); })(1, 2)",
            "[1, 2]",
        ),
        (
            "(function () { return [...arguments].concat(3); })(1, 2)",
            "[1, 2, 3]",
        ),
        (
            "(function () { return ((x) => arguments[0] + x)(5); })(1, 2)",
            "6",
        ),
        (
            "(function () { return Object.prototype.toString.call(arguments); })()",
            r#""[object Arguments]""#,
        ),
        (
            "(function () { return Array.isArray(arguments); })()",
            "false",
        ),
        (
            "(function () { return Array.prototype.slice.call(arguments, 1); })(1, 2, 3)",
            "[2, 3]",
        ),
        ("(function (a, b) { return a - b; }).call(null, 5, 3)", "2"),
        (
            "(function (a, b) { return a - b; }).apply(null, [5, 3])",
            "2",
        ),
        (
            "(() => { let n = 0; try { n = 1; } finally { n = n + 1; } return n; })()",
            "2",
        ),
        ("(() => { try { return 1; } finally { 2; } })()", "1"),
        (
            r#"(() => { try { throw new Error("x"); } catch { return "caught"; } finally { 2; } })()"#,
            r#""caught""#,
        ),
        (
            "Object.prototype.toString.call(new Map())",
            r#""[object Map]""#,
        ),
        (
            "Object.prototype.toString.call(new Set())",
            r#""[object Set]""#,
        ),
        (
            "Object.prototype.toString.call(new Date())",
            r#""[object Date]""#,
        ),
        (
            r#"Object.prototype.toString.call(new TypeError("x"))"#,
            r#""[object Error]""#,
        ),
        (
            r#"Object.prototype.toString.call({ [Symbol.toStringTag]: "Error" })"#,
            r#""[object Error]""#,
        ),
        ("Object.prototype.toString.call(null)", r#""[object Null]""#),
        ("Object.prototype.toString.call(3n)", r#""[object BigInt]""#),
        (
            "Object.prototype.toString.call(Object.getPrototypeOf(new Date()))",
            r#""[object Object]""#,
        ),
        (
            "Object.prototype.toString.call(Object.getPrototypeOf([1]))",
            r#""[object Array]""#,
        ),
        ("Object.getPrototypeOf({}) === Object.prototype", "true"),
        ("Object.getPrototypeOf([]) === Object.prototype", "false"),
        (
            "Object.getPrototypeOf(Object.getPrototypeOf([])) === Object.prototype",
            "true",
        ),
        ("Object.getPrototypeOf(Object.prototype)", "null"),
        ("Object.getPrototypeOf(Object.create(null))", "null"),
        ("({}).constructor === Object", "true"),
        ("[].constructor === Array", "true"),
        ("new Date().constructor === Date", "true"),
        ("Object.create(null).constructor", "undefined"),
        ("Object.create(null).a", "undefined"),
        ("Object.keys(Object.create(null))", "[]"),
        (r#""toString" in Object.create(null)"#, "false"),
        ("Object.keys({ ...Object.create(null), a: 1 })", r#"["a"]"#),
        (
            "Object.keys({ b: 1, 2: 1, a: 1, 1: 1 })",
            r#"["1", "2", "b", "a"]"#,
        ),
        (r#"Object.keys({ [Symbol.for("k")]: 1 })"#, "[]"),
        ("Object.entries([5, 6])", r#"[["0", 5], ["1", 6]]"#),
        ("Object.keys(3)", "[]"),
        (
            "JSON.stringify({ b: 1, 2: 1, 1: 3 })",
            r#""{\"1\":3,\"2\":1,\"b\":1}""#,
        ),
        (r#"Object.hasOwn({ a: 1 }, "a")"#, "true"),
        (r#"Object.hasOwn({ a: 1 }, "toString")"#, "false"),
        (
            r#"Object.prototype.hasOwnProperty.call({ a: 1 }, "b")"#,
            "false",
        ),
        (r#"({ a: 1 }).hasOwnProperty("a")"#, "true"),
        (r#"Object.hasOwn(Date, "prototype")"#, "true"),
        (r#"new TypeError("x") instanceof Error"#, "true"),
        ("new Date() instanceof Error", "false"),
        ("new Map() instanceof Object", "true"),
        (r#"new File(["a"], "a") instanceof Blob"#, "true"),
        ("Number.isNaN(new Date().valueOf())", "false"),
        (r#"Number.isNaN(new Date("").getTime())"#, "true"),
        (r#"Number.isNaN(new Date("_").getTime())"#, "true"),
        ("new Date(5.7).getTime()", "5"),
        (r#"new Date("2020-02-28").getTime()"#, "1582848000000"),
        (
            r#"new Date("2024-03-01T01:02:03Z").getTime()"#,
            "1709254923000",
        ),
        (
            r#"new Date("1999-12-28T23:59:59.250Z").getTime()"#,
            "946425599250",
        ),
        ("typeof new Date().valueOf()", r#""number""#),
        ("typeof 3n", r#""bigint""#),
        ("2n + 3n", "5n"),
        ("-7n / 2n", "-3n"),
        ("-7n % 3n", "-1n"),
        ("3n > 2n", "true"),
        ("3n === 3n", "true"),
        ("0n ? 1 : 2", "2"),
        ("Number(12n)", "12"),
        ("typeof Symbol.iterator", r#""symbol""#),
        ("typeof [][Symbol.iterator]", r#""function""#),
        (r#"typeof "a"[Symbol.iterator]"#, r#""function""#),
        ("typeof (3)[Symbol.iterator]", r#""undefined""#),
        ("typeof ({})[Symbol.iterator]", r#""undefined""#),
        ("typeof new Set()[Symbol.iterator]", r#""function""#),
        (
            "typeof (function* () {})()[Symbol.iterator]",
            r#""function""#,
        ),
        (r#"Symbol("a") === Symbol("a")"#, "false"),
        (r#"typeof Symbol("a")"#, r#""symbol""#),
        ("Math.max(0, 0)", "0"),
        ("Math.max(1, NaN)", "NaN"),
        ("(5).valueOf()", "5"),
        ("(5).length", "undefined"),
        ("true.valueOf()", "true"),
        (r#"/^[a-f]+$/u.test("abc")"#, "true"),
        ("new Set([1]) === new Set([1])", "false"),
        ("[] === Object.prototype", "false"),
        ("Number.parseInt === Number", "false"),
        ("Date.name", r#""Date""#),
    ]);
    // The clock, a collection another call made or a loop changes, an
    // iterator with a name, and a promise that settles.
    for expression in [
        "new Date().getTime() > 0",
        "new Date().getTime() === 5",
        "new Date(\"2020-01-01T00:00:00\").getTime()",
        "new Date(\"May\").getTime()",
        "((s) => { s.add(1); return s.size; })(new Set())",
        "(() => { const s = new Set([1]); for (const x of s) { s.delete(x); } return s.size; })()",
        "(() => { const i = new Set([1]).values(); return [...i]; })()",
        "(() => { const i = new Set([1]).values(); return Array.from(i); })()",
        "new Promise((resolve) => { resolve(1); }) instanceof Promise",
        "(() => { const s = Symbol(); return typeof s; })()",
        "new Set([1]).union(new Set([2])).size",
        "(function () { return arguments.callee; })()",
    ] {
        assert_eq!(read(expression), None, "{expression}");
    }
}

#[test]
fn an_expression_has_the_value_javascript_gives_it() {
    let cases = [
        (
            r#""Hello, World!".replace(/[^a-z0-9]+/gi, "-")"#,
            r#""Hello-World-""#,
        ),
        (r#""  a b ".replace(/^\s+|\s+$/g, "")"#, r#""a b""#),
        (r#""a~b~".replace(/~/g, "$&$&")"#, r#""a~~b~~""#),
        (r#""a~b~".replace("~", "$$")"#, r#""a$b~""#),
        (r#""a-b-c".replaceAll("-", "")"#, r#""abc""#),
        (
            r#""abcabc".replace(/b/g, (m, at) => m.toUpperCase() + at)"#,
            r#""aB1caB4c""#,
        ),
        (r#""a,b;c".split(/[,;]/)"#, r#"["a", "b", "c"]"#),
        (r#""abc".split("")"#, r#"["a", "b", "c"]"#),
        (r#""a.b".split(".")"#, r#"["a", "b"]"#),
        (r#""".split(",")"#, r#"[""]"#),
        (r#""abc".slice(-2)"#, r#""bc""#),
        (r#""abc".slice(2, 1)"#, r#""""#),
        (r#""abc".substring(2, 0)"#, r#""ab""#),
        (r#""abc".substring(-1, 2)"#, r#""ab""#),
        (r#""abc".at(-1)"#, r#""c""#),
        (r#""abc".charAt(9)"#, r#""""#),
        (r#""abc".charCodeAt(1)"#, "98"),
        (r#""abc".charCodeAt(9)"#, "NaN"),
        (r#""abc"[1]"#, r#""b""#),
        (r#""abc"[5]"#, "undefined"),
        (r#""abcb".indexOf("b")"#, "1"),
        (r#""abcb".lastIndexOf("b")"#, "3"),
        (r#""ab".padStart(5, "xy")"#, r#""xyxab""#),
        (r#""ab".padEnd(1)"#, r#""ab""#),
        (r#""ab".repeat(3)"#, r#""ababab""#),
        (r#""a".concat(1, true, null)"#, r#""a1truenull""#),
        (r#"/^x/.test("xa") && /a$/i.test("xA")"#, "true"),
        (
            r#""a=1".match(/(\w)=(\d)(!)?/)"#,
            r#"["a=1", "a", "1", undefined]"#,
        ),
        (r#""a1b2".match(/\d/g)"#, r#"["1", "2"]"#),
        (r#""ab".match(/\d/g)"#, "null"),
        (r#""ab".match(/\d/)"#, "null"),
        ("[1, 2, 3].map((x) => x * 2).filter((x) => x > 2)", "[4, 6]"),
        ("[1, 2, 3].reduce((sum, x) => sum + x)", "6"),
        (r#"[1, 2, 3].reduce((sum, x) => sum + x, "")"#, r#""123""#),
        ("[[1], [2, 3]].flatMap((x) => x)", "[1, 2, 3]"),
        (r#"["b", "a", "C"].slice().sort()"#, r#"["C", "a", "b"]"#),
        ("[10, 9, 1].slice().sort()", "[1, 10, 9]"),
        (
            "((xs) => [...xs].sort((a, b) => b - a))([1, 2]).sort()",
            "[1, 2]",
        ),
        (
            "((xs) => { const ys = xs.map((x) => x + 1); return ys; })([1, 2]).reverse()",
            "[3, 2]",
        ),
        ("((xs) => ({ xs }))([2, 1]).xs.sort()", "[1, 2]"),
        ("((xs) => xs)([2, 1]).sort()", "[1, 2]"),
        ("[10, 9, 1].slice().sort((a, b) => a - b)", "[1, 9, 10]"),
        // V8 asks only whether the second of two items goes first, and these
        // two comparators never or always say so for equal items.
        ("[2, 1].slice().sort((a, b) => (a > b ? 1 : 0))", "[2, 1]"),
        (
            "[2, 1, 2].slice().sort((a, b) => (a > b ? 1 : -1))",
            "[1, 2, 2]",
        ),
        ("[3, 1, 2].slice().sort((a, b) => a < b)", "[3, 1, 2]"),
        ("(({ a, b = 2 }) => a === b)({ a: { c: 3 } })", "false"),
        (
            "((o) => { const { a, b = 2 } = o; return a === b; })({ a: { c: 3 } })",
            "false",
        ),
        ("((o) => o.a === 2)({ a: { c: 3 } })", "false"),
        ("\"12px\".replace(/a/g, \"$1\")", "\"12px\""),
        ("((s) => parseFloat(s))(\"a1b22\")", "NaN"),
        ("((s) => +s)(\"a1b22\")", "NaN"),
        ("Math.max(0, -0)", "0"),
        ("Object.is(Math.min(0, -0), -0)", "true"),
        ("Object.is(Math.min(-0, 0), -0)", "true"),
        ("Object.is(Math.max(-0, 0), 0)", "true"),
        ("Number(\"0x1f\")", "31"),
        ("Number(\"0x1g\")", "NaN"),
        ("Number(\"1e3\")", "1000"),
        ("Number(\"1e\")", "NaN"),
        ("Number(\"5.\")", "5"),
        ("Number(\".\")", "NaN"),
        ("Number(\"-Infinity\") < 0", "true"),
        ("Number(\"inf\")", "NaN"),
        ("Number(\"1_000\")", "NaN"),
        ("Number(\"-0x1f\")", "NaN"),
        ("\"abc\".replace(\"b\", \"$1$\")", "\"a$1$c\""),
        ("\"abc\".replace(/b/, \"$x\")", "\"a$xc\""),
        ("[1, 2, 3].slice().reverse()", "[3, 2, 1]"),
        ("[1, NaN].includes(NaN)", "true"),
        ("[1, NaN].indexOf(NaN)", "-1"),
        (r#"[1, null, undefined, "a"].join("-")"#, r#""1---a""#),
        ("[1, 2, 3].slice(-2, -1)", "[2]"),
        ("[1, 2].concat([3], 4)", "[1, 2, 3, 4]"),
        ("[1, 2].find((x) => x > 5)", "undefined"),
        ("[1, 2].findIndex((x) => x > 5)", "-1"),
        ("[].every((x) => x)", "true"),
        ("[].some((x) => x)", "false"),
        ("[1, 2].at(-3)", "undefined"),
        ("Math.round(2.5)", "3"),
        ("Math.round(-2.5)", "-2"),
        ("Math.round(-0.4)", "0"),
        ("Math.round(0.49999999999999994)", "0"),
        ("Math.max(1, 3, 2)", "3"),
        ("Math.min(1, 3, -2)", "-2"),
        ("Math.sign(-3)", "-1"),
        ("Math.trunc(-1.5)", "-1"),
        (r#"Number("12.5")"#, "12.5"),
        (r#"Number("")"#, "0"),
        (r#"Number("abc")"#, "NaN"),
        ("Number(null)", "0"),
        ("Number(undefined)", "NaN"),
        ("+true", "1"),
        (r#"-"3""#, "-3"),
        (r#"parseInt("12px")"#, "12"),
        (r#"parseInt("-7", 10)"#, "-7"),
        (r#"parseInt("x")"#, "NaN"),
        (r#"parseInt("ff", 16)"#, "255"),
        (r#"parseInt("129", 8)"#, "10"),
        (r#"parseInt("z", 36)"#, "35"),
        (r#"parseFloat("12px")"#, "12"),
        (r#"parseFloat(" -1.50kg")"#, "-1.5"),
        (r#"parseFloat(".5.5")"#, "0.5"),
        (r#"parseFloat("1.")"#, "1"),
        (r#"parseFloat("2e3x")"#, "2000"),
        (r#"parseFloat("2e+")"#, "2"),
        (r#"parseFloat("-.")"#, "NaN"),
        (r#"parseFloat("0x1f")"#, "0"),
        (r#"parseFloat("+Infinity1") > 1e300"#, "true"),
        (r#"parseFloat("")"#, "NaN"),
        (r#"parseFloat(7.25)"#, "7.25"),
        (r#"["1.5", "x"].map(parseFloat)"#, "[1.5, NaN]"),
        (r#""a,b,c".split(",", 2)"#, r#"["a", "b"]"#),
        (r#""a,b,c".split(",", 0)"#, "[]"),
        (r#""abc".split("", 2)"#, r#"["a", "b"]"#),
        ("[1, [2, [3, [4]]]].flat()", "[1, 2, [3, [4]]]"),
        ("[1, [2, [3, [4]]]].flat(2)", "[1, 2, 3, [4]]"),
        ("[1, [2]].flat(0)", "[1, [2]]"),
        (
            r#"encodeURIComponent("a b/c?d=e&f'(!)*~-_.")"#,
            r#""a%20b%2Fc%3Fd%3De%26f'(!)*~-_.""#,
        ),
        (
            r##"encodeURI("a b/c?d=e&f#g[1]%")"##,
            r##""a%20b/c?d=e&f#g%5B1%5D%25""##,
        ),
        ("Number.isInteger(5.5)", "false"),
        (r#"Number.isInteger("5")"#, "false"),
        (r#"Number.isNaN("a")"#, "false"),
        (r#"isNaN("a")"#, "true"),
        ("(1.005).toFixed(1)", r#""1.0""#),
        ("(1234.5678).toFixed(2)", r#""1234.57""#),
        ("(0.1 + 0.2)", "0.30000000000000004"),
        ("1 / 3", "0.3333333333333333"),
        ("1e21 > 1", "true"),
        ("(100).toString()", r#""100""#),
        ("String(1.50)", r#""1.5""#),
        ("String([1].length)", r#""1""#),
        (r#"Boolean("")"#, "false"),
        ("typeof null", r#""object""#),
        ("typeof undefined", r#""undefined""#),
        ("typeof (() => 1)", r#""function""#),
        ("typeof [1]", r#""object""#),
        ("null == undefined", "true"),
        ("null == 0", "false"),
        (r#"null ?? "x""#, r#""x""#),
        (r#"0 ?? "x""#, "0"),
        (r#"0 || "x""#, r#""x""#),
        (r#""" && "x""#, r#""""#),
        (r#""a" < "b""#, "true"),
        (r#""10" < "9""#, "true"),
        (r#""10" < 9"#, "false"),
        ("null >= 0", "true"),
        ("undefined > 0", "false"),
        ("2 ** 10", "1024"),
        ("7 % -3", "1"),
        ("-7 % 3", "-1"),
        (r#"1 + "2""#, r#""12""#),
        ("1 + true", "2"),
        ("1 + null", "1"),
        (r#""a" + undefined"#, r#""aundefined""#),
        ("({ a: 1, ...{ b: 2 }, a: 3 })", "{ a: 3, b: 2 }"),
        ("Object.keys({ b: 1, a: 2 })", r#"["b", "a"]"#),
        ("Object.values({ b: 1, a: 2 })", "[1, 2]"),
        ("Object.entries({ b: 1 })", r#"[["b", 1]]"#),
        ("({ a: { b: 1 } })?.a?.b", "1"),
        ("(null)?.a.b.c", "undefined"),
        ("({ a: null }).a?.b", "undefined"),
        (r#""a" in { a: 1 }"#, "true"),
        (
            "(({ a = 5, ...rest }) => [a, rest])({ b: 1 })",
            "[5, { b: 1 }]",
        ),
        ("(([a, , b = 9]) => a + b)([1, 2])", "10"),
        ("((a, ...rest) => rest)(1, 2, 3)", "[2, 3]"),
        ("((a, b = a + 1) => b)(1, undefined)", "2"),
        ("Array.isArray([])", "true"),
        (r#"[..."abc"]"#, r#"["a", "b", "c"]"#),
        (r#"[1, 2, 3].length > 2 ? "many" : "few""#, r#""many""#),
    ];
    let misses: Vec<String> = cases
        .iter()
        .filter_map(|(expression, expected)| {
            let found = read(expression);
            (found.as_deref() != Some(*expected))
                .then(|| format!("{expression}: expected {expected}, read {found:?}"))
        })
        .collect();
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

#[test]
fn a_bit_operator_works_on_32_bits() {
    for (expression, expected) in [
        ("1 << 2", "4"),
        ("1 << 31", "-2147483648"),
        ("1 << 32", "1"),
        ("1 << -1", "-2147483648"),
        ("-9 >> 1", "-5"),
        ("-9 >>> 28", "15"),
        ("-1 >>> 0", "4294967295"),
        ("5.9 | 0", "5"),
        ("-5.9 | 0", "-5"),
        ("4294967297 | 0", "1"),
        ("2147483648 | 0", "-2147483648"),
        ("-2147483649 | 0", "2147483647"),
        ("1e21 | 0", "-559939584"),
        ("NaN | 0", "0"),
        ("Infinity | 1", "1"),
        (r#""6" & 3"#, "2"),
        ("6 ^ 3", "5"),
        ("true | 4", "5"),
        ("~5", "-6"),
        ("~~-3.7", "-3"),
        ("~NaN", "-1"),
        ("null | 2", "2"),
        (
            "((h) => { h ^= 7; h <<= 3; h >>>= 1; return h; })(-9)",
            "2147483584",
        ),
        (
            r#"[..."abc"].reduce((h, c) => ((h << 5) - h + c.charCodeAt(0)) | 0, 0)"#,
            "96354",
        ),
    ] {
        assert_eq!(read(expression).as_deref(), Some(expected), "{expression}");
    }
}

#[test]
fn an_expression_outside_the_model_is_not_read() {
    let cases = [
        "Date.now()",
        "Math.random()",
        "new Map()",
        "this",
        "\"\u{e9}\".length",
        "(0.5).toFixed(0)",
        "[2, 1].sort",
        // Something else holds the array that is sorted.
        "((xs) => ((ys) => ys)(xs).sort())([2, 1])",
        "((xs) => { const f = () => xs; return f().sort(); })([2, 1])",
        "((o) => (() => o.xs)().reverse())({ xs: [2, 1] })",
        "((m) => m.get(1).sort())(new Map([[1, [2, 1]]]))",
        "((keep) => keep().sort())(((xs) => () => xs)([2, 1]))",
        "\"a\".localeCompare(\"b\")",
        "(null).a",
        "\"ab\".replace(/(a)/, \"$1\")",
        "\"a1b\".split(/(\\d)/)",
        "/a/g.test(\"a\")",
        "/(?<=a)/.test(\"a\")",
        "(() => { throw 1; })()",
        "(function f() { return f; })()",
        "((n) => { while (true) { n = n + 1; } })(0)",
        "((f) => f(f))((f) => f(f))",
        "1n << 2n",
        "1n | 1",
        "~1n",
        "parseInt(\"0x1f\", 16)",
        "parseInt(\"1\", 1)",
        "\"1\" == 1",
    ];
    let read: Vec<&str> = cases
        .into_iter()
        .filter(|expression| read(expression).is_some())
        .collect();
    assert!(read.is_empty(), "read: {read:?}");
}

#[test]
fn a_pattern_finds_what_javascript_finds() {
    budget::start();
    type Case<'t> = (&'t str, &'t str, &'t str, &'t [(usize, usize)]);
    let cases: [Case<'_>; 9] = [
        ("~", "g", "a~b~", &[(1, 2), (3, 4)]),
        ("[^a-z0-9]+", "gi", "Hello, World!x", &[(5, 7), (12, 13)]),
        ("a*?b", "", "aaab", &[(0, 4)]),
        ("(a|ab)(c|bcd)", "", "abcd", &[(0, 4)]),
        ("\\bfoo\\b", "g", "foo food foo", &[(0, 3), (9, 12)]),
        ("(?:x|y){2,3}", "g", "xyxyxx", &[(0, 3), (3, 6)]),
        ("a*", "g", "baac", &[(0, 0), (1, 3), (3, 3), (4, 4)]),
        ("[\\w.-]+", "g", "a.b-c d", &[(0, 5), (6, 7)]),
        (".", "g", "a\nb", &[(0, 1), (2, 3)]),
    ];
    for (source, flags, text, expected) in cases {
        let found =
            Pattern::parse(source, flags).and_then(|pattern| pattern.matches(text, pattern.global));
        assert_eq!(found.as_deref(), Some(expected), "/{source}/{flags}");
    }
    // More backtracking than allowed is no answer, not "no match".
    let slow = Pattern::parse("(a+)+$", "")
        .map(|pattern| pattern.find("aaaaaaaaaaaaaaaaaaaaaaaaaaaaab", 0));
    assert_eq!(slow, Some(None));
}

/// The reading of one edit: `@@` in `source` stands for `old`, then `new`.
fn unseen(source: &str, old: &str, new: &str, test: &str, observed: &[&str]) -> Option<Unseen> {
    versions(None, (source, old, new), test, observed, |_, _| None)
}

/// `class` names the class and the member that is the owner, instead of `f`.
pub(super) fn versions(
    class: Option<(&str, &str)>,
    (source, old, new): (&str, &str, &str),
    test: &str,
    observed: &[&str],
    load: impl Fn(&Path, &str) -> Option<(PathBuf, String)> + Send + 'static,
) -> Option<Unseen> {
    let line = source.lines().position(|line| line.contains("@@"))?;
    let start: usize = source.split_inclusive('\n').take(line).map(str::len).sum();
    let text = source.lines().nth(line)?;
    let span = |with: &str| -> Option<Range<u32>> {
        let end = start + text.replace("@@", with).len();
        Some(u32::try_from(start).ok()?..u32::try_from(end).ok()?)
    };
    let mut observations = Vec::new();
    for text in observed {
        observations.push(Observed {
            text: (*text).to_string(),
            start: test
                .find(&format!("expect({text}"))
                .and_then(|at| u32::try_from(at + "expect(".len()).ok()),
            by_content: true,
            throws: text.starts_with("() =>"),
            equality: None,
            expected: None,
            computed: None,
        });
    }
    change_is_unseen(
        OwnerVersions {
            file: PathBuf::from("m.ts"),
            name: class.map_or("f", |(_, member)| member).to_string(),
            class: class.map(|(class, _)| class.to_string()),
            old_source: source.replace("@@", old),
            before_edit: None,
            new_source: source.replace("@@", new),
            old_line: span(old)?,
            new_line: span(new)?,
            load: Box::new(load),
        },
        vec![ObservingFile {
            path: PathBuf::from("m.test.ts"),
            source: test.to_string(),
            receivers: Vec::new(),
            observed: observations,
        }],
    )
}

#[test]
fn an_unseen_edit_comes_with_a_call_that_tells_the_versions_apart() -> Result<(), String> {
    let unseen = unseen(
        "export function f(s: string) {\n  return @@;\n}\n",
        "[\"a\", \"b\"].includes(s)",
        "[\"a\", \"b\", \"c\"].includes(s)",
        "import { f } from \"./m\";\nit(\"c\", () => {\n  expect(f('abc')).toBe(false);\n});\n",
        &["f('abc')"],
    )
    .ok_or("the edit was not read as unseen")?;
    assert_eq!(
        unseen.example,
        Some(Example {
            call: "f(\"c\")".to_string(),
            before: "false".to_string(),
            after: "true".to_string(),
        })
    );
    Ok(())
}

/// An empty list gives an empty list on both versions (#21477).
#[test]
fn an_empty_list_is_asked_about_with_items() -> Result<(), String> {
    let unseen = unseen(
        "export function f(xs: number[]) {\n  return xs.map((x) => @@);\n}\n",
        "x * 2",
        "x * 3",
        "import { f } from \"./m\";\nit(\"c\", () => { expect(f([])).toEqual([]); });\n",
        &["f([])"],
    )
    .ok_or("the edit was not read as unseen")?;
    let call = unseen.example.map(|example| example.call);
    assert_eq!(call.as_deref(), Some("f([2, 3])"));
    Ok(())
}

/// The changed number is asked about however often the line repeats another.
#[test]
fn a_line_with_many_numbers_is_asked_about_at_the_changed_one() -> Result<(), String> {
    let unseen = unseen(
        "export function f(y: number) {\n  return (y % 4 === 0 && y % 100 !== 0) || @@ === 0;\n}\n",
        "y % 400",
        "y % 300",
        "import { f } from \"./m\";\nit(\"c\", () => { expect(f(2024)).toBe(true); });\n",
        &["f(2024)"],
    )
    .ok_or("the edit was not read as unseen")?;
    let call = unseen.example.map(|example| example.call);
    assert_eq!(call.as_deref(), Some("f(400)"));
    Ok(())
}

#[test]
fn an_input_that_tells_the_versions_apart_is_found_near_the_tested_one() -> Result<(), String> {
    let returned = |given: &str| format!("export function f({given}) {{\n  return @@;\n}}\n");
    let cases = [
        (returned("xs: number[]"), "xs.slice(0, 3)", "xs.slice(0, 2)", "f([1])"),
        (returned("xs: string[]"), "xs.slice().reverse()", "xs.slice()", "f(['a'])"),
        (returned("xs: number[]"), "xs[xs.length - 1]", "xs[0]", "f([4])"),
        (returned("s: string"), "s.split(',')", "s.split(',', 2)", "f('a,b')"),
        (returned("s: string"), "encodeURIComponent(s)", "encodeURI(s)", "f('ab')"),
        (returned("xs: any[]"), "xs.flat(2)", "xs.flat(1)", "f([1, [2]])"),
        (returned("o: object"), "Object.keys(o).sort()", "Object.keys(o)", "f({ a: 1, b: 2 })"),
        (returned("a: object, b: object"), "{ ...a, ...b }", "{ ...b, ...a }", "f({ x: 1 }, { y: 2 })"),
        (returned("s: string"), "parseFloat(s)", "Number(s)", "f('12')"),
        (returned("s: string"), "parseInt(s, 10)", "Number(s)", "f('12')"),
        (returned("s: string"), "s.split(/\\s+/)", "s.split(' ')", "f('ab')"),
        (returned("xs: number[]"), "[...xs].sort((a, b) => a - b)", "[...xs].sort()", "f([1, 2])"),
        (returned("xs: number[]"), "xs.slice()", "[...new Set(xs)]", "f([])"),
        // The bound stands on another line, or in a constant of the file.
        (
            "export function f(n: number) {\n  let r = 0;\n  while (n > 10) {\n    n -= 10;\n    r += @@;\n  }\n  return r;\n}\n".to_string(),
            "1",
            "2",
            "f(3)",
        ),
        (
            "const N = 100;\nexport function f(s: string) {\n  return @@;\n}\n".to_string(),
            "s",
            "s.slice(0, N)",
            "f('foo')",
        ),
    ];
    for (source, old, new, call) in cases {
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"c\", () => {{ expect({call}).toEqual(0); }});\n"
        );
        unseen(&source, old, new, &test, &[call])
            .ok_or_else(|| format!("{old} to {new} on {call} was not read as unseen"))?;
    }
    Ok(())
}

#[test]
fn the_order_of_members_counts_only_where_the_code_can_see_it() {
    let test = "import { f } from \"./m\";\nit(\"c\", () => { expect(f({ b: 2 })).toEqual({ a: 1, b: 2 }); });\n";
    let source = "export function f(d: object) {\n  return @@;\n}\n";
    let read = |old: &str, new: &str| unseen(source, old, new, test, &["f({ b: 2 })"]).is_some();
    assert!(read("({ ...d, a: 1 })", "({ a: 1, ...d })"));
    assert!(!read(
        "Object.keys({ ...d, a: 1 })",
        "Object.keys({ a: 1, ...d })"
    ));
}

#[test]
fn a_name_the_test_binds_itself_is_not_the_owner() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let read = |test: &str| unseen(source, "n * 2", "n * 3", test, &["f(0)"]).is_some();
    assert!(read(
        "import { f } from \"./m\";\nit(\"c\", () => { expect(f(0)).toBe(0); });\n"
    ));
    // Shadowed, mocked, or never imported.
    assert!(!read(
        "import { f } from \"./m\";\nit(\"c\", () => { const f = (n: number) => n; expect(f(0)).toBe(0); });\n"
    ));
    assert!(!read(
        "import { f } from \"./m\";\nvi.mock(\"./m\");\nit(\"c\", () => { expect(f(0)).toBe(0); });\n"
    ));
    assert!(!read("it(\"c\", () => { expect(f(0)).toBe(0); });\n"));
}

#[test]
fn a_pattern_captures_what_javascript_captures() {
    budget::start();
    let cases: [(&str, &str, &[Option<&str>]); 9] = [
        (
            "([^#?]*)(\\?[^#]*)?(#.*)?",
            "/a?b",
            &[Some("/a"), Some("?b"), None],
        ),
        (
            "(a|ab)(c|bcd)(d*)",
            "abcd",
            &[Some("a"), Some("bcd"), Some("")],
        ),
        // Each round starts without what an earlier round captured.
        ("(?:(a)|b)*", "ab", &[None]),
        (
            "(z)((a+)?(b+)?(c))*",
            "zaacbbbcac",
            &[Some("z"), Some("ac"), Some("a"), None, Some("c")],
        ),
        ("(?=(a+))a*b\\1", "aab", &[]),
        ("(?=(a+))a", "baaac", &[Some("aaa")]),
        ("/(?=[A-Za-z]:)(.)", "/x/c:", &[Some("c")]),
        ("(a)(?!b)", "abac", &[Some("a")]),
        ("(?!(a))b", "b", &[None]),
    ];
    for (source, text, expected) in cases {
        let groups = Pattern::parse(source, "")
            .and_then(|pattern| pattern.capture(text, 0)?)
            .map(|(_, groups)| {
                let read = |(from, to): (usize, usize)| text.get(from..to);
                groups
                    .into_iter()
                    .map(|at| at.and_then(read))
                    .collect::<Vec<_>>()
            });
        // A back reference is not read.
        let expected = (!source.ends_with("\\1")).then(|| expected.to_vec());
        assert_eq!(groups, expected, "/{source}/ on {text}");
    }
}

#[test]
fn a_table_driven_test_is_read_one_row_at_a_time() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let read = |test: &str, observed: &str| {
        let test = format!("import {{ f }} from \"./m\";\n{test}\n");
        unseen(source, "n * 2", "n * 3", &test, &[observed]).is_some()
    };
    for (rows, value) in [("[0, 0]", true), ("[0, 5]", false)] {
        for test in [
            format!("for (const n of {rows}) {{ it(\"t\", () => {{ expect(f(n)).toBe(0); }}); }}"),
            format!("{rows}.forEach((n) => {{ it(\"t\", () => {{ expect(f(n)).toBe(0); }}); }});"),
            format!(
                "const rows = {rows};\nit.each(rows)(\"%i\", (n) => {{ expect(f(n)).toBe(0); }});"
            ),
        ] {
            assert_eq!(read(&test, "f(n)"), value, "{test}");
        }
    }
    let names = "for (const n in { 0: 1 }) { it(\"t\", () => { expect(f(Number(n))).toBe(0); }); }";
    assert!(read(names, "f(Number(n))"));
    // The test changes the row before the assertion reads it.
    for change in ["row.push(1);", "row[0] = 1;"] {
        assert!(!read(
            &format!(
                "for (const row of [[0]]) {{ it(\"t\", () => {{ {change} expect(f(row.length)).toBe(0); }}); }}"
            ),
            "f(row.length)"
        ));
        assert!(!read(
            &format!(
                "for (const row of [[0]]) {{ it(\"t\", () => {{ {change} expect(f(row[0])).toBe(0); }}); }}"
            ),
            "f(row[0])"
        ));
    }
    assert!(!read(
        "for (let n of [0]) { it(\"t\", () => { n = 5; expect(f(n)).toBe(0); }); }",
        "f(n)"
    ));
    // A table the reader cannot run gives no answer.
    assert!(!read(
        "for (const n of load()) { it(\"t\", () => { expect(f(n)).toBe(0); }); }",
        "f(n)"
    ));
}

#[test]
fn a_table_row_reads_only_the_imported_owner() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let row = "import { f } from \"./m\";\nit.each([[0, 0]])(\"%i\", (n, want) => { expect(f(n)).toBe(want); });\n";
    let read =
        |test: &str, observed: &str| unseen(source, "n * 2", "n * 3", test, &[observed]).is_some();
    // The extractor hands over the text with the row's values in it.
    assert!(read(row, "f(0)"));
    assert!(!read(row, "f(zero)"));
    // `f` also names something else in the file.
    let shadowed = format!("{row}it(\"d\", () => {{ const f = () => 1; f(); }});\n");
    assert!(!read(&shadowed, "f(0)"));
}

#[test]
fn state_outside_the_call_ends_the_reading() {
    let test = "import { f } from \"./m\";\nit(\"c\", () => { expect(f(0)).toBe(0); });\n";
    let read = |source: &str| unseen(source, "n * 2", "n * 3", test, &["f(0)"]).is_some();
    // A constant table only read here is fine.
    assert!(read(
        "const T = [0];\nexport function f(n: number) {\n  return @@ + T[0];\n}\n"
    ));
    for source in [
        "let seen = 0;\nexport function f(n: number) {\n  seen += 1;\n  return @@;\n}\n",
        "const T: number[] = [0];\nexport function f(n: number) {\n  T.push(n);\n  return @@ + T[0];\n}\n",
        "export const T: number[] = [0];\nexport function f(n: number) {\n  return @@ + T[0];\n}\n",
        "import { T } from \"./t\";\nexport function f(n: number) {\n  return @@ + T;\n}\n",
        "export function f(n: number) {\n  return @@ + Date.now() * 0;\n}\n",
    ] {
        assert!(!read(source), "{source}");
    }
}

#[test]
fn an_edit_that_changes_nothing_is_not_called_unseen() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let test = "import { f } from \"./m\";\nit(\"c\", () => { expect(f(3)).toBe(6); });\n";
    assert!(unseen(source, "n + n", "n * 2", test, &["f(3)"]).is_none());
}

/// Runs the reading with `src/h.ts` beside the owner's file.
fn unseen_beside(helper: &str, test: &str, observed: &str) -> bool {
    let helper = helper.to_string();
    let source = "export function f(a: number, b: number) {\n  return a @@ b;\n}\n";
    let test = format!("import {{ f }} from \"./m\";\n{test}");
    versions(
        None,
        (source, "+", "-"),
        &test,
        &[observed],
        move |_, name| (name == "./h").then(|| (PathBuf::from("h.ts"), helper.clone())),
    )
    .is_some()
}

#[test]
fn an_assertion_that_never_runs_sees_nothing() {
    let read = |body: &str| {
        let test = format!("it(\"t\", () => {{\n  const r = f(1, 2);\n{body}\n}});\n");
        unseen_beside("", &test, "r")
    };
    assert!(read("  if (r === 99) expect(r).toBe(3);"));
    assert!(read("  if (r) return;\n  expect(r).toBe(3);"));
    assert!(read("  if (r) {\n    return;\n  }\n  expect(r).toBe(3);"));
    assert!(read("  if (r) {} else { expect(r).toBe(3); }"));
    // It runs on one version, on both, or nobody can say.
    assert!(!read("  if (r === 3) expect(r).toBe(3);"));
    assert!(!read("  if (r === -1) return;\n  expect(r).toBe(3);"));
    assert!(!read("  if (!r) return;\n  expect(r).toBe(3);"));
    assert!(!read("  if (process.env.CI) expect(r).toBe(3);"));
}

#[test]
fn a_helper_of_the_test_runs_with_the_version_under_test() {
    let read = |helper: &str, observed: &str| {
        let test = format!(
            "import {{ h }} from \"./h\";\nit(\"t\", () => {{ expect({observed}).toBe(3); }});\n"
        );
        unseen_beside(helper, &test, observed)
    };
    let second = "export const h = (_: number, b: number) => b;\n";
    assert!(read(second, "h(f(1, 2), 3)"));
    assert!(!read(second, "h(3, f(1, 2))"));
    let kind = "export const h = (g: unknown) => (typeof g === \"function\" ? 3 : 0);\n";
    assert!(!read(kind, "h(() => f(1, 2))"));
    assert!(!read(
        "export const h = (g: () => number) => g();\n",
        "h(() => f(1, 2))"
    ));
    // A helper file that this reader cannot follow gives no answer.
    assert!(!read(
        "import { x } from \"p\";\nexport const h = x;\n",
        "h(f(1, 2), 3)"
    ));
}

#[test]
fn a_line_reads_only_the_names_it_takes_from_around_it() {
    let read = |line: &str| {
        let file =
            "import { tidy } from \"./tidy\";\nexport function f(x: any) {\n  return tidy(x);\n}\n";
        names_from_around(Path::new("m.ts"), file, line).map(|names| names.join(" "))
    };
    for (line, names) in [
        ("return xs.filter((v: any) => v > 1);", Some("xs")),
        ("return { size: xs.size, n };", Some("xs n")),
        (
            "const top = Math.max(...tidy(xs)); f(top as Top);",
            Some("xs"),
        ),
        ("result.push(undefined, gone);", Some("result gone")),
        ("if (gone) {", None),
    ] {
        assert_eq!(read(line).as_deref(), names, "{line}");
    }
}

#[test]
fn a_fallback_no_input_uses_is_unseen() {
    let read = |source: &str, old: &str, new: &str, observed: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"t\", () => {{ expect({observed}).toBe(3); }});\n"
        );
        unseen(source, old, new, &test, &[observed])
            .and_then(|unseen| unseen.example)
            .map(|example| example.call)
    };
    let source = "export function f(a?: number) {\n  return @@;\n}\n";
    assert_eq!(
        read(source, "a ?? 7", "a ?? 8", "f(3)").as_deref(),
        Some("f()")
    );
    assert_eq!(
        read(source, "(a ?? 7) + 1", "(a ?? 8) + 1", "f(3)").as_deref(),
        Some("f()")
    );
    assert_eq!(
        read(
            source,
            "a === undefined ? 7 : a",
            "a === undefined ? 8 : a",
            "f(3)"
        )
        .as_deref(),
        Some("f()")
    );
    let member = "export function f(o: { a?: number }) {\n  return @@;\n}\n";
    assert_eq!(
        read(member, "o.a ?? 7", "o.a ?? 8", "f({ a: 3 })").as_deref(),
        Some("f({})")
    );
    assert_eq!(read(source, "a ?? 7", "a ?? 8", "f()"), None);
}

/// `Boolean(..)` reads like `!!(..)`, unless a file gives the name another
/// meaning (#21991).
#[test]
fn a_boolean_call_is_read_like_a_double_negation() {
    let source = "export function f(n: number) {\n  return @@;\n}\n";
    let blind = |source: &str, top: &str, observed: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\n{top}it(\"t\", () => {{ expect({observed}).toBe(true); }});\n"
        );
        unseen(source, "n + 1", "n * 2", &test, &[observed]).is_some()
    };
    assert!(blind(source, "", "!!(f(1) === 2)"));
    assert!(blind(source, "", "Boolean(f(1) === 2)"));
    assert!(blind(source, "", "Boolean(f(1) === 2 && f(1) < 3)"));
    assert!(blind(source, "", "!Boolean(f(1) === 9)"));
    assert!(!blind(source, "", "Boolean(f(2) === 3)"));
    assert!(!blind(
        source,
        "const Boolean = (v: any) => log(v);\n",
        "Boolean(f(1) === 2)"
    ));
    let own = format!("import {{ Boolean }} from \"./own\";\n{source}");
    // The test file's `Boolean` is still the built-in; the owner's is not.
    assert!(blind(&own, "", "Boolean(f(1) === 2)"));
    let calls_own = own.replace("@@", "Boolean(n) ? @@ : 0");
    assert!(!blind(&calls_own, "", "!!(f(1) === 2)"));
    let calls = source.replace("@@", "Boolean(n) ? @@ : 0");
    assert!(blind(&calls, "", "!!(f(1) === 2)"));
    // The name in another scope does not stop a check that never calls it.
    let echo = "function echo(Boolean: any) { return Boolean; }\n";
    let beside = format!("{echo}{source}");
    assert!(blind(&beside, "", "!!(f(1) === 2)"));
    assert!(blind(source, echo, "!!(f(1) === 2)"));
    assert!(blind(&beside, "", "Boolean(f(1) === 2)"));
    assert!(!blind(source, echo, "Boolean(f(1) === 2)"));
}

#[test]
fn a_change_of_the_sign_of_zero_alone_has_no_example() {
    let source = "export function f(a: number, b: number) {\n  return @@;\n}\n";
    let test = "import { f } from \"./m\";\nit(\"t\", () => { expect(f(8, 2)).toBe(4); });\n";
    assert!(unseen(source, "a / b + 0", "a / b", test, &["f(8, 2)"]).is_none());
    assert!(unseen(source, "a / b + 1", "a / b", test, &["f(8, 2)"]).is_none());
}

#[test]
fn state_that_a_returned_closure_keeps_ends_the_reading() {
    let source = "export function f(n: number) {\n  let i = n;\n  return { get: () => (@@ ? 9 : i++), at: () => i };\n}\n";
    let test = "import { f } from \"./m\";\nconst k = f(1);\nit(\"a\", () => { expect(k.get()).toBe(1); });\nit(\"b\", () => { expect(k.get()).toBe(2); });\n";
    assert!(unseen(source, "i > 2", "i > 1", test, &["k.get()"]).is_none());
}

#[test]
fn a_second_name_of_a_constant_is_followed_only_while_it_is_read() {
    let read = |line: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\nconst rows = [1, 2];\nit(\"t\", () => {{\n  const again = rows;\n  {line}\n  expect(f(rows)).toEqual(again);\n}});\n"
        );
        unseen(
            "export function f(items: number[]) {\n  return items.slice(@@);\n}\n",
            "0, 3",
            "0, 4",
            &test,
            &["f(rows)"],
        )
        .is_some()
    };
    assert!(read(""));
    assert!(!read("again.push(3);"));
    assert!(!read("change(again);"));
}

/// Loops that never end, or whose values grow without end, over the tested
/// input or one near it. Each reading must stop by itself, with no answer.
const RUNAWAY: [(&str, &str); 33] = [
    ("while (true) {}", "nothing"),
    ("for (;;) {}", "an empty loop"),
    (
        "let a: number[] = [1]; for (let i = 0; i < 1e9; i++) a = [...a, ...a];",
        "doubles a list",
    ),
    (
        "let a: number[] = [1]; for (;;) a = a.concat(a);",
        "joins a list to itself",
    ),
    (
        "let a: number[] = []; for (let i = 0; i < 1e9; i++) a = [...a, i];",
        "copies a list to add to it",
    ),
    (
        "const a: number[] = []; for (;;) a.push(1);",
        "adds to a list",
    ),
    (
        "const a: number[] = []; for (;;) a.unshift(1);",
        "adds to the front of a list",
    ),
    (
        "const a: number[] = []; for (;;) a.push(...a);",
        "adds a list to itself",
    ),
    (
        "let a: any = []; for (;;) a = [a, a];",
        "nests a list in itself twice",
    ),
    ("let a: any = []; for (;;) a = { a };", "nests an object"),
    (
        "let a: any = []; for (let i = 0; i < 60; i++) a = [a, a]; a.map((b: any) => b); if ([a] === [a]) {}",
        "shares one list many times",
    ),
    ("let s = 'ab'; for (;;) s = s + s;", "doubles a text"),
    (
        "let s = 'ab'; for (;;) s = `${s}${s}`;",
        "doubles a text in a template",
    ),
    (
        "let s = 'ab'; for (;;) s = s.replace(/b/g, 'bbbb');",
        "grows a text by replacing",
    ),
    (
        "for (;;) 'abcdefghi'.repeat(200).split('');",
        "splits a text",
    ),
    (
        "for (;;) 'abcdefghi'.repeat(200).toUpperCase();",
        "copies a text",
    ),
    (
        "for (;;) /(a|aa)+$/.test('aaaaaaaaaaaab');",
        "searches with a slow pattern",
    ),
    (
        "/(a*)*(a*)*b/.test('a'.repeat(1000));",
        "searches with a pattern that never ends",
    ),
    (
        "const o: any = {}; for (let i = 0; ; i++) o[`k${i}`] = i;",
        "adds members",
    ),
    (
        "let o: any = {}; for (let i = 0; ; i++) o = { ...o, [`k${i}`]: i };",
        "copies members",
    ),
    (
        "const g = (n: number): number => g(n + 1); g(0);",
        "calls itself",
    ),
    (
        "const g = (n: number): number => (n < 2 ? n : g(n - 1) + g(n - 2)); g(60);",
        "calls itself twice",
    ),
    (
        "const fs: any[] = []; for (let i = 0; ; i++) fs.push(() => i);",
        "makes functions",
    ),
    (
        "const a = 'a'.repeat(500).split(''); for (;;) a.map((x) => a.filter((y) => x === y));",
        "searches a list for each item",
    ),
    (
        "const m = new Map(); for (let i = 0; ; i++) m.set(i, i);",
        "adds to a map",
    ),
    (
        "const m = new Map(); m.set('m', m); if (new Set([m]).has(m)) return [m];",
        "puts a map in itself",
    ),
    (
        "let s = new Set([1]); for (;;) s = new Set([s, 1]);",
        "nests a set",
    ),
    (
        "for (;;) Array.from({ length: 2000 }, (_, i) => i);",
        "builds lists",
    ),
    (
        "for (;;) try { throw new Error('a'); } catch {}",
        "throws and catches",
    ),
    (
        "const t = '1'.repeat(8000); for (;;) Number(t);",
        "reads a long number",
    ),
    (
        "for (;;) /(?:LONG)/.test('');",
        "reads a long pattern again",
    ),
    (
        "const t = 'a'.repeat(1900); for (;;) /[LONG]z/.test(t);",
        "searches with a long class",
    ),
    ("for (;;) ({ MANY });", "builds a wide object"),
];

#[test]
fn a_runaway_loop_ends_the_reading() {
    for (body, name) in RUNAWAY {
        let body = body.replace("LONG", &"bcdefghijklmn".repeat(600));
        let many: String = (0..2_000).map(|at| format!("k{at}: 1, ")).collect();
        let body = body.replace("MANY", &many);
        let source = format!(
            "export function f(x: number, on = true): any {{\n  {body}\n  return @@ && on;\n}}\n"
        );
        // The work is the same each time; a busy machine may stretch one try.
        let mut quickest = std::time::Duration::MAX;
        for _ in 0..3 {
            let begin = std::time::Instant::now();
            let read = unseen(
                &source,
                "x > 5",
                "x >= 5",
                "import { f } from \"./m\";\nit(\"c\", () => {\n  expect(f(3)).toBe(false);\n});\n",
                &["f(3)"],
            );
            quickest = quickest.min(begin.elapsed());
            assert!(read.is_none(), "{name}");
            if quickest.as_secs() < 1 {
                break;
            }
        }
        assert!(quickest.as_secs() < 1, "{name}: {quickest:?}");
    }
}

#[test]
fn two_returned_functions_are_not_read_as_a_difference() {
    let differ = |old: &str, new: &str| {
        results_differ(
            OwnerVersions {
                file: PathBuf::from("m.ts"),
                name: "f".to_string(),
                old_source: old.to_string(),
                before_edit: None,
                new_source: new.to_string(),
                old_line: 0..old.len() as u32,
                new_line: 0..new.len() as u32,
                class: None,
                load: Box::new(|_, _| None),
            },
            &["11".to_string()],
        )
    };
    let source = |operator: &str, value: &str| {
        format!("export function f(x: number) {{ return x {operator} 10 ? {value} : 0; }}")
    };
    let versions = |value: &str| differ(&source(">", value), &source(">=", value));
    assert_eq!(versions("1"), Some(false));
    assert_eq!(versions("(() => 1)"), None);
    // Chai's `equal(0)` passes for `-0`.
    let signed = differ(&source("===", "-0"), &source(">=", "-0"));
    assert_eq!(signed, Some(false));
    assert_eq!(versions("{ run: () => 1 }"), None);
    assert_eq!(differ(&source("===", "1"), &source(">=", "1")), Some(true));
    // `toEqual` passes for both results.
    let arms = |first: &str, second: &str| {
        let source = |operator: &str| {
            format!(
                "export function f(x: number) {{ return x {operator} 11 ? {first} : {second}; }}"
            )
        };
        differ(&source(">"), &source(">="))
    };
    assert_eq!(arms("{ a: 1, b: 2 }", "{ b: 2, a: 1 }"), Some(false));
    assert_eq!(arms("{ a: 1, b: undefined }", "{ a: 1 }"), Some(false));
    assert_eq!(arms("{ a: 1, b: null }", "{ a: 1 }"), Some(true));
    assert_eq!(arms("[1, { a: 1 }]", "[1, { a: 2 }]"), Some(true));
    // Another function of the file can hand out the inner object.
    let limits = |held: &str, read: &str| {
        let source = |operator: &str| {
            format!(
                "const c = {held}; export function f(x: number) {{ return x {operator} c.{read}; }}"
            )
        };
        differ(&source(">"), &source(">="))
    };
    assert_eq!(limits("{ lim: 11 }", "lim"), Some(true));
    assert_eq!(limits("{ inner: { lim: 11 } }", "inner.lim"), None);
}

#[test]
fn each_round_of_a_loop_has_its_own_variable() {
    let source = "export function f(n: number): number[] {\n  const fs: (() => number)[] = [];\n  for (let i = 0; i < n; i++) fs.push(() => i);\n  return fs.map((g) => @@);\n}\n";
    let reads = |new: &str, test: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"c\", () => {{\n  expect({test}).toEqual([]);\n}});\n"
        );
        unseen(source, "g()", new, &test, &["f(2)"]).is_some()
    };
    // `f(2)` gives [0, 1], which no constant gives.
    assert!(!reads("2", "f(2)"));
    assert!(!reads("0", "f(2)"));
    // 0 and 1 are their own squares.
    assert!(reads("g() * g()", "f(2)"));
}

/// JavaScript visits the items the body of `for (const x of list)` adds to
/// `list`, which the reader does not follow.
#[test]
fn a_list_that_grows_while_it_is_walked_is_not_read() {
    let reads = |start: &str, body: &str, call: &str| {
        let source = format!(
            "export function f(n: number): number {{\n  const todo = {start};\n  const seen: number[] = [];\n  let sum = 0;\n  for (const x of todo) {{\n    sum += @@;\n    {body}\n  }}\n  return sum;\n}}\n"
        );
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"c\", () => {{\n  expect({call}).toBe(0);\n}});\n"
        );
        unseen(&source, "x * 2", "x", &test, &[call]).is_some()
    };
    for body in [
        "if (x < 3) todo.push(x + 1);",
        "if (x < 3) todo.unshift(x + 1);",
        "if (x < 3) todo.push(...[x + 1]);",
        "if (x < 3) { const add = () => todo.push(x + 1); add(); }",
    ] {
        assert!(!reads("[n]", body, "f(0)"), "{body}");
    }
    // Nothing was added, or another list grew: both versions add up to 0.
    for body in ["if (x > 3) todo.push(x + 1);", "seen.push(x);", ""] {
        assert!(reads("[n]", body, "f(0)"), "{body}");
    }
    // The list may grow again once the loop is over.
    let source = "export function f(n: number): number {\n  const todo = [n];\n  let sum = 0;\n  for (const x of todo) sum += @@;\n  todo.push(n);\n  return sum + todo.length;\n}\n";
    let test = "import { f } from \"./m\";\nit(\"c\", () => {\n  expect(f(0)).toBe(2);\n});\n";
    assert!(unseen(source, "x * 2", "x", test, &["f(0)"]).is_some());
}

/// JavaScript reads a `Set` or a `Map` as the loop goes on.
#[test]
fn a_collection_written_to_while_it_is_walked_is_not_read() {
    let run = |body: &str| {
        read(&format!(
            "(() => {{ const out = []; {body} return out; }})()"
        ))
    };
    for body in [
        "const s = new Set([1, 2]); for (const x of s) { out.push(x); if (x < 3) { s.delete(x); s.add(x + 2); } }",
        "const m = new Map([[1, 1], [2, 2]]); for (const [k, v] of m) { out.push(v); m.set(2, 9); }",
        "const m = new Map([[1, 1]]); for (const k of m.keys()) { out.push(k); if (k < 3) m.set(k + 1, 0); }",
        "const s = new Set([1, 2]); s.forEach((x) => { out.push(x); if (x < 3) { s.delete(x); s.add(x + 2); } });",
        "const s = new Set([1]); const all = s.values(); s.add(2); out.push(...all);",
    ] {
        assert_eq!(run(body), None, "{body}");
    }
    for (body, found) in [
        (
            "const s = new Set([1, 2]); const t = new Set(); for (const x of s) { out.push(x); s.add(x); t.add(x); }",
            "[1, 2]",
        ),
        (
            "const m = new Map([[1, 5]]); for (const v of m.values()) out.push(v); m.set(2, 6); out.push(m.size);",
            "[5, 2]",
        ),
    ] {
        assert_eq!(run(body).as_deref(), Some(found), "{body}");
    }
}

/// A file may replace a built-in function in ways that the text of the owner
/// and of the assertion does not show.
#[test]
fn a_file_that_may_replace_a_builtin_is_not_read() {
    let reads = |module: &str, test: &str| {
        let source =
            format!("{module}export function f(s: string): boolean {{\n  return @@;\n}}\n");
        let test = format!(
            "{test}import {{ f }} from \"./m\";\nit(\"c\", () => {{\n  expect(f(\"a\")).toBe(true);\n}});\n"
        );
        unseen(
            &source,
            "Number.isInteger(s.trim().length) && s.length < 3",
            "Number.isInteger(s.trim().length) && s.length < 4",
            &test,
            &["f(\"a\")"],
        )
        .is_some()
    };
    assert!(reads("", ""));
    assert!(reads("import \"node:fs\";\n", "import \"vitest\";\n"));
    assert!(reads(
        "const n = Number(\"1\");\n",
        "const n = [\"1\"].map(Number);\n"
    ));
    for text in [
        "import \"./setup\";\n",
        "const M = Number;\nM.isInteger = () => false;\n",
        "Number.isInteger = () => false;\n",
        "(String.prototype as any).trim = () => \"\";\n",
        "(String as any)[\"prototype\"].trim = () => \"\";\n",
        "Object.getPrototypeOf(\"\").trim = () => \"\";\n",
    ] {
        assert!(!reads(text, ""), "module: {text}");
        assert!(!reads("", text), "test: {text}");
    }
    // A name of the file's own changes only what that file reads.
    let own = "namespace Number {\n  export const isInteger = (n: any) => false;\n}\n";
    assert!(!reads(own, ""));
    assert!(reads("", own));
}

#[test]
fn a_default_no_test_replaces_can_hide_an_edit() {
    let source = "export function f(a: number, b = 1) {\n  return @@;\n}\n";
    let reads = |call: &str, new: &str| {
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"c\", () => {{\n  expect({call}).toBe(3);\n}});\n"
        );
        unseen(source, "a * b", new, &test, &[call]).is_some()
    };
    // `3 * 1` is `3 / 1`; `f(3, 2)` would tell.
    assert!(reads("f(3)", "a / b"));
    assert!(!reads("f(3)", "a + b"));
    assert!(!reads("f(1, 3)", "a / b"));
    // No default value tells `a * b` from `b * a`.
    assert!(!reads("f(3)", "b * a"));
}

/// `await expect(Promise.resolve(f(5))).resolves.toBe(true)` compares what the
/// promise holds, not which promise it is.
#[test]
fn a_promise_is_compared_by_what_it_holds() {
    let observed = Observed {
        text: "Promise.resolve(f(5))".to_string(),
        start: None,
        by_content: false,
        expected: Some("true".to_string()),
        computed: None,
        throws: false,
        equality: None,
    };
    budget::start();
    let promise = |flag| [Value::Promise(Rc::new(Value::Bool(flag)))];
    assert!(observed.agree(&promise(true), &promise(true)));
    assert!(!observed.agree(&promise(false), &promise(true)));
    assert!(observed.very_one(&promise(false), &promise(true)).is_none());
}

#[test]
fn a_callback_that_throws_alike_on_both_versions_sees_nothing() {
    let read = |old: &str, new: &str, observed: &[&str]| {
        let expects: String = observed
            .iter()
            .map(|text| format!("expect({text}).toThrow();"))
            .collect();
        let test = format!("import {{ f }} from \"./m\";\nit(\"t\", () => {{ {expects} }});\n");
        unseen(
            "export function f(n: number) {\n  if (@@) {\n    throw new RangeError(`bad ${n}`);\n  }\n  return n;\n}\n",
            old,
            new,
            &test,
            observed,
        )
        .and_then(|unseen| unseen.example)
        .map(|example| (example.call, example.before, example.after))
    };
    // Every call throws the same error; `f(0)` tells the versions apart.
    assert_eq!(
        read("n < 0", "n <= 0", &["() => f(-1)"]),
        Some(("f(0)".into(), "0".into(), "a thrown RangeError".into()))
    );
    // One version throws and the other does not.
    assert_eq!(
        read("n < 0", "n <= 0", &["() => f(-1)", "() => f(0)"]),
        None
    );
    // The text of the error differs.
    let message = "export function f(n: number) {\n  throw new RangeError(@@);\n}\n";
    let test =
        "import { f } from \"./m\";\nit(\"t\", () => { expect(() => f(1)).toThrow(\"a\"); });\n";
    assert!(unseen(message, "\"a\"", "\"b\"", test, &["() => f(1)"]).is_none());
}

#[test]
fn a_value_of_the_test_inside_a_list_is_read_while_nothing_writes_to_it() {
    let reads = |rest: &str, observed: &str| {
        unseen(
            "export function f(xs: object[]) {\n  return @@;\n}\n",
            "xs.slice(0, 3)",
            "xs.slice(0, 2)",
            &format!(
                "import {{ f }} from \"./m\";\nit(\"c\", () => {{\n  const first = {{ n: 1 }};\n{rest}  expect({observed}).toEqual([first]);\n}});\n"
            ),
            &[observed],
        )
        .is_some()
    };
    assert!(reads("", "f([first])"));
    assert!(reads("  const all = [first];\n", "f(all)"));
    assert!(!reads("  first.n = 2;\n", "f([first])"));
    assert!(!reads(
        "  const all = [first];\n  all[0].n = 2;\n",
        "f(all)"
    ));
    assert!(!reads(
        "  const held = { first };\n  held.first.n = 2;\n",
        "f([first])"
    ));
}

/// The tested call gives one value on both versions. That says something only
/// beside a call that tells them apart, which has to be found.
#[test]
fn a_call_near_the_tested_one_tells_the_versions_apart() {
    for (old, new, seen) in [
        // The code compares with a value of another type.
        ("o.a === 2", "o.a === 3", "f({ a: \"x\" })"),
        // The tested object lacks the member.
        ("o.b === 2", "o.b === 3", "f({ a: { c: 3 } })"),
        (
            "(({ a, b = 2 }) => a === b)(o)",
            "(({ a, b = 1 }) => a === b)(o)",
            "f({ a: [1] })",
        ),
        (
            "o.replace(/a/g, \"$\")",
            "o.replace(/a/g, \"y\")",
            "f(\"12px\")",
        ),
        ("+o", "parseFloat(o)", "f(\"a1b22\")"),
        (
            "[...o].sort((x, y) => (x > y ? 1 : -1))",
            "[...o].sort()",
            "f([2, 2, 3])",
        ),
    ] {
        let source = "export function f(o: any): any {\n  return @@;\n}\n";
        let test = format!(
            "import {{ f }} from \"./m\";\nit(\"t\", () => {{ expect({seen}).toBe(1); }});\n"
        );
        let reading = unseen(source, old, new, &test, &[seen]);
        assert!(
            reading.is_some_and(|reading| reading.example.is_some()),
            "{new} for {seen}"
        );
    }
}

/// A list that only one name holds changes where it stands (#23103).
#[test]
fn a_list_changed_where_it_stands_is_followed() {
    for (expression, value) in [
        (
            r#"((a) => { a.sort(); return a; })([2, 10, 1])"#,
            r#"[1, 10, 2]"#,
        ),
        (
            r#"((a) => { a.sort((x, y) => x - y); return a; })([2, 10, 1])"#,
            r#"[1, 2, 10]"#,
        ),
        (
            r#"((a) => { a.reverse(); return a; })([1, 2, 3])"#,
            r#"[3, 2, 1]"#,
        ),
        (r#"((a) => { a.fill(1); return a; })([2])"#, r#"[1]"#),
        (
            r#"((xs) => [...xs, xs.sort().length])([2, 1])"#,
            r#"[2, 1, 2]"#,
        ),
        (r#"((a) => a.sort())(["b", "a"])"#, r#"["a", "b"]"#),
        (
            r#"((a) => { const b = [a.pop(), a.shift()]; return [b, a]; })([1, 2, 3])"#,
            r#"[[3, 1], [2]]"#,
        ),
        (
            r#"((a) => [a.pop(), a.shift(), a.length])([])"#,
            r#"[undefined, undefined, 0]"#,
        ),
        (
            r#"((a) => { const cut = a.splice(1, 1); return [cut, a]; })([1, 2, 3])"#,
            r#"[[2], [1, 3]]"#,
        ),
        (
            r#"((a) => { a.splice(1, 0, 8, 9); return a; })([1, 2])"#,
            r#"[1, 8, 9, 2]"#,
        ),
        (r#"((a) => { a.fill(0); return a; })([1, 2])"#, r#"[0, 0]"#),
        (
            r#"((a) => { const b = [...a]; b.reverse(); return [a, b]; })([1, 2])"#,
            r#"[[1, 2], [2, 1]]"#,
        ),
    ] {
        assert_eq!(read(expression).as_deref(), Some(value), "{expression}");
    }
    // Another name, or a member, holds the same list.
    for expression in [
        "((a) => { const b = a; a.sort(); return b; })([2, 1])",
        "((a) => { const b = { a }; a.pop(); return b.a; })([2, 1])",
        "((a) => { const b = a.sort(); a.push(3); return b; })([2, 1])",
        "((a) => { a.sort((x, y) => { a.pop(); return x - y; }); return a; })([2, 1])",
        "((a) => { a.splice(-1, 1); return a; })([2, 1])",
    ] {
        assert_eq!(read(expression), None, "{expression}");
    }
}
