use super::{PREFIX_LEXES, safe_prefix};
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

fn lexes() -> usize {
    PREFIX_LEXES.with(std::cell::Cell::get)
}

#[test]
fn one_lex_serves_every_changed_line_of_a_module() -> Result<(), String> {
    let source = "def f(x, y):\n    a = 1\n    if x > 0:\n        a = 2\n    b = a; c = 3\n    return a\n\ndef g(x):\n    return x\n";
    let owners = extract_owners(Path::new("mod.py"), source);
    let f = owners.iter().find(|o| o.name == "f").ok_or("f")?;
    let start = lexes();
    for _ in 0..4 {
        // `a = 2` under the guard: the prefix is readable.
        let prefix = safe_prefix(f, source, 3).ok_or("line 4 prefix")?;
        assert_eq!(
            prefix.ends[..3],
            [
                None,
                Some(source.find("= 1").ok_or("= 1")? + 3),
                Some(source.find("0:").ok_or("0:")? + 2),
            ]
        );
        // A second statement on the changed line can mask the first.
        assert!(safe_prefix(f, source, 4).is_none());
        // A `;` in the prefix is not on the changed line.
        assert!(safe_prefix(f, source, 5).is_some());
        // A `return` in the prefix refuses.
        assert!(safe_prefix(f, source, 7).is_none());
    }
    assert_eq!(lexes() - start, 1, "every changed line must reuse one lex");

    // The return in f cannot affect g. Returning to f restores its veto
    // without lexing the module again.
    let g = owners.iter().find(|o| o.name == "g").ok_or("g")?;
    assert!(safe_prefix(g, source, 8).is_some());
    assert!(safe_prefix(f, source, 7).is_none());
    assert_eq!(lexes() - start, 1);

    // Another module's text is lexed afresh, and so is the first again.
    let other = source.replace("a = 2", "a = 3");
    assert!(safe_prefix(f, &other, 3).is_some());
    assert_eq!(lexes() - start, 2);
    assert!(safe_prefix(f, source, 3).is_some());
    assert_eq!(lexes() - start, 3);
    Ok(())
}

#[test]
fn a_lex_error_refuses_only_the_lines_the_lexer_reached_it_before() -> Result<(), String> {
    // The unterminated string on the last line stops the lexer there.
    let source = "def f(x):\n    a = 1\n    b = 2\n    c = 3\n    d = \"oops\n";
    // The owner comes from the same text with the string closed, since the
    // erroring module does not parse.
    let owners = extract_owners(Path::new("mod.py"), &source.replace("oops", "ok\""));
    let f = owners.iter().find(|o| o.name == "f").ok_or("f")?;
    // The first token on the line after the changed line ends the read before
    // the error is reached; `d` on the last line still lexes cleanly.
    for changed in 1..=3 {
        assert!(safe_prefix(f, source, changed).is_some(), "{changed}");
    }
    // On the last line no such token exists, so the error is reached first,
    // as in a fresh lex of the prefix.
    assert!(safe_prefix(f, source, 4).is_none());
    Ok(())
}
