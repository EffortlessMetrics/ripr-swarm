use super::*;

/// A specifier climbing out of the workspace-relative test directory
/// refuses instead of folding a retained `..` away (#19173).
#[test]
fn relative_import_base_refuses_a_specifier_escaping_the_workspace() {
    assert_eq!(relative_import_base(Path::new("a.test.ts"), "../x"), None);
    assert_eq!(
        relative_import_base(Path::new("tests/a.test.ts"), "../../../x"),
        None
    );
    assert_eq!(
        relative_import_base(Path::new("tests/a.test.ts"), "../src/x"),
        Some(PathBuf::from("src/x"))
    );
}
