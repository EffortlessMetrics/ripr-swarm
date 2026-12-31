#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::{constructions_in_place, may_construct_in_helper};
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

/// `source` after the rewrite, or `None` when nothing is rewritten.
fn read(source: &str) -> Result<Option<String>, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
    if !parsed.errors.is_empty() {
        return Err(format!("does not parse: {source}"));
    }
    let read = constructions_in_place(&parsed.program, source);
    if read.is_some() && !may_construct_in_helper(source) {
        return Err(format!("the text check would skip: {source}"));
    }
    Ok(read.map(|read| read.text))
}

#[test]
fn a_helper_call_becomes_the_construction() -> Result<(), String> {
    for helper in [
        "function make(n) { return new Meter(n); }",
        "function make(n): Meter { return new Meter(n); }",
        "const make = (n) => new Meter(n);",
        "const make = (n) => (new Meter(n));",
        "const make = function (n) { return new Meter(n); };",
        "const make = ({ n = 5 }: { n?: number } = {}) => { const m = n; return new Meter(m); };",
        "function make(n) { const it = new Meter(n); it.start(); return it; }",
        "function make(n) { return (new Meter(n)); }",
        "function make(n) { const it: Meter = new Meter(n); return it; }",
        "const make = (n) => new Meter(n) as Meter;",
        "const make = (n) => (new Meter(n) as unknown as Meter);",
        "function make(n) {\n  // Build a Meter.\n  return new Meter(n);\n}",
        "function make(n) { return /* a Meter */ new Meter(n); }",
        "function make(n) {\n  const it = new Meter(n); // it\n  return it;\n}",
    ] {
        for (call, direct) in [
            ("const m = make(5);", "const m = new Meter(...make(5));"),
            ("let m; m = make();", "let m; m = new Meter(...make());"),
            ("make(5).read(1);", "new Meter(...make(5)).read(1);"),
        ] {
            assert_eq!(
                read(&format!("{helper}\n{call}"))?,
                Some(format!("{helper}\n{direct}")),
            );
        }
    }
    Ok(())
}

#[test]
fn an_async_helper_is_read_where_it_is_awaited() -> Result<(), String> {
    let helper = "async function make() { return new Meter(5); }";
    assert_eq!(
        read(&format!("{helper}\nconst m = await make();"))?,
        Some(format!("{helper}\nconst m = new Meter(...await make());")),
    );
    assert_eq!(read(&format!("{helper}\nconst m = make();"))?, None);
    Ok(())
}

#[test]
fn each_block_has_its_own_helper() -> Result<(), String> {
    let source = "describe('a', () => { const make = () => new A(); const m = make(); });\n\
                  describe('b', () => { const make = () => new B(); const m = make(); });\n\
                  const m = make();";
    assert_eq!(
        read(source)?,
        Some(
            "describe('a', () => { const make = () => new A(); const m = new A(...make()); });\n\
             describe('b', () => { const make = () => new B(); const m = new B(...make()); });\n\
             const m = make();"
                .to_string()
        ),
    );
    Ok(())
}

#[test]
fn a_helper_that_may_return_something_else_is_left() -> Result<(), String> {
    for helper in [
        "let make = () => new Meter(5);",
        "function make() { return new Meter(5); }\nmake = other;",
        "function make(on) { if (on) return fake; return new Meter(5); }",
        "function make(on) { if (on) return new Other(5); return new Meter(5); }",
        "function make(Meter) { return new Meter(5); }",
        "function make() { const Meter = Fake; return new Meter(5); }",
        "function make() { vi.spyOn(Meter.prototype, 'read'); return new Meter(5); }",
        "function make() { const it = new Meter(5); it.read = fake; return it; }",
        "function make() { const it = new Meter(5); vi.spyOn(it, 'read'); return it; }",
        "function make() { let it = new Meter(5); it = fake; return it; }",
        "function* make() { return new Meter(5); }",
        "function make() { return wrap(new Meter(5)); }",
        "function make() { return { m: new Meter(5) }; }",
        "function make() { return new Meter(5); }\nfunction run(make) {}",
    ] {
        assert_eq!(
            read(&format!("{helper}\nconst m = make();"))?,
            None,
            "{helper}"
        );
    }
    let helper = "function make() { return new Meter(5); }";
    for other in [
        "run(make());",
        "make();",
        "const { m } = make();",
        "a.make().read();",
    ] {
        assert_eq!(read(&format!("{helper}\n{other}"))?, None, "{other}");
    }
    Ok(())
}

#[test]
fn a_file_without_a_helper_that_returns_an_object_is_not_parsed_again() {
    for source in [
        "const m = new Meter(5); expect(m.read(1)).toBe(5);",
        "function add(a) { return a + 1; }",
        "let m; beforeEach(() => { m = new Meter(5); });",
        "expect(() => { throw new Error('x'); }).toThrow();",
    ] {
        assert!(!may_construct_in_helper(source), "{source}");
    }
}
