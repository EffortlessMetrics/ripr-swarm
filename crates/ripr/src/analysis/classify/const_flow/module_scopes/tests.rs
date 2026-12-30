use super::{ModuleScopes, module_scopes};

fn scopes() -> ModuleScopes {
    module_scopes(
        "fn root() {}\n\
         mod a {\n\
         fn one() {\n\
         let x = 1;\n\
         }\n\
         mod b { \n\
         fn two() {}\n\
         }\n\
         }\n\
         mod a {\n\
         fn three() {}\n\
         }\n\
         }\n\
         fn last() {}\n",
    )
}

#[test]
fn a_line_reads_the_modules_and_blocks_around_it() {
    let scopes = scopes();
    assert_eq!(scopes.modules_at(1), Some(vec![]));
    assert_eq!(scopes.modules_at(3), Some(vec!["a"]));
    assert_eq!(scopes.modules_at(4), None);
    assert_eq!(scopes.module_chain_at(4), Some(vec!["a"]));
    assert_eq!(scopes.modules_at(7), Some(vec!["a", "b"]));
    assert_eq!(scopes.modules_at(14), Some(vec![]));
    assert_eq!(scopes.modules_at(0), None);
    assert_eq!(scopes.modules_at(15), None);
}

#[test]
fn separate_blocks_with_the_same_module_names_are_one_scope() {
    let scopes = scopes();
    assert!(scopes.shares(3, &[3, 11]));
    assert!(!scopes.shares(3, &[7]));
    assert!(!scopes.shares(4, &[4]));
    assert!(!scopes.shares(3, &[15]));
}

#[test]
fn nested_blocks_are_stored_once_each() {
    let depth = 3_000;
    let source = format!("{}{}", "if a {\n".repeat(depth), "}\n".repeat(depth));
    let scopes = module_scopes(&source);
    assert_eq!(scopes.0.blocks.len(), depth + 1);
    assert_eq!(scopes.0.by_line.len(), depth * 2);
    assert_eq!(scopes.modules_at(depth), None);
    assert_eq!(scopes.modules_at(1), Some(vec![]));
}
