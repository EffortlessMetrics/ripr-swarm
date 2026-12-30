#![cfg(not(ripr_lib_test_skip = "analysis::classify::activation"))]

use super::further_method_call_rows;

fn rows(text: &str) -> Vec<String> {
    further_method_call_rows(text, "over")
        .into_iter()
        .map(|row| row.join("|"))
        .collect()
}

#[test]
fn each_further_call_on_the_same_receiver_is_a_row() {
    for (text, expected) in [
        ("assert_eq!((l.over(50), l.over(10)), x);", vec!["10"]),
        ("let a = l.over(50); let b = l.over(10);", vec!["10"]),
        ("[l.over(50), l.over(9), l.over (10, 2)]", vec!["9", "10|2"]),
        ("(self.lim.over(50), self.lim.over(10))", vec!["10"]),
        ("l.over(l.over(10))", vec!["10"]),
    ] {
        assert_eq!(rows(text), expected, "{text}");
    }
}

#[test]
fn another_receiver_or_a_rebound_one_gives_no_row() {
    for text in [
        "l.over(50)",
        "(l.over(50), other.over(10))",
        "(l.over(50), a.l.over(10))",
        "(l.over(50), make().l.over(10))",
        "(make().over(50), make().over(10))",
        "(l.over(50), over(10))",
        "(over(50), l.over(10))",
        "(l.over(50), l.is_over(10), l.over)",
        "(l.over(50), Limits::over(&l, 10))",
        "let a = l.over(50); let l = Other; let b = l.over(10);",
        "l.over(50); xs.iter().map(|l| l.over(10))",
        "l.over(50); l = other; l.over(10)",
        "l.over(50); // l.over(10)",
        "(l.over(50), \"l.over(10)\")",
    ] {
        assert_eq!(rows(text), Vec::<String>::new(), "{text}");
    }
}
