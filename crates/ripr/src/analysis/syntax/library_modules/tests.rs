use super::*;

/// Two libraries can hold the same `lib.rs` text, and an answer names
/// files below its own directory, so the memo keeps them apart (#20592).
#[test]
fn equal_sources_in_two_directories_keep_their_own_paths() {
    let source = "mod parse;\n#[path = \"other.rs\"]\nmod renamed;\n";
    let _scope = run_memo::enter();
    for _ in 0..2 {
        for directory in ["a/src", "b/src"] {
            let directory = Path::new(directory);
            assert_eq!(
                library_module_paths(source, directory, directory),
                Some(vec![
                    LibraryModulePath::Default(directory.join("parse")),
                    LibraryModulePath::Literal(directory.join("other.rs")),
                ])
            );
        }
    }
}

#[test]
fn a_memo_scope_reads_a_library_file_once() {
    let source = "mod parse;\n";
    let directory = Path::new("memo-once/src");
    let _scope = run_memo::enter();
    let first = library_module_paths(source, directory, directory);
    let before = run_memo::memo_stats();
    assert_eq!(library_module_paths(source, directory, directory), first);
    assert!(run_memo::memo_stats().since(before).hits >= 1);
}
