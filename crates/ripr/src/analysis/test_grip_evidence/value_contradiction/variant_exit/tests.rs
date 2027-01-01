use super::*;

fn exits(body: &str) -> Option<Vec<String>> {
    let function = parse_clean_source_file(body)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let mut exits = Vec::new();
    push_values(ast::Expr::BlockExpr(function.body()?), &mut exits)?;
    push_returns(function.body()?.syntax(), &mut exits)?;
    exits.iter().map(|exit| variant_of(exit, "Tier")).collect()
}

#[test]
fn every_exit_of_the_owner_is_read_or_none_is() {
    let owner = |body: &str| format!("pub fn tier(n: u32) -> Tier {{ {body} }}");
    for (body, want) in [
        (
            "for i in 0..n { if i == 9 { return Tier::Gold; } } Tier::Silver",
            &["Silver", "Gold"][..],
        ),
        (
            "match n { 1 => crate::Tier::Gold, 2 => panic!(\"no\"), _ => { Self::Silver } }",
            &["Gold", "Silver"],
        ),
        (
            "let f = |x: u32| { return x; }; println!(\"{}\", f(n)); if n > 1 { Tier::Gold } else { return Tier::Bronze }",
            &["Gold", "Bronze"],
        ),
    ] {
        assert_eq!(
            exits(&owner(body)),
            Some(want.iter().map(|name| name.to_string()).collect()),
            "{body}"
        );
    }
    for body in [
        "other(n)",
        "loop { break Tier::Gold; }",
        "bail_out!(n); Tier::Gold",
        "matches!(n, 1 if { return Tier::Gold }); Tier::Silver",
        "let x = Tier::Gold; x",
        "step(n)?; Tier::Gold",
    ] {
        assert_eq!(exits(&owner(body)), None, "{body}");
    }
}

#[test]
fn a_call_of_the_owner_is_the_whole_operand() {
    for text in ["tier(1)", "Tier::tier(1)", "order.tier()", "&tier(1)"] {
        assert!(calls(text, "tier"), "{text}");
    }
    for text in [
        "tier(1).next()",
        "if tier(1) == Tier::Gold { a } else { b }",
        "other(tier(1))",
        "x",
    ] {
        assert!(!calls(text, "tier"), "{text}");
    }
}

#[test]
fn a_matches_assertion_gives_its_call_and_its_one_path() {
    assert_eq!(
        matched_path("assert!(matches!(tier(1, 2), Tier::Gold));"),
        Some(vec!["tier(1, 2)".to_string(), "Tier::Gold".to_string()])
    );
    for text in [
        "assert!(matches!(tier(1), Tier::Gold | Tier::Silver));",
        "assert!(matches!(tier(1), Tier::Gold if ready));",
        "assert!(!matches!(tier(1), Tier::Gold));",
    ] {
        assert_eq!(matched_path(text), None, "{text}");
    }
}
