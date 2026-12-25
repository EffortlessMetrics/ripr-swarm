use super::{blanked_test_file, compute};
use std::path::Path;

const FILE: &str = "import { f } from './f';\nsetup();\ntest('a', () => { f(1); });\ntest('b', () => { f(2); });\n";

#[test]
fn bodies_are_blanked_once_and_shared() {
    let bodies = ["() => { f(1); }", "() => { f(2); }"];
    let first = blanked_test_file(Path::new("t/a.test.ts"), FILE, &bodies, false);
    let again = blanked_test_file(Path::new("t/a.test.ts"), FILE, &bodies, false);
    assert_eq!(
        first.as_deref(),
        Some("import { f } from './f';\nsetup();\ntest('a', );\ntest('b', );\n")
    );
    assert_eq!(first, again);
    assert_eq!(first.as_deref(), compute(FILE, &bodies, false).as_deref());
}

#[test]
fn a_body_that_is_not_unique_refuses() {
    let twice = format!("{FILE}helper(() => {{ f(1); }});\n");
    assert_eq!(
        blanked_test_file(
            Path::new("t/b.test.ts"),
            &twice,
            &["() => { f(1); }"],
            false
        ),
        None
    );
    assert_eq!(
        blanked_test_file(Path::new("t/b.test.ts"), FILE, &["missing"], false),
        None
    );
}

#[test]
fn a_changed_text_or_body_set_is_not_served_from_the_cache() {
    let path = Path::new("t/c.test.ts");
    let bodies = ["() => { f(1); }"];
    let before = blanked_test_file(path, FILE, &bodies, false);
    let edited = FILE.replace("setup();", "other();");
    let after = blanked_test_file(path, &edited, &bodies, false);
    assert_ne!(before, after);
    assert_eq!(
        after.as_deref(),
        compute(&edited, &bodies, false).as_deref()
    );
    let both = blanked_test_file(path, FILE, &["() => { f(1); }", "() => { f(2); }"], false);
    assert_ne!(before, both);
}
