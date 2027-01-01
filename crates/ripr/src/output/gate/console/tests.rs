use super::preview_files;

#[test]
fn preview_files_come_from_the_warning_or_not_at_all() {
    assert_eq!(
        preview_files(
            "t: findings for the changed preview-language files (a (1).py, b.ts, and 2 more) are not projected"
        ),
        Some("a (1).py, b.ts, and 2 more")
    );
    assert_eq!(preview_files("t: some other wording"), None);
    assert_eq!(
        preview_files("t: preview-language files () are not x"),
        None
    );
}
