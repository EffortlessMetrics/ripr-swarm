#![cfg(not(ripr_lib_test_skip = "analysis::language::go"))]
use super::{
    GoAdapter,
    parser::{Limit, MAX_BYTES, MAX_NODES, MAX_REGIONS, Outcome},
};

#[test]
fn parses_valid_go() {
    assert_eq!(
        GoAdapter::parse(
            "package p\nfunc id[T any](x T) T { return x }\n".into(),
            || false
        ),
        Outcome::Complete
    );
}

#[test]
fn partial_tree_projects_byte_ranges_and_keeps_intact_siblings() -> Result<(), &'static str> {
    let source = "// π\npackage p\nfunc bad() { return a + }\nfunc good() {}\n";
    let Outcome::Partial {
        damage,
        intact_siblings,
    } = GoAdapter::parse(source.into(), || false)
    else {
        return Err("expected a partial tree");
    };
    assert!(!damage.is_empty());
    let bad_start = source.find("return").ok_or("fixture lacks return")?;
    let bad_end = source.find("func good").ok_or("fixture lacks sibling")?;
    assert!(
        damage
            .iter()
            .all(|span| span.start >= bad_start && span.end <= bad_end)
    );
    assert!(
        intact_siblings
            .iter()
            .any(|r| source.get(r.clone()) == Some("func good() {}"))
    );
    assert!(
        !intact_siblings
            .iter()
            .any(|r| source[r.clone()].contains("func bad"))
    );
    Ok(())
}

#[test]
fn missing_token_has_zero_width() -> Result<(), &'static str> {
    let Outcome::Partial { damage, .. } =
        GoAdapter::parse("package p\nfunc f() { return 1\n".into(), || false)
    else {
        return Err("expected a partial tree");
    };
    assert!(damage.iter().any(|span| span.is_empty()));
    Ok(())
}

#[test]
fn bounds_input_tree_and_projection() {
    assert_eq!(
        GoAdapter::parse(" ".repeat(MAX_BYTES + 1), || false),
        Outcome::Limited(Limit::SourceBytes)
    );
    assert_eq!(
        GoAdapter::parse(
            format!("package p\n{}", "var a = 1\n".repeat(MAX_NODES / 4)),
            || false
        ),
        Outcome::Limited(Limit::TreeNodes)
    );
    assert_eq!(
        GoAdapter::parse(
            format!(
                "package p\n{}func bad() {{ return a + }}\n",
                "func f() {}\n".repeat(MAX_REGIONS)
            ),
            || false
        ),
        Outcome::Limited(Limit::Regions)
    );
}

#[test]
fn cancellation_stops_native_parse() {
    let polls = std::cell::Cell::new(0);
    let cancelled = || {
        polls.set(polls.get() + 1);
        polls.get() >= 3
    };
    assert_eq!(
        GoAdapter::parse(
            format!("package p\n{}", "var a = 1\n".repeat(4096)),
            cancelled
        ),
        Outcome::Limited(Limit::Cancelled)
    );
    assert_eq!(polls.get(), 3);
}
