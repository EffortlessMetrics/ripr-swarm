use super::every_changed_file;
use std::path::Path;

const TEXT: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-const A: u8 = 1;\n+const A: u8 = 2;\n";

#[test]
fn a_section_that_hides_rust_code_leaves_the_diff_unknown() {
    let names = |more: &str| {
        every_changed_file(&format!("{TEXT}{more}"), Path::new("/nowhere")).map(|files| {
            files
                .iter()
                .map(|file| file.path.display().to_string())
                .collect::<Vec<_>>()
        })
    };
    let binary = |name: &str| {
        format!(
            "diff --git a/{name} b/{name}\nindex 1111111..2222222 100644\nBinary files a/{name} and b/{name} differ\n"
        )
    };
    let only = Some(vec!["src/a.rs".to_string()]);
    assert_eq!(names(""), only);
    assert_eq!(names(&binary("logo.png")), only);
    assert_eq!(
        names(
            "diff --git a/old.md b/old.md\ndeleted file mode 100644\n--- a/old.md\n+++ /dev/null\n@@ -1 +0,0 @@\n-notes\n"
        ),
        only
    );
    let patch = |name: &str| {
        format!(
            "diff --git a/{name} b/{name}\nindex 8352675..1592e5c 100644\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nKcmZQzWC8#H2LJ>B\n\n"
        )
    };
    let patch_quoted = |name: &str| {
        format!(
            "diff --git \"a/{name}\" \"b/{name}\"\nindex 8352675..1592e5c 100644\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nKcmZQzWC8#H2LJ>B\n\n"
        )
    };
    assert_eq!(names(&patch("logo.png")), only);
    assert_eq!(names(&patch("assets/logo.rs.png")), only);
    assert_eq!(
        names(
            "diff --git a/src/b.rs b/src/b.rs\ndeleted file mode 100644\n--- a/src/b.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-fn b() {}\n"
        ),
        only
    );
    for hidden in [
        binary("src/b.rs"),
        patch("src/b.rs"),
        patch_quoted("src/b.rs"),
        "diff --git a/dep b/dep\nindex 1111111..2222222 160000\n--- a/dep\n+++ b/dep\n@@ -1 +1 @@\n-Subproject commit 1111111111111111111111111111111111111111\n+Subproject commit 2222222222222222222222222222222222222222\n".to_string(),
        "diff --git a/src/b.rs b/src/b.rs\nnew file mode 120000\n--- /dev/null\n+++ b/src/b.rs\n@@ -0,0 +1 @@\n+a.rs\n\\ No newline at end of file\n".to_string(),
        "diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n".to_string(),
        "diff --cc src/b.rs\nindex 1111111,2222222..3333333\n--- a/src/b.rs\n+++ b/src/b.rs\n@@@ -1,1 -1,1 +1,1 @@@\n- fn a() {}\n -fn b() {}\n++fn c() {}\n".to_string(),
    ] {
        assert_eq!(names(&hidden), None, "{hidden}");
    }
}
