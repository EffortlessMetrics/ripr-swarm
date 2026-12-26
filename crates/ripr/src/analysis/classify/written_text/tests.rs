#![cfg(not(ripr_lib_test_skip = "analysis::classify::written_text"))]
use super::{is_value_of, is_written_buffer, rendered_value};

#[test]
fn one_placeholder_renders_one_value() {
    for (assertion, value) in [
        (r#"assert_eq!(format!("{}", v), "7");"#, "v"),
        (r#"assert_eq!("7", format!("{v}"));"#, "v"),
        (r#"assert_eq!(format!("{0}", self::V), "7");"#, "self::V"),
        (r#"assert_eq!(format!("{}", 7), "7");"#, "7"),
        (r#"assert_eq!(std::format!("{}", v), "7");"#, "v"),
        (r#"assert_eq!(format!("{text}", text = v), "7");"#, "v"),
        (r#"assert_eq!(::std::format!["{}", v], "7");"#, "v"),
    ] {
        assert_eq!(
            rendered_value(assertion).as_deref(),
            Some(value),
            "{assertion}"
        );
    }
    for assertion in [
        r#"assert_eq!(v.name(), "{v}");"#,
        r#"assert_eq!(format!("{} {}", v, w), "7 8");"#,
        r#"assert_eq!(format!("v{}", v), "v7");"#,
        r#"assert_eq!(ours::format!("{}", v), "7");"#,
        r#"assert_eq!(format!("{:>4}", v), "   7");"#,
        r#"assert_eq!(format!("{{}}"), "{}");"#,
        r#"assert_eq!(format!("{text}", other = v), "7");"#,
        r#"assert_eq!(format!("{}", v), format!("{}", w));"#,
    ] {
        assert_eq!(rendered_value(assertion), None, "{assertion}");
    }
}

#[test]
fn a_buffer_is_written_when_a_call_that_reaches_the_owner_borrows_it() {
    let written = |body: &str| {
        let assertion = "assert_eq!(format!(\"{s}\"), \"7\")";
        is_written_buffer(body, assertion, "s", |loan| {
            loan.callee == "put" && loan.position == 0
        })
    };
    assert!(written(
        "fn t() { let mut s = String::new(); s.clear(); put(&mut s, 7); assert_eq!(format!(\"{s}\"), \"7\"); s.clear(); }"
    ));
    assert!(written(
        "fn t() { let mut s = String::new(); put(&mut s, 7); }"
    ));
    assert!(written(
        "fn t() { let mut s = String::new(); assert!(put(&mut s, 7).is_ok()); }"
    ));
    for body in [
        "fn t() { let mut s = String::new(); other(&mut s, 7); }",
        "fn t() { let mut s = String::new(); assert_eq!(format!(\"{s}\"), \"7\"); put(&mut s, 7); }",
        "fn t() { let mut s = String::new(); put(&mut s, 7); s.clear(); assert_eq!(format!(\"{s}\"), \"7\"); }",
        "fn t() { let mut s = String::new(); put(&mut s, 7); s = seven(); assert_eq!(format!(\"{s}\"), \"7\"); }",
        "fn t() { let mut s = String::new(); put(&mut s, 7); std::mem::take(&mut s); assert_eq!(format!(\"{s}\"), \"7\"); }",
        "fn t() { let mut s = String::new(); put(&mut r, 7); }",
        "fn t() { let mut s = Log::new(); put(&mut s, 7); }",
        "fn t() { let mut s = String::new(); put(&mut s, 7); let s = 1; }",
    ] {
        assert!(!written(body), "{body}");
    }
}

#[test]
fn a_value_is_of_a_type_it_or_its_binding_names() {
    let types = ["Version".to_string(), "BIG".to_string()];
    let body = "fn t() { let v = super::Version { major: 1 }; let n = 7; \
                let len = Version::parse(\"7\").len(); let major = Version::parse(\"7\").major; \
                let next: Version = Pair::of(Version::parse(\"7\")).first; \
                let count = Version::count(); }";
    for (value, expected) in [
        ("v", true),
        ("&v", true),
        ("BIG", true),
        ("Version { major: 1 }", true),
        ("n", false),
        ("len", false),
        ("major", false),
        ("next", true),
        ("count", false),
        ("Version::count()", false),
        ("Version::parse(\"7\").major", false),
        ("Version::parse(\"7\")", true),
        ("7", false),
    ] {
        let found = is_value_of(body, value, &types, |function| function == "count");
        assert_eq!(found, expected, "{value}");
    }
}
