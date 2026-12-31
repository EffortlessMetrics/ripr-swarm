use super::joined_tail;

fn joined(tail: &str, at: usize) -> Option<(String, String)> {
    joined_tail(&format!("fn owner(xs: &[i32]) -> i32 {{\n{tail}\n}}"), at)
        .map(|joined| (joined.text, joined.body))
}

#[test]
fn a_wrapped_chain_is_joined_and_every_other_line_keeps_its_number() {
    let tail = "    let start = 1;\n    xs.iter() // each\n        .map(|x| x * 3)\n        .sum()";
    let text = "xs.iter().map(|x| x * 3).sum()";
    assert_eq!(
        joined(tail, 3),
        Some((
            text.to_string(),
            format!("fn owner(xs: &[i32]) -> i32 {{\n    let start = 1;\n    {text}\n\n\n}}")
        ))
    );
    // A line outside the tail.
    assert_eq!(joined(tail, 1), None);
}

#[test]
fn a_tail_that_may_run_in_part_is_left_alone() {
    for tail in [
        "    xs.iter().map(|x| x * 3).sum()",
        "    if xs.is_empty() {\n        1\n    } else {\n        2\n    }",
        "    xs.iter()\n        .map(|x| {\n            x * 3\n        })\n        .sum()",
        "    xs.first()?\n        .abs()",
        "    parse(\"a\n b\")\n        .abs()",
    ] {
        assert_eq!(joined(tail, 2), None, "{tail}");
    }
}
