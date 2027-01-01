#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
//! #22044: one hunk deletes a function and adds a test, so Git places the
//! deleted lines between lines of the test.
use super::super::super::diff::ChangedLine;
use super::super::super::rust_index::{RustIndex, summarize_file};
use super::*;
use std::path::{Path, PathBuf};

/// The removed texts that get a probe. `hunk` is the whole file as a diff.
fn removed_subjects(hunk: &str) -> Vec<String> {
    let path = PathBuf::from("src/lib.rs");
    let (mut old, mut new) = (0, 0);
    let mut source = String::new();
    let mut changed = ChangedFile {
        path: path.clone(),
        ..Default::default()
    };
    for row in hunk.lines() {
        let (sign, text) = row.split_at(1);
        let text = text.to_string();
        if sign == "-" {
            old += 1;
            changed.removed_lines.push(ChangedLine {
                line: old,
                new_side_line: new + 1,
                text,
            });
            continue;
        }
        new += 1;
        source.push_str(&text);
        source.push('\n');
        if sign == "+" {
            changed.added_lines.push(ChangedLine {
                line: new,
                new_side_line: new,
                text,
            });
        } else {
            old += 1;
        }
    }
    let mut index = RustIndex::default();
    index.insert_file_only(path.clone(), summarize_file(path, source));
    probes_for_file(Path::new("workspace"), &changed, &index)
        .into_iter()
        .filter(|probe| probe.after.is_none())
        .filter_map(|probe| probe.before)
        .collect()
}

const KEEP: &str = " pub struct A;
 fn log() {}
 impl A {
     pub fn keep(&self) -> u8 {
         1
     }
";

#[test]
fn deleted_code_stays_visible_when_a_test_is_added_below_it() {
    let deleted = "-    pub fn go(&self) -> Option<u8> {
-        log();
-        None
-    }
";
    let alone = removed_subjects(&format!("{KEEP}{deleted} }}\n"));
    for text in ["log();", "None"] {
        assert!(alone.iter().any(|found| found == text), "{alone:?}");
    }
    // Git shares the closing brace of the deleted function with the test.
    let beside = removed_subjects(&format!(
        "{KEEP}-    pub fn go(&self) -> Option<u8> {{
+}}
+
+#[cfg(test)]
+mod tests {{
+    use super::*;
+    #[test]
+    fn t() {{
         log();
-        None
+        assert_eq!(A.keep(), 1);
     }}
 }}
"
    ));
    assert!(beside.iter().any(|found| found == "None"), "{beside:?}");
    let long = removed_subjects(&format!(
        "{KEEP}+}}
+
+#[cfg(test)]
+mod tests {{
+    use super::*;
+    #[test]
+    fn t() {{
+        log();
{deleted}+        assert_eq!(A.keep(), 1);
+    }}
 }}
"
    ));
    assert_eq!(long, alone);
}

#[test]
fn a_deleted_test_line_is_no_deleted_behavior() {
    let subjects = removed_subjects(
        " fn log() {}
-#[test]
-fn t() {
-    log();
-    assert_eq!(1, 1);
+pub fn go() -> u8 {
+    1
 }
",
    );
    assert_eq!(subjects, Vec::<String>::new());
}
