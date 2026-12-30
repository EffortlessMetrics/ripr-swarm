//! #21438: every specification that is read prints what `format!` prints.

use super::super::float::Float;
use super::{Arguments, Operand, Spec};

fn printed(spec: &str, value: &Operand) -> Option<String> {
    let given = Arguments {
        placed: Vec::new(),
        named: Vec::new(),
        next: 0,
        eval: &|_| None,
    };
    Spec::read(spec, &given)?.print(value)
}

fn double(value: f64) -> Operand {
    Float::literal(value, Some("f64")).map_or(Operand::Maybe(None), Operand::Float)
}

/// Each `spec` beside each value, printed by `format!` and by `Spec`.
macro_rules! assert_prints_alike {
    ($operand:expr, [$($value:expr),+], $specs:tt) => {
        $(assert_prints_alike!(@value $operand, $value, $specs);)+
    };
    (@value $operand:expr, $value:expr, [$($spec:literal),+]) => {
        $(assert_eq!(
            printed($spec, &$operand($value)),
            Some(format!(concat!("{:", $spec, "}"), $value)),
            "{{:{}}} of {:?}", $spec, $value
        );)+
    };
}

#[test]
fn a_specification_that_is_read_prints_what_format_prints() {
    assert_prints_alike!(
        |value: i64| Operand::Int {
            value: value.into(),
            ty: Some("i64")
        },
        [0_i64, 7_i64, -7_i64, 123_i64, -12345_i64],
        [
            "", "3", "03", "<4", ">4", "^4", "*^9", "*<9", "->9", "<04", "?", "4?", "04?", "x>6",
            "+", "+5", "+05", "x", "X", "#x", "o", "b", "08b", "#010b", "#06X", "*^12b"
        ]
    );
    assert_prints_alike!(
        |value: &str| Operand::Text(value.to_string()),
        ["", "a", "ab", "abcdef", "äöü"],
        [
            "", "3", "<4", ">4", "^4", "-^9", "é>5", ".0", ".2", "5.2", ">5.2"
        ]
    );
    assert_prints_alike!(
        Operand::Bool,
        [true, false],
        ["", "7", ">7", "*^8", "?", "7?"]
    );
    assert_prints_alike!(
        double,
        [0.0_f64, 1.5, -1.5, 2.675, 0.125, 1e21],
        [
            "", "6", "06", ".0", ".1", ".2", "8.2", "08.2", "<8.1", "*^9.3", "+", "+.2", "+09.2",
            "?"
        ]
    );
}

#[test]
fn a_specification_that_is_not_held_prints_nothing() {
    let int = Operand::Int {
        value: 5,
        ty: Some("i64"),
    };
    for spec in ["#", "#?", "+?", "w$", ".*", ".1", "999"] {
        assert_eq!(printed(spec, &int), None, "{{:{spec}}}");
    }
    let text = Operand::Text("a".to_string());
    for spec in ["?", "03"] {
        assert_eq!(printed(spec, &text), None, "{{:{spec}}}");
    }
}
