use super::sealed_operands;

fn sealed(statements: &str, assertion: &str) -> bool {
    let body = format!("fn t() {{\n    {statements}\n    {assertion};\n}}\n");
    sealed_operands(&body, assertion).unwrap_or(false)
}

#[test]
fn a_value_the_test_wrote_itself_is_sealed() {
    for (statements, assertion) in [
        ("let k = 7;", "assert_eq!(k, 7)"),
        (
            "let k = 7; let j = &k;",
            "assert!(*j + 1 == 8, \"{}\", other())",
        ),
        ("let q = P { v: 0, w: 7 };", "assert_eq!(q.w, 7)"),
        ("let q = (1, 7);", "assert_eq!(q.1, 7)"),
        ("let q = vec![1, 7];", "assert_eq!(q[1], 7)"),
        ("let s = \"a\".to_string();", "assert_eq!(s.len(), 1)"),
        ("let k = Some(7);", "assert_eq!(k, Some(7))"),
        ("", "assert_eq!(stringify!(owner()), \"owner()\")"),
        ("println!(\"{k}\"); let k = 7;", "assert_eq!(k, 7)"),
    ] {
        assert!(sealed(statements, assertion), "{statements} {assertion}");
    }
}

#[test]
fn a_value_the_change_could_reach_is_not() {
    for (statements, assertion) in [
        ("let k = owner(7);", "assert_eq!(k, 7)"),
        ("let k = owner(7); let j = k;", "assert_eq!(j, 7)"),
        // May change after the `let`, or be another binding.
        ("let mut k = 7; bump(&mut k);", "assert_eq!(k, 7)"),
        ("let k = 7; let k = owner(k);", "assert_eq!(k, 7)"),
        ("let k = 7; rebind!(k);", "assert_eq!(k, 7)"),
        ("for k in [7] {}", "assert_eq!(k, 7)"),
        ("let k = Cell::new(7); owner(&k);", "assert_eq!(k.get(), 7)"),
        // Runs workspace code, or may.
        ("let q = P { v: 0, w: 7 };", "assert_eq!(q, q)"),
        ("let q = P { v: 0, ..owner() };", "assert_eq!(q.w, 7)"),
        ("let k = first(7, 1);", "assert_eq!(k, 7)"),
        ("let k = LIMIT;", "assert_eq!(k, 7)"),
        ("let k = 7;", "assert_eq!(k, limits::MAX)"),
        ("let k = 7;", "assert_eq!(k.width(), 7)"),
        ("let k = 7;", "check(k)"),
    ] {
        assert!(!sealed(statements, assertion), "{statements} {assertion}");
    }
}
