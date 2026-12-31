#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

fn read<T>(source: &str, with: impl FnOnce(&Program<'_>) -> T) -> Result<T, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
    if parsed.errors.is_empty() {
        Ok(with(&parsed.program))
    } else {
        Err(format!("the source does not parse: {source}"))
    }
}

fn writes(source: &str) -> Result<Vec<String>, String> {
    read(source, |program| {
        flowing_writes(program, Vec::new()).into_iter().collect()
    })
}

/// `(links from a parameter to its position, links from a position to an
/// argument)`.
fn links(source: &str) -> Result<(usize, usize), String> {
    read(source, |program| {
        let mut flow = Flow::default();
        flow.scopes.push(Scope {
            span: program.span,
            function: true,
        });
        flow.visit_program(program);
        let names = Names::new(std::mem::take(&mut flow.bindings));
        let links = Links::new(&flow, &names);
        (
            links.positions.values().map(BTreeSet::len).sum(),
            links.arguments.values().map(BTreeSet::len).sum(),
        )
    })
}

/// One `put` in each block, as a test file with a `setup` in every `describe`.
fn blocks(count: usize) -> String {
    (0..count)
        .map(|i| format!("{{ const put = (o) => {{ o.k{i} = 1; }}; put(a{i}); }}\n"))
        .collect()
}

#[test]
fn a_helper_name_repeated_in_many_blocks_costs_one_link_each() -> Result<(), String> {
    assert_eq!(links(&blocks(300))?, (300, 300));
    Ok(())
}

#[test]
fn every_call_of_a_name_reaches_every_function_of_that_name() -> Result<(), String> {
    assert_eq!(
        writes(&blocks(3))?,
        [
            "a0.k0", "a0.k1", "a0.k2", "a1.k0", "a1.k1", "a1.k2", "a2.k0", "a2.k1", "a2.k2"
        ]
    );
    // Positions, and a call by member name, stay apart.
    assert_eq!(
        writes("const put = (o, p) => { p.x = 1; }; put(a, b); c.put(d, e);")?,
        ["b.x"]
    );
    // A parameter handed on to a second helper is followed to the first call.
    assert_eq!(
        writes("const one = (o) => two(o); const two = (p) => { p.x = 1; }; one(a);")?,
        ["a.x"]
    );
    Ok(())
}

#[test]
fn a_name_is_read_in_its_innermost_scope() -> Result<(), String> {
    let source =
        "const f = () => { const o = a; { const o = b; o.x = 1; } { const o = c; } o.y = 1; };";
    assert_eq!(writes(source)?, ["a.y", "b.x"]);
    // After the inner scopes end, a name the file does not declare is free.
    assert_eq!(
        writes("{ const o = a; } { const o = b; } o.x = 1;")?,
        ["o.x"]
    );
    Ok(())
}

#[test]
fn a_file_without_a_member_write_yields_nothing() -> Result<(), String> {
    assert_eq!(
        writes("const o = m; const get = (k) => k.size; get(m);")?,
        Vec::<String>::new()
    );
    Ok(())
}
