#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::PythonIdentityContext;

#[test]
fn comment_boundaries_respect_literals_and_crlf() -> Result<(), String> {
    let expr = |source: &str| -> Result<String, String> {
        let context = PythonIdentityContext::new(source).ok_or("source did not lex")?;
        let expected = source
            .strip_prefix("def label(x):\n    ")
            .ok_or("fixture prefix missing")?
            .trim_end();
        context
            .normalize(2, expected)
            .ok_or_else(|| "source span mismatch".to_string())
    };
    let active = "def label(x):\n    return (\"a b\" # note\n      + x\n    )\n";
    let formatted = "def label(x):\n    return  (\"a b\" # note\r\n       + x\n    )\n";
    let commented = "def label(x):\n    return (\"a b\" # note + x\n    )\n";
    let quoted_hash = "def label(x):\n    return (\"a # b\"\n      + x\n    )\n";
    let quoted_hash_format = "def label(x):\n    return  (\"a # b\"\n       + x\n    )\n";
    assert_eq!(expr(active)?, expr(formatted)?);
    assert_ne!(expr(active)?, expr(commented)?);
    assert_eq!(expr(quoted_hash)?, expr(quoted_hash_format)?);
    Ok(())
}

#[test]
fn a_statement_repeated_on_one_line_normalizes_when_readings_agree() -> Result<(), String> {
    let source = "def f(x):\n    return x; return x\n";
    let context = PythonIdentityContext::new(source).ok_or("source did not lex")?;
    assert_eq!(
        context.normalize(2, "return x"),
        Some("return x".to_string())
    );
    let quoted = "def f(x):\n    y = 'a  b'; z = 'a  b'; y = 'a  b'\n";
    let context = PythonIdentityContext::new(quoted).ok_or("source did not lex")?;
    assert!(context.normalize(2, "y = 'a  b'").is_some());
    // One reading is code and the other sits inside a literal: ambiguous.
    let mixed = "def f(x):\n    return x; s = 'return x'\n";
    let context = PythonIdentityContext::new(mixed).ok_or("source did not lex")?;
    assert!(context.normalize(2, "return x").is_none());
    Ok(())
}

#[test]
fn multiline_literal_space_is_data_and_outer_formatting_is_not() -> Result<(), String> {
    let a = "def label():\n    return  \"\"\"foo \nbar\"\"\"\n";
    let b = "def label():\n    return    \"\"\"foo \nbar\"\"\"\n";
    let c = "def label():\n    return  \"\"\"foo  \nbar\"\"\"\n";
    let normalize = |source: &str| -> Result<String, String> {
        let line = source
            .lines()
            .nth(1)
            .ok_or("fixture opening line missing")?;
        PythonIdentityContext::new(source)
            .ok_or("fixture source did not lex")?
            .normalize(2, line)
            .ok_or_else(|| "fixture line did not match source context".to_string())
    };
    assert_eq!(normalize(a)?, normalize(b)?);
    assert_ne!(normalize(a)?, normalize(c)?);
    Ok(())
}
