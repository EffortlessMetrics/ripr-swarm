#![cfg(not(ripr_lib_test_skip = "analysis::classify::helper_transfer"))]
//! Re-export handling in receiver old-side comparison (#20909).

use super::*;
use crate::analysis::syntax::parse_clean_source_file;

fn owner_path(source: &str) -> Vec<String> {
    let file = parse_clean_source_file(source)
        .expect("parse source")
        .tree();
    let function = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|function| name_of(function).as_deref() == Some("over"))
        .expect("owner");
    path_of(function.syntax())
}

fn changed_between(old_source: &str, new_source: &str) -> Names {
    let old = parse_clean_source_file(old_source)
        .expect("parse old")
        .tree();
    let new = parse_clean_source_file(new_source)
        .expect("parse new")
        .tree();
    changed_constants(&new, &old, &owner_path(new_source), "Quota")
}

const QUOTA: &str = "pub struct Quota {\n    pub limit: u64,\n}\n";
const OWNER: &str =
    "impl Quota {\n    pub fn over(&self, n: u64) -> bool {\n        n >= self.limit\n    }\n}\n";

#[test]
fn added_plain_reexport_of_the_only_struct_does_not_count() {
    let old = format!(
        "{QUOTA}impl Quota {{\n    pub fn over(&self, n: u64) -> bool {{\n        n > self.limit\n    }}\n}}\n"
    );
    let new = format!("{QUOTA}{OWNER}pub mod prelude {{\n    pub use super::Quota;\n}}\n");
    assert!(!changed_between(&old, &new).contains("Quota"));
}

#[test]
fn renamed_added_reexport_still_counts() {
    let old = format!("{QUOTA}pub struct Legacy {{ pub limit: u64 }}\n{OWNER}");
    let new = format!(
        "{QUOTA}pub struct Legacy {{ pub limit: u64 }}\n{OWNER}pub mod api {{\n    pub use super::Legacy as Quota;\n}}\n"
    );
    assert!(changed_between(&old, &new).contains("Quota"));
}

#[test]
fn competing_glob_reexport_in_the_same_module_still_counts() {
    let old = format!("{QUOTA}{OWNER}");
    let new = format!(
        "{QUOTA}{OWNER}pub mod other {{ pub const LOW: u64 = 1; }}\npub mod prelude {{\n    pub use super::Quota;\n    pub use super::other::*;\n}}\n"
    );
    assert!(changed_between(&old, &new).contains("Quota"));
}

#[test]
fn two_structs_of_the_same_name_still_count() {
    let old = format!("{QUOTA}{OWNER}");
    let new = format!(
        "{QUOTA}pub mod shadow {{ pub struct Quota {{ pub limit: u64 }} }}\n{OWNER}pub mod prelude {{\n    pub use super::Quota;\n}}\n"
    );
    assert!(changed_between(&old, &new).contains("Quota"));
}

#[test]
fn changed_reexport_still_counts() {
    let old = format!(
        "{QUOTA}pub struct Legacy {{ pub limit: u64 }}\nimpl Quota {{\n    pub fn over(&self, n: u64) -> bool {{\n        n > self.limit\n    }}\n}}\npub mod api {{ pub use super::Legacy as Quota; }}\n"
    );
    let new = format!("{QUOTA}{OWNER}pub mod api {{ pub use super::Quota; }}\n");
    assert!(changed_between(&old, &new).contains("Quota"));
}
