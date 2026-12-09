#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::test_grip_evidence"))]
use super::*;

/// The memoized lookup must agree with a full walk that takes the first
/// matching `fn` in source order and refuses a second one.
fn walk_unique_test_fn(parsed: &ParsedTestFile, name: &str, line: usize) -> Option<ast::Fn> {
    let mut matches = parsed
        .parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|fn_name| fn_name.text() == name)
                && function
                    .fn_token()
                    .is_some_and(|token| parsed.lines.line(token.text_range().start()) == line)
        });
    let function = matches.next()?;
    matches.next().is_none().then_some(function)
}

#[test]
fn parsed_test_file_lookup_matches_a_full_tree_walk() -> Result<(), String> {
    let source = "\
#[test]
fn alone() { assert!(true); }
mod nested {
    #[test]
    fn alone() { assert!(true); }
}
fn twin() {} fn twin() {}
fn outer() { fn inner() {} }
";
    let parse = parse_clean_source_file(source).ok_or("fixture must parse")?;
    let parsed = ParsedTestFile::new(parse, source);
    let probes = [
        ("alone", 2),
        ("alone", 5),
        ("twin", 7),
        ("outer", 8),
        ("inner", 8),
        ("alone", 3),
        ("missing", 2),
    ];
    for (name, line) in probes {
        let memo = parsed
            .unique_test_fn(name, line)
            .map(|f| f.syntax().text_range());
        let walk = walk_unique_test_fn(&parsed, name, line).map(|f| f.syntax().text_range());
        if memo != walk {
            return Err(format!("{name}@{line}: memo {memo:?} != walk {walk:?}"));
        }
    }
    // Discriminating cases: the nested twin resolves to its own line, and
    // two `fn twin` on one line are ambiguous rather than first-wins.
    if parsed.unique_test_fn("alone", 5).is_none() {
        return Err("nested test fn must resolve".into());
    }
    if parsed.unique_test_fn("twin", 7).is_some() {
        return Err("two fns on one line must stay ambiguous".into());
    }
    Ok(())
}
