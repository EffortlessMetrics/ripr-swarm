use super::*;

#[test]
fn formatted_returns_compare_the_actual_fields_and_their_types() -> Result<(), String> {
    for (left, right, identical) in [
        ("f'{n}{unit}'", "f\"{n}{unit}\"", true),
        ("f'prefix {n}'", "f'prefix {n}'", true),
        ("f'{n}{unit}'", "f'{unit}{n}'", false),
        ("f'{True}'", "f'{1}'", false),
        ("True", "1", true),
    ] {
        let parse = |s| py::approx_band::parse_expression(s).ok_or("invalid example");
        assert_eq!(
            same_return(&parse(left)?, &parse(right)?),
            identical,
            "{left} and {right}"
        );
    }
    Ok(())
}
