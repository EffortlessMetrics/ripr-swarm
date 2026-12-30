#![cfg(not(ripr_lib_test_skip = "config"))]
use super::{HINT, is_bare_word_value};

/// Offset of the first occurrence of `needle` in `text`.
fn at(text: &str, needle: &str) -> Result<usize, String> {
    text.find(needle)
        .ok_or_else(|| format!("`{needle}` not in `{text}`"))
}

#[test]
fn a_bare_word_after_an_equals_sign_a_bracket_or_a_comma_is_a_value() -> Result<(), String> {
    for (text, needle) in [
        ("[analysis]\nmode = fast\n", "fast"),
        ("[analysis]\nmode = instant # note\n", "instant"),
        ("[analysis]\nbase_ref = origin/main\n", "origin"),
        ("[suppressions]\npath = .ripr/s.toml\n", ".ripr"),
        ("[lsp]\nseam_diagnostics = yes\n", "yes"),
        ("[lsp]\nseam_diagnostics = True\n", "True"),
        ("[languages]\nenabled = [rust]\n", "rust"),
        ("[languages]\nenabled = [\"rust\", python]\n", "python"),
        ("analysis.mode = fast\n", "fast"),
    ] {
        assert!(
            is_bare_word_value(text, at(text, needle)?),
            "expected a bare-word value in {text:?}"
        );
    }
    // The parser may point inside the token (`invalid mantissa` at the dot).
    let text = "[suppressions]\npath = a.b\n";
    assert!(is_bare_word_value(text, at(text, ".b")?));
    Ok(())
}

#[test]
fn keys_strings_comments_numbers_and_toml_keywords_are_not() -> Result<(), String> {
    for (text, needle) in [
        ("[analysis]\nmode fast\n", "fast"),
        ("[analysis\nmode = \"fast\"\n", "mode"),
        ("[analysis\nmode = \"fast\"\n", "analysis"),
        ("[[overrides\npath = \"a\"\n", "overrides"),
        ("[analysis]\nmode = \"very fast\n", "fast"),
        ("[analysis]\nmode = \"x\" # then fast\n", "fast"),
        ("[reports]\nmax_related_tests = 5x\n", "5x"),
        ("[lsp]\nseam_diagnostics = true x\n", "true"),
        ("[reports]\nmax_related_tests = -x\n", "-x"),
    ] {
        assert!(
            !is_bare_word_value(text, at(text, needle)?),
            "expected no bare-word value in {text:?}"
        );
    }
    assert!(!is_bare_word_value("mode = fast", 99));
    Ok(())
}

#[test]
fn the_hint_is_one_line_without_file_text() {
    assert!(!HINT.contains('\n'));
    assert!(HINT.starts_with("write a text value in double quotes"));
}
