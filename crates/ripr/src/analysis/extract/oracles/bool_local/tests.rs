#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::*;
use crate::domain::OracleKind;

fn read(body: &str, assertion: &str) -> Result<OracleClassification, String> {
    let source = format!("fn t() {{\n{body}\n{assertion}\n}}\n");
    let parse = ra_ap_syntax::SourceFile::parse(&source, ra_ap_syntax::Edition::Edition2021);
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .ok_or("no function")?;
    let decls = LocalDecls::from_source(&source);
    Ok(with_bool_local_inlined(
        classify_assertion_with(assertion, &decls),
        assertion,
        &BoolLocals::new(function.syntax()),
        &decls,
    ))
}

#[test]
fn a_compared_bool_local_reads_as_its_initializer() -> Result<(), String> {
    for (body, assertion) in [
        ("let ok = value(100) > 0;", "assert_eq!(ok, true);"),
        ("let ok = value(100) != 95;", "assert_eq!(true, ok);"),
        ("let ok: bool = value(100) >= 1;", "assert_eq!((ok), true);"),
        (
            "let ok = matches!(value(100), 90 | 100);",
            "assert_eq!(ok, true);",
        ),
        (
            "let ok = matches!(value(100), _);",
            "debug_assert_eq!(ok, true);",
        ),
        // Comments around either operand are transparent.
        (
            "let ok = value(100) > 0;",
            "assert_eq!(ok, /* expected */ true);",
        ),
        (
            "let ok = value(100) > 0;",
            "assert_eq!(/* got */ ok, true);",
        ),
        // Any identifier spelling resolves through the binding table, and
        // a raw identifier names the same local as its plain spelling.
        (
            "let résultat = value(100) > 0;",
            "assert_eq!(résultat, true);",
        ),
        (
            "let Ok_state = value(100) > 0;",
            "assert_eq!(Ok_state, true);",
        ),
        ("let r#ok = value(100) > 0;", "assert_eq!(ok, true);"),
        ("let ok = value(100) > 0;", "assert_eq!(r#ok, true);"),
    ] {
        let reading = read(body, assertion)?;
        if reading.strength == OracleStrength::Strong {
            return Err(format!("{body} {assertion}: still strong: {reading:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_local_named_with_a_combining_mark_reads_as_its_relational_initializer() -> Result<(), String> {
    // `x\u{301}` is a Rust identifier whose mark is not alphanumeric.
    let reading = read(
        "let x\u{301} = value(100) > 0;",
        "assert_eq!(x\u{301}, true);",
    )?;
    let relational = OracleClassification {
        kind: OracleKind::RelationalCheck,
        strength: OracleStrength::Weak,
    };
    if reading != relational {
        return Err(format!("expected a weak relational check, got {reading:?}"));
    }
    Ok(())
}

#[test]
fn a_pinning_initializer_or_an_unsettled_binding_keeps_the_line_reading() -> Result<(), String> {
    let exact = OracleClassification {
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
    };
    for (body, assertion) in [
        // The initializer pins one value.
        ("let ok = value(100) == 90;", "assert_eq!(ok, true);"),
        (
            "let ok = matches!(value(100), 90);",
            "assert_eq!(ok, true);",
        ),
        // A non-boolean local is an ordinary exact pin.
        ("let v = value(100);", "assert_eq!(v, 90);"),
        // Two bindings, a mutable binding or a pattern binding are not
        // settled, so the line keeps its own reading.
        (
            "let ok = value(100) > 0; let ok = value(100) == 90;",
            "assert_eq!(ok, true);",
        ),
        ("let mut ok = value(100) > 0;", "assert_eq!(ok, true);"),
        // `r#ok` rebinds `ok`, so the name is bound twice.
        (
            "let ok = value(100) > 0; let r#ok = value(100) == 90;",
            "assert_eq!(ok, true);",
        ),
        (
            "let (ok, _) = (value(100) > 0, 1);",
            "assert_eq!(ok, true);",
        ),
        ("let ok;", "assert_eq!(ok, true);"),
    ] {
        let reading = read(body, assertion)?;
        if reading != exact {
            return Err(format!(
                "{body} {assertion}: expected exact, got {reading:?}"
            ));
        }
    }
    Ok(())
}
