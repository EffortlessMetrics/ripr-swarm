use super::*;

fn values(source: &str) -> Vec<(String, String)> {
    field_values(Path::new("src/a.ts"), source)
        .unwrap_or_default()
        .into_iter()
        .map(|field| (field.key, field.value))
        .collect()
}

fn value_of(field: &str) -> Option<String> {
    let [(_, value)] = values(&format!("class A {{\n  {field}\n}}\n"))
        .try_into()
        .ok()?;
    Some(value)
}

#[test]
fn type_syntax_and_comments_are_no_part_of_a_value() {
    for (field, value) in [
        ("limit: number | string = 20", "20"),
        ("readonly limit = 20 as const // rows", "20"),
        ("log = $state<string[]>([])", "$state([])"),
        ("log = (rows satisfies Row[])!", "rows"),
        ("full = (n: number): boolean => n > 1", "(n) => n > 1"),
    ] {
        assert_eq!(value_of(field).as_deref(), Some(value), "{field}");
    }
}

#[test]
fn a_changed_value_is_a_different_text() {
    for (old, new) in [
        ("limit = 20", "limit = 21"),
        ("name = 'as a'", "name = 'as b'"),
        ("limit = a > b", "limit = a < b"),
        ("limit = x", "limit = 'x'"),
    ] {
        assert_ne!(value_of(old), value_of(new), "{old}");
    }
    assert_eq!(value_of("name = \"x\""), value_of("name  = 'x'"));
}

#[test]
fn a_line_that_holds_more_than_the_field_has_no_lines() {
    let lines = |source: &str| {
        field_values(Path::new("src/a.ts"), source)
            .unwrap_or_default()
            .into_iter()
            .map(|field| field.lines)
            .collect::<Vec<_>>()
    };
    assert_eq!(lines("class A { a = 1 }\n"), vec![None]);
    assert_eq!(lines("class A {\n  a = 1; b = 2\n}\n"), vec![None, None]);
    assert_eq!(
        lines("class A {\n  a = {\n    b: 1,\n  };\n}\n"),
        vec![Some(2..=4)]
    );
}
