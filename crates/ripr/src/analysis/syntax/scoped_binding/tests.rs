#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::scoped_binding_covers_line;

#[test]
fn a_scoped_binding_covers_its_body_and_nothing_after_it() {
    for (form, body) in [
        (
            "closure",
            "fn t() {\n    let f = |dt: F| {\n        dt(1)\n    };\n    dt(2);\n}",
        ),
        (
            "for",
            "fn t() {\n    for dt in calls {\n        dt(1);\n    }\n    dt(2);\n}",
        ),
        (
            "match",
            "fn t() {\n    match call { dt => {\n        dt(1)\n    } };\n    dt(2);\n}",
        ),
        (
            "if let",
            "fn t() {\n    if let Some(dt) = call && ready {\n        dt(1);\n    }\n    dt(2);\n}",
        ),
        (
            "while let",
            "fn t() {\n    while let Some(dt) = next() {\n        dt(1);\n    }\n    dt(2);\n}",
        ),
        (
            "nested fn",
            "fn t() {\n    fn run(dt: F) {\n        dt(1);\n    }\n    dt(2);\n}",
        ),
        (
            "macro input",
            "fn t() {\n    check!(|dt| {\n        dt(1)\n    });\n    dt(2);\n}",
        ),
    ] {
        assert!(scoped_binding_covers_line(body, "dt", 2), "{form}: inside");
        assert!(!scoped_binding_covers_line(body, "dt", 4), "{form}: after");
        assert!(
            !scoped_binding_covers_line(body, "other", 2),
            "{form}: other name"
        );
    }
    let parameter = "fn t(dt: F) {\n    dt(1);\n}";
    assert!(scoped_binding_covers_line(parameter, "dt", 1));
}

#[test]
fn a_scoped_binding_is_a_bound_name_and_not_a_field_label() {
    let labelled = "fn t() {\n    match input {\n        S { dt: value } => dt(value),\n    }\n}";
    assert!(!scoped_binding_covers_line(labelled, "dt", 2));
    assert!(scoped_binding_covers_line(labelled, "value", 2));
    let shorthand = "fn t() {\n    match input {\n        S { dt, .. } => dt(1),\n    }\n}";
    assert!(scoped_binding_covers_line(shorthand, "dt", 2));
    let macro_pattern = "fn t() {\n    match input {\n        bind!(dt) => dt(1),\n    }\n}";
    assert!(scoped_binding_covers_line(macro_pattern, "dt", 2));
}

#[test]
fn a_bare_body_is_read_and_an_unreadable_one_may_bind() {
    let bare = "for dt in calls {\n    dt(1);\n}\ndt(2);";
    assert!(scoped_binding_covers_line(bare, "dt", 1));
    assert!(!scoped_binding_covers_line(bare, "dt", 3));
    assert!(scoped_binding_covers_line("fn t( { dt(1) ", "dt", 0));
}
