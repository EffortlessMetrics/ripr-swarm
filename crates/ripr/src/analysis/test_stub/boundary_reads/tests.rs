#![cfg(not(ripr_lib_test_skip = "analysis::test_stub"))]
use super::reads_parameter;

/// Reads `binding` in a boundary that no source surrounds.
fn reads(boundary: &str, binding: &str) -> bool {
    reads_parameter("", 0, boundary, binding)
}

#[test]
fn a_boundary_reads_the_locals_it_names() {
    for (boundary, binding) in [
        ("k <= bound", "k"),
        ("k <= bound", "bound"),
        ("self.tokens == n", "n"),
        ("x.len() > 3", "x"),
        ("(a+b)>c", "b"),
        ("cfg.limit > limit", "limit"),
        ("(0..n).contains(&k)", "n"),
        ("(0..=n).contains(&k)", "n"),
        ("größe > 3", "größe"),
        // A raw parameter read without its prefix, and the other way round.
        ("val < k", "r#val"),
        ("r#val < k", "val"),
        // The shorthand reads the local.
        ("C { x } == base", "x"),
        ("let Some(m) = found && m > n", "n"),
        ("matches!(n, 0..=9)", "n"),
        ("len!(C { x: n }) > 3", "n"),
        ("sum!(0..n) > 3", "n"),
        // The closure's `n` is another one, and the first `n` is not.
        ("n > rows.iter().filter(|n| n.on).count()", "n"),
        ("(if let Some(n) = found { n } else { n }) > 3", "n"),
    ] {
        assert!(reads(boundary, binding), "`{binding}` in `{boundary}`");
    }
}

#[test]
fn a_name_that_is_not_the_local_is_not_read() {
    for (boundary, binding) in [
        ("k <= bound", "n"),
        ("k <= bound", "d"),
        ("k <= bound", "boun"),
        ("k <= bound", ""),
        ("limit_max > 3", "limit"),
        ("größe > 3", "gr"),
        ("cfg.limit > 3", "limit"),
        ("cfg . limit > 3", "limit"),
        ("cfg.limit() > 3", "limit"),
        ("name == \"n\"", "n"),
        ("name == 'n'", "n"),
        ("k > 3 /* n */", "n"),
        ("k > Kind::n", "n"),
        ("k > n::MAX", "n"),
        ("k as n > 3", "n"),
        ("C { x: base } == other", "x"),
        ("rows.iter().filter(|n| n.on).count() > 3", "n"),
        ("(match found { Some(n) => n, None => 0 }) > 3", "n"),
        ("(if let Some(n) = found { n } else { 0 }) > 3", "n"),
        ("let Some(n) = found && n > 3", "n"),
        ("{ let n = 4; n } > k", "n"),
        ("len!(cfg.n, Kind::n, C { n: k }, \"n\") > 3", "n"),
        // Not an expression: nothing is known to be read.
        ("n >", "n"),
    ] {
        assert!(!reads(boundary, binding), "`{binding}` in `{boundary}`");
    }
}

/// Where the owner binds the name again before the boundary, the boundary
/// reads that local.
#[test]
fn a_local_of_the_owner_hides_the_parameter() -> Result<(), String> {
    for (body, read) in [
        ("n > 3", true),
        ("let m = n; n > 3", true),
        ("{ let n = 4; } n > 3", true),
        ("let n = n * 2; n > 3", false),
        ("let (n, m) = pair; n > 3", false),
        ("for n in rows { if n > 3 {} } false", false),
        ("if let Some(n) = found { return n > 3; } false", false),
        ("if let Some(n) = found { true } else { n > 3 }", true),
        ("while let Some(n) = next() { if n > 3 {} } false", false),
        ("rows.iter().any(|n| n > 3)", false),
        ("fn inner(n: u32) {} n > 3", true),
    ] {
        let source = format!("fn owner(n: u32) -> bool {{ {body} }}");
        let offset = source.find("n > 3").ok_or("no boundary")?;
        let found = reads_parameter(&source, offset, "n > 3", "n");
        assert_eq!(found, read, "{body}");
    }
    Ok(())
}
