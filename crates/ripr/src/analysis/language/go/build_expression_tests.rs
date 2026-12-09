use super::{Error, MAX_BYTES, MAX_NESTING, MAX_TAGS, parse};

#[test]
fn modern_and_legacy_agree_across_all_contexts() -> Result<(), Error> {
    let expr = parse(
        Some("(linux || darwin) && !race && (arm64 || amd64)"),
        &["linux darwin", "!race", "arm64 amd64"],
    )?
    .ok_or(Error::Invalid)?;
    assert_eq!(
        expr.evaluate(|tag| Some(matches!(tag, "darwin" | "amd64"))),
        Some(true)
    );
    assert_eq!(
        expr.evaluate(|tag| Some(matches!(tag, "linux" | "arm64" | "race"))),
        Some(false)
    );
    // The first disjunct agrees; only the alternate target distinguishes these.
    assert_eq!(
        parse(Some("linux || darwin"), &["linux windows"]),
        Err(Error::Mismatch)
    );
    assert!(parse(Some("!(!linux || race)"), &["linux,!race"])?.is_some());
    Ok(())
}

#[test]
fn unresolved_tags_consider_all_consistent_assignments() -> Result<(), Error> {
    let expr = parse(Some("foo || (bar && !bar)"), &[])?.ok_or(Error::Invalid)?;
    assert_eq!(
        expr.evaluate(|tag| (tag == "foo").then_some(false)),
        Some(false)
    );
    assert_eq!(expr.evaluate(|_| None), None);
    let tautology = parse(Some("foo || !foo"), &[])?.ok_or(Error::Invalid)?;
    assert_eq!(tautology.evaluate(|_| None), Some(true));
    assert_eq!(parse(None, &["foo", "!foo"]), Err(Error::Contradictory));
    assert_eq!(
        parse(Some("!(go1.20 || gc) && gc"), &[]),
        Err(Error::Contradictory)
    );
    Ok(())
}

#[test]
fn operators_group_like_go_and_legacy_comma_binds_before_space() -> Result<(), Error> {
    let expr = parse(Some("x || y && !z"), &["x y,!z"])?.ok_or(Error::Invalid)?;
    assert_eq!(
        expr.evaluate(|tag| Some(matches!(tag, "x" | "z"))),
        Some(true)
    );
    assert_eq!(
        expr.evaluate(|tag| Some(matches!(tag, "y" | "z"))),
        Some(false)
    );
    let expr = parse(None, &["android linux,mips", "!race"])?.ok_or(Error::Invalid)?;
    assert_eq!(expr.evaluate(|tag| Some(tag == "android")), Some(true));
    assert_eq!(expr.evaluate(|tag| Some(tag == "linux")), Some(false));
    let windows = parse(Some(" linux\r"), &[" linux\r"])?.ok_or(Error::Invalid)?;
    assert_eq!(windows.evaluate(|tag| Some(tag == "linux")), Some(true));
    assert_eq!(parse(None, &[])?, None);
    Ok(())
}

#[test]
fn malformed_tags_are_refused() {
    for body in [
        "", "!", "!!tag", "(tag", "tag)", "x & y", "x | y", "a b", "tag\n", "x ||", "foo-bar",
        "! !tag", "()",
    ] {
        assert_eq!(parse(Some(body), &[]), Err(Error::Invalid), "{body}");
    }
    for legacy in ["", "x,,y", "!!x", "!", "x,", "x\ny"] {
        assert_eq!(parse(None, &[legacy]), Err(Error::Invalid), "{legacy}");
    }
    for tag in ["日本語", "٣٨٦", "é"] {
        assert!(parse(Some(tag), &[tag]).is_ok_and(|expr| expr.is_some()));
    }
    for invalid in ["Ⅷ", "²", "a\u{301}"] {
        assert_eq!(parse(Some(invalid), &[]), Err(Error::Invalid));
    }
}

#[test]
fn bounds_include_the_last_variable_and_group() -> Result<(), Error> {
    for (terms, accepted) in [(1000, true), (1001, false)] {
        let body = vec!["x"; terms].join("||");
        assert_eq!(parse(Some(&body), &[]).is_ok(), accepted);
    }
    for (terms, accepted) in [(101, true), (102, false)] {
        let legacy = vec!["x"; terms].join(",");
        assert_eq!(parse(None, &[&legacy]).is_ok(), accepted);
    }
    let names = (0..MAX_TAGS).map(|i| format!("tag{i}")).collect::<Vec<_>>();
    let maximum = names.join(" && ");
    let expr = parse(Some(&maximum), &[])?.ok_or(Error::Invalid)?;
    for name in &names {
        assert_eq!(expr.evaluate(|tag| Some(tag != name)), Some(false));
        assert_eq!(expr.evaluate(|tag| (tag != name).then_some(true)), None);
    }
    assert_eq!(expr.evaluate(|_| Some(true)), Some(true));
    assert_eq!(
        parse(Some(&format!("{maximum} || extra")), &[]),
        Err(Error::TooComplex)
    );
    let nested = format!("{}x{}", "(".repeat(MAX_NESTING), ")".repeat(MAX_NESTING));
    assert!(parse(Some(&nested), &[])?.is_some());
    assert_eq!(
        parse(Some(&format!("({nested})")), &[]),
        Err(Error::TooComplex)
    );
    assert_eq!(
        parse(Some(&"x".repeat(MAX_BYTES + 1)), &[]),
        Err(Error::TooComplex)
    );
    Ok(())
}
