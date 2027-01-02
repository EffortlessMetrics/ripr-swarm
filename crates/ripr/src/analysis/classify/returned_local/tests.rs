use super::local_changed_under;

fn function(result: &str, body: &str) -> String {
    format!("pub fn level(n: i32, m: i32) -> {result} {{\n{body}\n}}")
}

#[test]
fn a_branch_that_always_changes_the_returned_local_is_read() {
    for (result, body) in [
        (
            "&'static str",
            "let mut out = \"low\"; if n > 5 { out = \"high\"; } out",
        ),
        (
            "String",
            "let mut out = String::from(\"low\"); if n > 5 { out = \"high\".to_string(); } out",
        ),
        ("i32", "let mut out = 1; if n > 5 { out = -1; } out"),
        ("bool", "let mut out = false; if n > 5 { out = true; } out"),
        ("i32", "let mut out = n * 2; if n > 5 { out += 5; } out"),
        ("i32", "let mut out = m; if n > 5 { out -= 5 } out"),
        (
            "i32",
            "let mut out = m; if n > 5 { out += 5; } if m > 1 { out += 2; } out",
        ),
        (
            "Vec<i32>",
            "let mut out = vec![1]; if n > 5 { out.push(n); } out",
        ),
        (
            "Vec<i32>",
            "let mut out = Vec::new(); out.push(1); if n > 5 { out.push(n); } out.push(3); out",
        ),
        (
            "String",
            "let mut out = String::new(); if n > 5 { out.push_str(\"b\"); } out",
        ),
        ("i32", "let out = if n > 5 { 2 } else { 1 }; out"),
    ] {
        let function = function(result, body);
        assert_eq!(
            local_changed_under(&function, "n > 5").as_deref(),
            Some("out"),
            "{body}"
        );
    }
}

#[test]
fn a_branch_that_may_leave_the_result_as_it_was_is_refused() {
    for (result, body) in [
        // The value may be the same already.
        ("i32", "let mut out = n; if n > 5 { out = 5; } out"),
        ("i32", "let mut out = 5; if n > 5 { out = n; } out"),
        ("i32", "let mut out = 2; if n > 5 { out = 2; } out"),
        ("i32", "let mut out = 2; if n > 5 { out += 0; } out"),
        ("i32", "let mut out = 2; if n > 5 { out += m; } out"),
        (
            "Saturating<i32>",
            "let mut out = top(); if n > 5 { out += 5; } out",
        ),
        ("i32", "let out = if n > 5 { 2 } else { 2 }; out"),
        ("i32", "let out = if n > 5 { 2 } else { m }; out"),
        // A list is grown, a set is not.
        (
            "BTreeSet<i32>",
            "let mut out = BTreeSet::new(); if n > 5 { out.push(n); } out",
        ),
        (
            "String",
            "let mut out = String::new(); if n > 5 { out.push_str(\"\"); } out",
        ),
        (
            "String",
            "let mut out = String::new(); if n > 5 { out.push_str(name); } out",
        ),
        // Something else writes or reads the local.
        (
            "i32",
            "let mut out = 1; if n > 5 { out = 2; } if m > 5 { out = 3; } out",
        ),
        ("i32", "let mut out = 1; out = m; if n > 5 { out = 2; } out"),
        (
            "i32",
            "let mut out = 1; if n > 5 { out = 2; } clamp(&mut out); out",
        ),
        (
            "i32",
            "let mut out = m; if n > 5 { out += 5; } if out > 9 { out -= 5; } out",
        ),
        (
            "i32",
            "let mut out = 1; let (mut out, _) = (2, 1); if n > 5 { out = 2; } out",
        ),
        (
            "i32",
            "let mut out = 1; if n > 5 { out = 2; } let out = 3; out",
        ),
        // Another branch, another tail, or a way out in between.
        (
            "i32",
            "let mut out = 1; if n > 5 { out = 2; } else { out = 2; } out",
        ),
        (
            "i32",
            "let mut out = 1; if m > 5 { if n > 5 { out = 2; } } out",
        ),
        (
            "i32",
            "let mut out = 1; while m > 5 { if n > 5 { out = 2; } } out",
        ),
        ("i32", "let mut out = 1; if n > 5 { out = 2; } out % 1"),
        (
            "i32",
            "let mut out = 1; if n > 5 { out = 2; } if m > 5 { return 7; } out",
        ),
        (
            "i32",
            "let mut out = 1; if n > 5 { out += 2; } if m > 5 { return 7; } out",
        ),
        ("i32", "let mut out = 1; if n > 5 { out = 2; note(); } out"),
        // The condition stands twice, so the changed one is not known.
        (
            "i32",
            "let mut out = 1; if n > 5 { out += 2; } if n > 5 { out -= 2; } out",
        ),
    ] {
        let function = function(result, body);
        assert_eq!(local_changed_under(&function, "n > 5"), None, "{body}");
    }
}

#[test]
fn another_condition_is_not_answered_for() {
    let function = function("i32", "let mut out = 1; if n > 5 { out = 2; } out");
    assert_eq!(local_changed_under(&function, "n > 6"), None);
}
