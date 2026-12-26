use super::binding_untouched_before_assertion;

#[test]
fn same_line_setup_keeps_the_exact_oracle_coordinate() {
    let oracle = "assert_eq!(order.lines, expected.lines);";
    let check = |prefix: &str, suffix: &str| {
        let source = format!(
            "fn t() {{\n let mut order = Order::default();\n order.add(\"bolt\", 2);\n {prefix}{oracle}{suffix}\n}}"
        );
        binding_untouched_before_assertion(&source, 1, "order", "add", 4, oracle)
    };
    let expected = "let mut expected = Order::default(); expected.lines.push(Line { sku: \"BOLT\".to_string(), qty: 2 }); ";
    assert!(check(expected, ""));
    assert!(check(&format!("{expected}assert_eq!(0, 0); "), ""));
    assert!(check(expected, " assert_eq!(0, 0);"));
    for prefix in [
        "order.lines.clear(); ",
        "order.lines = Vec::new(); ",
        "let order = Order::default(); ",
        "unknown!(order); ",
        "let snapshot = order.lines.clone(); ",
    ] {
        assert!(!check(prefix, ""), "{prefix}");
    }
    assert!(
        !check("", &format!(" {oracle}")),
        "duplicate same-line text is ambiguous"
    );
    assert!(!check("if enabled { ", " }"));
}
