#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;
use crate::analysis::syntax::nesting::parse_clean_source_file;

const THREE: &str = "($x:expr, $y:expr, $d:expr) => {\n        if ($x - $y).abs() > $d {\n            panic!(\n                \"actual: `{}`, expected: `{}`: \\\n                actual not within < {} of expected\",\n                $x, $y, $d\n            );\n        }\n    };";
const TWO: &str = "($x:expr, $y:expr) => {\n        assert_delta!($x, $y, 1e-5);\n    };";

fn calls(source: &str) -> Vec<ToleranceCall> {
    let Some(parse) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    tolerance_calls_in(parse.tree().syntax(), source, &LineIndex::new(source))
        .into_iter()
        .map(|(call, _)| call)
        .collect()
}

fn file(definition: &str, test_body: &str) -> String {
    format!(
        "#[cfg(test)]\nmod tests {{\n    macro_rules! assert_delta {{\n    {definition}\n    }}\n    #[test]\n    fn t() {{\n        {test_body}\n    }}\n}}\n"
    )
}

fn strsim() -> String {
    format!("{TWO}\n    {THREE}")
}

#[test]
fn the_strsim_definition_reads_both_arities() -> Result<(), String> {
    let source = file(
        &strsim(),
        "assert_delta!(1.0, f(\"\", \"\"));\n        assert_delta!(-0.5, f(\"a\"), 0.25);",
    );
    let found = calls(&source);
    let [two, three] = found.as_slice() else {
        return Err(format!("expected two calls, got {found:?}"));
    };
    assert_eq!(two.delta, "1e-5");
    assert_eq!(three.delta, "0.25");
    assert_eq!(two.function, "t");
    assert!(two.first_minus_second);
    assert_eq!(
        two.operands,
        [
            ToleranceOperand::Float {
                negative: false,
                text: "1.0".to_string()
            },
            ToleranceOperand::Other("f(\"\", \"\")".to_string()),
        ]
    );
    assert_eq!(
        three.operands[0],
        ToleranceOperand::Float {
            negative: true,
            text: "0.5".to_string()
        }
    );
    assert_eq!(two.text, "assert_delta!(1.0, f(\"\", \"\"));");
    Ok(())
}

#[test]
fn the_reversed_subtraction_is_read_in_its_written_order() {
    let reversed = THREE.replace("($x - $y)", "($y - $x)");
    let found = calls(&file(&reversed, "assert_delta!(1.0, f(), 0.1);"));
    assert_eq!(found.len(), 1);
    assert!(!found[0].first_minus_second);
}

#[test]
fn only_the_three_fragment_arm_is_needed() {
    let source = file(
        THREE,
        "assert_delta!(1.0, f(), 0.1);\n        assert_delta!(1.0, f());",
    );
    // The two-argument call has no arm to take it.
    assert_eq!(calls(&source).len(), 1);
}

#[test]
fn every_other_definition_shape_reads_nothing() {
    let variants: Vec<(&str, String)> = vec![
        ("greater-or-equal", THREE.replace("> $d", ">= $d")),
        ("less-than", THREE.replace("> $d", "< $d")),
        (
            "abs on another operand",
            THREE.replace("($x - $y).abs()", "($x - $y).abs() + 0.0"),
        ),
        ("sum", THREE.replace("$x - $y", "$x + $y")),
        ("delta first", THREE.replace("> $d", "> $x")),
        ("same fragment twice", THREE.replace("$x - $y", "$x - $x")),
        (
            "else branch",
            THREE.replace(
                "            );\n        }\n    };",
                "            );\n        } else { }\n    };",
            ),
        ),
        ("extra statement", THREE.replace("if (", "let z = 1; if (")),
        (
            "double braces",
            THREE
                .replace("=> {", "=> {{")
                .replace("        }\n    };", "        }}\n    };"),
        ),
        ("ident fragment", THREE.replace("$d:expr", "$d:ident")),
        ("tt fragment", THREE.replace("$d:expr", "$d:tt")),
        (
            "repetition",
            "($($x:expr),*) => { if (1.0 - 2.0).abs() > 1.0 { panic!(\"x\"); } };".to_string(),
        ),
        (
            "panic computes",
            THREE.replace("$x, $y, $d", "$x + 1.0, $y, $d"),
        ),
        (
            "panic nested macro",
            THREE.replace("$x, $y, $d", "format!(\"{}\", $x), $y, $d"),
        ),
        (
            "panic without text",
            THREE.replace("panic!(", "panic!(1.0, "),
        ),
        (
            "return in panic",
            THREE.replace("panic!(", "return; panic!("),
        ),
        ("crate path", THREE.replace("panic!", "$crate::panic!")),
        ("std path", THREE.replace("panic!", "std::panic!")),
        ("other macro", THREE.replace("panic!", "unreachable!")),
        ("no abs", THREE.replace(".abs()", ".sqrt()")),
        ("minus delta", THREE.replace("> $d", "> -$d")),
    ];
    for (label, three) in variants {
        let source = file(
            &format!("{TWO}\n    {three}"),
            "assert_delta!(1.0, f(), 0.1);",
        );
        assert!(calls(&source).is_empty(), "{label}: {three}");
        let source = file(&three, "assert_delta!(1.0, f(), 0.1);");
        assert!(calls(&source).is_empty(), "{label} alone: {three}");
    }
}

#[test]
fn the_two_argument_arm_must_be_one_recursive_call_with_a_float() {
    let variants = [
        TWO.replace("1e-5", "1"),
        TWO.replace("1e-5", "-1e-5"),
        TWO.replace("1e-5", "$x"),
        TWO.replace("$x, $y, 1e-5", "$y, $x, 1e-5"),
        TWO.replace("assert_delta!", "other_delta!"),
        TWO.replace("1e-5);", "1e-5); 1;"),
    ];
    for two in variants {
        let source = file(&format!("{two}\n    {THREE}"), "assert_delta!(1.0, f());");
        assert!(calls(&source).is_empty(), "{two}");
    }
    // A third arm of any kind refuses the whole macro.
    let third = "($x:expr) => { };";
    assert!(
        calls(&file(
            &format!("{TWO}\n    {THREE}\n    {third}"),
            "assert_delta!(1.0, f());"
        ))
        .is_empty()
    );
    // Two arms of one arity refuse it too.
    assert!(
        calls(&file(
            &format!("{THREE}\n    {THREE}"),
            "assert_delta!(1.0, f(), 0.1);"
        ))
        .is_empty()
    );
}

#[test]
fn the_call_shape_is_checked() {
    let body = |call: &str| file(&strsim(), call);
    for refused in [
        "assert_delta!(1.0, f(), );",
        "assert_delta!(1.0, f(), 0.1, 3);",
        "assert_delta!(1.0);",
        "assert_delta!(, f());",
        "assert_delta!(1.0, f(), 1);",
        "assert_delta!(1.0, f(), -0.1);",
        "assert_delta!(1.0, f(), D);",
        "assert_delta!(1.0, f(), 0.1 + 0.1);",
        "let _ = assert_delta!(1.0, f());",
        "if true { assert_delta!(1.0, f()); }",
        "#[cfg(unix)] assert_delta!(1.0, f());",
        "crate::assert_delta!(1.0, f());",
        "self::assert_delta!(1.0, f());",
    ] {
        assert!(calls(&body(refused)).is_empty(), "{refused}");
    }
    // Operands that are not literals are still reported, as `Other`: the
    // classifier decides what they mean.
    let found = calls(&body("assert_delta!(X, f(1) + 1.0);"));
    assert_eq!(found.len(), 1);
    assert!(matches!(found[0].operands[0], ToleranceOperand::Other(_)));
}

#[test]
fn an_integer_literal_operand_is_not_a_float() {
    let found = calls(&file(&strsim(), "assert_delta!(1, f());"));
    assert_eq!(found.len(), 1);
    assert!(matches!(found[0].operands[0], ToleranceOperand::Other(_)));
}

#[test]
fn identity_gates_refuse() {
    let def = strsim();
    let call = "assert_delta!(1.0, f());";
    // A second definition of the name anywhere in the file.
    let doubled = format!(
        "{}\nmacro_rules! assert_delta {{ ($x:expr) => {{ }}; }}\n",
        file(&def, call)
    );
    assert!(calls(&doubled).is_empty());
    let nested = file(
        &def,
        &format!("macro_rules! assert_delta {{ ($x:expr) => {{ }}; }}\n{call}"),
    );
    assert!(calls(&nested).is_empty());
    // A call before the definition is outside its textual scope.
    let early = format!(
        "#[test]\nfn early() {{ {call} }}\nmacro_rules! assert_delta {{ {def} }}\n#[test]\nfn late() {{ {call} }}\n"
    );
    let found = calls(&early);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].function, "late");
    // An attribute on the definition, and a gate other than `cfg(test)`.
    for attr in [
        "#[macro_export]",
        "#[macro_use]",
        "#[cfg(test)]",
        "#[allow(unused)]",
        "#[cfg(unix)]",
    ] {
        let source = format!(
            "{attr}\nmacro_rules! assert_delta {{ {def} }}\n#[test]\nfn t() {{ {call} }}\n"
        );
        assert!(calls(&source).is_empty(), "{attr}");
    }
    for module_gate in [
        "#[cfg(unix)]",
        "#[cfg(not(test))]",
        "#[cfg(feature = \"x\")]",
    ] {
        let source = format!(
            "{module_gate}\nmod tests {{ macro_rules! assert_delta {{ {def} }}\n#[test]\nfn t() {{ {call} }} }}\n"
        );
        assert!(calls(&source).is_empty(), "{module_gate}");
    }
    // The definition inside a function body, an import, a rename.
    let local = format!("#[test]\nfn t() {{ macro_rules! assert_delta {{ {def} }}\n{call} }}\n");
    assert!(calls(&local).is_empty());
    for import in [
        "use other::assert_delta;",
        "use other::assert_delta as assert_delta;",
        "use other::{a, assert_delta};",
        "use other::panic;",
    ] {
        let source = format!(
            "{import}\nmacro_rules! assert_delta {{ {def} }}\n#[test]\nfn t() {{ {call} }}\n"
        );
        assert!(calls(&source).is_empty(), "{import}");
    }
    // A rebound `panic!` or a `#[macro_use]` anywhere in the file.
    for extra in [
        "macro_rules! panic { () => { }; }",
        "#[macro_use]\nmod elsewhere;",
        "#[macro_use]\nextern crate other;",
    ] {
        let source = format!(
            "{extra}\nmacro_rules! assert_delta {{ {def} }}\n#[test]\nfn t() {{ {call} }}\n"
        );
        assert!(calls(&source).is_empty(), "{extra}");
    }
    // A name of a standard macro is never read.
    for name in ["assert_eq", "assert", "panic", "debug_assert_eq"] {
        let source =
            format!("macro_rules! {name} {{ {def} }}\n#[test]\nfn t() {{ {name}!(1.0, f()); }}\n");
        assert!(calls(&source).is_empty(), "{name}");
    }
    // The plain module-level definition the strsim file has reads.
    let plain = format!("macro_rules! assert_delta {{ {def} }}\n#[test]\nfn t() {{ {call} }}\n");
    assert_eq!(calls(&plain).len(), 1);
}
