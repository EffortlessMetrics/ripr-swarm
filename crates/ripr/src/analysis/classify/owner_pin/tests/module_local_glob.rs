//! A private file-level foreign glob (`use rayon::prelude::*;`) is visible in
//! its own module and the modules declared beneath it, so it blocks the
//! standard-macro credit of those tests and no others. Anything that leaves
//! the module ancestry unestablished keeps the workspace-wide refusal.

//!
//! Every crate root here is `#![no_std]`: only there can a glob bring in the
//! `vec!` these tests call (#23502).

use super::*;

/// [`super::index`] with a `#![no_std]` library root.
fn index(files: &[(&str, &str)]) -> RustIndex {
    let files: Vec<(&str, String)> = files
        .iter()
        .map(|(path, source)| match *path {
            LIB => (*path, format!("#![no_std] {source}")),
            path => (path, (*source).to_string()),
        })
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, source)| (*path, source.as_str()))
        .collect();
    super::index(&files)
}

/// With the standard prelude the same glob brings in no `vec!` (#23502).
#[test]
fn a_glob_beside_the_standard_prelude_blocks_no_test() {
    let own = format!("use rayon::prelude::*;\n{SUITE_BODY}");
    let public = "pub use rayon::prelude::*;\n";
    for files in [
        [(LIB, ROOT_LIB), (GLOBS, PLAIN), (SUITE, own.as_str())],
        [(LIB, ROOT_LIB), (GLOBS, public), (SUITE, SUITE_BODY)],
    ] {
        assert_eq!(refusal_of(&super::index(&files), SUITE), None, "{files:?}");
        assert!(is_binding(&refusal_of(&index(&files), SUITE)), "{files:?}");
    }
}

const GLOBS: &str = "src/globs.rs";
const SUITE: &str = "src/suite.rs";
const SUITE_TESTS: &str = "src/suite/tests.rs";
const INLINE_TESTS: &str = "src/suite/inline/tests.rs";
const ROOT_LIB: &str = "mod globs;\nmod suite;\npub fn weight(x: u32) -> u32 {\n    x * 3\n}\n";
const GLOB: &str =
    "use rayon::prelude::*;\npub fn drain(input: &mut Vec<u8>) {\n    input.clear();\n}\n";
const PLAIN: &str = "pub fn drain(input: &mut Vec<u8>) {\n    input.clear();\n}\n";
const SUITE_BODY: &str = "use crate::weight;\n\n#[test]\nfn weighs() {\n    let _ = vec![0u8];\n    assert_eq!(weight(4), 12);\n}\n";

fn refusal_of(index: &RustIndex, test_file: &str) -> Option<AssertionRefusal> {
    let test = index
        .tests()
        .iter()
        .find(|test| test.file == Path::new(test_file));
    assert!(
        test.is_some(),
        "the fixture test in {test_file} must be indexed"
    );
    let test = test?;
    assert!(
        !test.assertions.is_empty(),
        "the test's assertions must parse"
    );
    OwnerPinSyntax::default().refusal(test, &test.assertions[0], index)
}

fn is_binding(refusal: &Option<AssertionRefusal>) -> bool {
    matches!(
        refusal,
        Some(AssertionRefusal::Syntax(
            AssertionContextRefusal::MacroBinding(_)
        ))
    )
}

/// The fixture is native-valid: the modules mount and the test is credited
/// when no file carries a glob, so every refusal below is the glob's.
#[test]
fn the_control_layout_credits_the_test() {
    let index = index(&[(LIB, ROOT_LIB), (GLOBS, PLAIN), (SUITE, SUITE_BODY)]);
    assert_eq!(refusal_of(&index, SUITE), None);
}

#[test]
fn a_sibling_modules_private_glob_does_not_block_the_test() {
    let index = index(&[(LIB, ROOT_LIB), (GLOBS, GLOB), (SUITE, SUITE_BODY)]);
    assert_eq!(refusal_of(&index, SUITE), None);
}

#[test]
fn a_glob_in_the_tests_own_file_still_blocks_it() {
    let own = format!("use rayon::prelude::*;\n{SUITE_BODY}");
    let index_own = index(&[(LIB, ROOT_LIB), (GLOBS, PLAIN), (SUITE, own.as_str())]);
    assert!(is_binding(&refusal_of(&index_own, SUITE)), "own file");
}

/// #13269: a private `use` is not inherited by a child module, so a crate-root
/// glob (`use colored::*;` in `main.rs`) cannot rebind `assert_eq!` in a
/// descendant that holds no glob of its own to carry it down.
#[test]
fn an_ancestor_glob_does_not_reach_a_descendant_with_no_glob_chain() {
    let lib = format!("use rayon::prelude::*;\n{ROOT_LIB}");
    let index_root = index(&[(LIB, lib.as_str()), (GLOBS, PLAIN), (SUITE, SUITE_BODY)]);
    assert_eq!(refusal_of(&index_root, SUITE), None, "crate root");
    // Two levels down, with neither module carrying a glob.
    let lib = "use rayon::prelude::*;\nmod suite;\n";
    let child = "#[test]\nfn weighs() {\n    let _ = vec![0u8];\n    assert_eq!(2 + 2, 4);\n}\n";
    let deep = index(&[(LIB, lib), (SUITE, "mod tests;\n"), (SUITE_TESTS, child)]);
    assert_eq!(refusal_of(&deep, SUITE_TESTS), None, "two levels");
    // A `use super::*` in the test module alone reaches `suite`, not the root.
    let child = "use super::*;\n\n#[test]\nfn weighs() {\n    let _ = vec![0u8];\n    assert_eq!(2 + 2, 4);\n}\n";
    let broken = index(&[(LIB, lib), (SUITE, "mod tests;\n"), (SUITE_TESTS, child)]);
    assert_eq!(
        refusal_of(&broken, SUITE_TESTS),
        None,
        "chain stops at suite"
    );
}

/// Negative controls: every path that can carry the root glob down keeps the
/// refusal, as does any composition ripr cannot establish.
#[test]
fn an_ancestor_glob_still_blocks_a_descendant_a_glob_chain_can_reach() {
    let lib = format!("use rayon::prelude::*;\n{ROOT_LIB}");
    // `use crate::*` in the test's own module reaches the root directly.
    let via_crate = format!("use crate::*;\n{SUITE_BODY}");
    let index_crate = index(&[
        (LIB, lib.as_str()),
        (GLOBS, PLAIN),
        (SUITE, via_crate.as_str()),
    ]);
    assert!(is_binding(&refusal_of(&index_crate, SUITE)), "use crate::*");
    let via_super = format!("use super::*;\n{SUITE_BODY}");
    let index_super = index(&[
        (LIB, lib.as_str()),
        (GLOBS, PLAIN),
        (SUITE, via_super.as_str()),
    ]);
    assert!(is_binding(&refusal_of(&index_super, SUITE)), "use super::*");
    // Chained through the intermediate module and the test module.
    let lib = "use rayon::prelude::*;\nmod suite;\n";
    let child = "use super::*;\n\n#[test]\nfn weighs() {\n    let _ = vec![0u8];\n    assert_eq!(2 + 2, 4);\n}\n";
    let chained = index(&[
        (LIB, lib),
        (SUITE, "use super::*;\nmod tests;\n"),
        (SUITE_TESTS, child),
    ]);
    assert!(is_binding(&refusal_of(&chained, SUITE_TESTS)), "full chain");
    // A macro call at item position could emit the glob.
    let macro_suite = index(&[
        (LIB, lib),
        (SUITE, "emit_glob!();\nmod tests;\n"),
        (SUITE_TESTS, child),
    ]);
    assert!(is_binding(&refusal_of(&macro_suite, SUITE_TESTS)), "macro");
    // A file that does not parse cleanly may hold anything.
    let broken = index(&[
        (LIB, lib),
        (SUITE, "mod tests;\nfn broken( {\n"),
        (SUITE_TESTS, child),
    ]);
    assert!(is_binding(&refusal_of(&broken, SUITE_TESTS)), "unparsed");
}

#[test]
fn a_deep_glob_can_skip_an_intermediate_module() {
    let lib = "use rayon::prelude::*;\nmod suite;\n";
    for import in ["use crate::*;", "use super::super::*;", "use crate::{*};"] {
        let child = format!(
            "{import}\n#[test] fn weighs() {{ let _ = vec![0u8]; assert_eq!(2 + 2, 4); }}\n"
        );
        let indexed = index(&[(LIB, lib), (SUITE, "mod tests;\n"), (SUITE_TESTS, &child)]);
        assert!(is_binding(&refusal_of(&indexed, SUITE_TESTS)), "{import}");
    }
    let inline = "mod inner { use crate::*; #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); } }";
    let indexed = index(&[(LIB, lib), (SUITE, "mod tests;\n"), (SUITE_TESTS, inline)]);
    assert!(
        is_binding(&refusal_of(&indexed, SUITE_TESTS)),
        "inline module"
    );
    let generated =
        "emit_glob!(); #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); }";
    let indexed = index(&[
        (LIB, lib),
        (SUITE, "mod tests;\n"),
        (SUITE_TESTS, generated),
    ]);
    assert!(is_binding(&refusal_of(&indexed, SUITE_TESTS)), "item macro");
}

#[test]
fn a_named_import_in_an_inline_module_can_reach_an_out_of_line_child() {
    let lib = "use rayon::prelude::*;\nmod suite;\n";
    let suite = "mod inline { use crate::assert_eq; mod tests; }";
    let child = "use super::*; #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); }";
    let indexed = index(&[(LIB, lib), (SUITE, suite), (INLINE_TESTS, child)]);
    assert!(is_binding(&refusal_of(&indexed, INLINE_TESTS)));
}

#[test]
fn an_unknown_derive_may_emit_a_glob_into_an_intermediate_module() {
    let lib = "use rayon::prelude::*;\nmod suite;\n";
    let suite = "#[derive(inject::Emit)] struct Marker; mod tests;";
    let child = "use super::*; #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); }";
    let indexed = index(&[(LIB, lib), (SUITE, suite), (SUITE_TESTS, child)]);
    assert!(is_binding(&refusal_of(&indexed, SUITE_TESTS)));
}

#[test]
fn a_shadowed_test_attribute_may_emit_an_intermediate_glob() {
    let lib = "use rayon::prelude::*;\nmod suite;\n";
    let suite = "use inject::test; #[test] fn marker() {} mod tests;";
    let child = "use super::*; #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); }";
    let indexed = index(&[(LIB, lib), (SUITE, suite), (SUITE_TESTS, child)]);
    assert!(is_binding(&refusal_of(&indexed, SUITE_TESTS)));
}

#[test]
fn inert_attributes_do_not_create_a_glob_chain() {
    let lib = "use rayon::prelude::*;\nmod suite;\n";
    let suite = "/// documentation\n#[warn(dead_code)] #[derive(Debug, Clone, PartialEq, Eq)] struct Marker; mod tests;";
    let child = "use super::*; #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); }";
    let indexed = index(&[(LIB, lib), (SUITE, suite), (SUITE_TESTS, child)]);
    assert_eq!(refusal_of(&indexed, SUITE_TESTS), None);
    let nested = "#[derive(Debug)] struct Marker; mod tests { use super::*; #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); } }";
    let indexed = index(&[(LIB, lib), (SUITE, "mod tests;"), (SUITE_TESTS, nested)]);
    assert_eq!(
        refusal_of(&indexed, SUITE_TESTS),
        None,
        "inline test module"
    );
}

#[test]
fn a_shadowed_debug_derive_may_emit_an_intermediate_glob() {
    let lib = "use rayon::prelude::*;\nmod suite;\n";
    let suite = "use inject::Debug; #[derive(Debug)] struct Marker; mod tests;";
    let child = "use super::*; #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); }";
    let indexed = index(&[(LIB, lib), (SUITE, suite), (SUITE_TESTS, child)]);
    assert!(is_binding(&refusal_of(&indexed, SUITE_TESTS)));
}

#[test]
fn a_glob_reaches_a_child_test_module_file_through_use_super() {
    let parent = "use rayon::prelude::*;\nmod tests;\npub fn w() {}\n";
    let child = "use super::*;\n\n#[test]\nfn weighs() {\n    let _ = vec![0u8];\n    assert_eq!(2 + 2, 4);\n}\n";
    let lib = "mod suite;\n";
    let blocked = index(&[(LIB, lib), (SUITE, parent), (SUITE_TESTS, child)]);
    assert!(is_binding(&refusal_of(&blocked, SUITE_TESTS)));
    // Control: the same child without the parent's glob is credited.
    let control = index(&[
        (LIB, lib),
        (SUITE, "mod tests;\npub fn w() {}\n"),
        (SUITE_TESTS, child),
    ]);
    assert_eq!(refusal_of(&control, SUITE_TESTS), None);
}

#[test]
fn a_test_file_no_target_places_keeps_the_workspace_wide_refusal() {
    // `mod suite;` sits inside a macro body, so no module edge is recorded
    // for it and the file is orphaned; rustc may still compile it under the
    // glob's file, so the glob must keep blocking it.
    let lib = "mod globs;\nmacro_rules! m {\n    () => {\n        mod suite;\n    };\n}\nm!();\n";
    let orphan = index(&[(LIB, lib), (GLOBS, GLOB), (SUITE, SUITE_BODY)]);
    assert!(is_binding(&refusal_of(&orphan, SUITE)));
}

#[test]
fn a_path_attribute_mount_is_a_module_of_its_declarer() {
    // `#[path]` mounts a file as its own module: its glob stays inside it.
    let lib = "#[path = \"globs.rs\"]\nmod mounted;\nmod suite;\n";
    let mounted = index(&[(LIB, lib), (GLOBS, GLOB), (SUITE, SUITE_BODY)]);
    assert_eq!(refusal_of(&mounted, SUITE), None);
    // An unresolvable `#[path]` may mount any file anywhere, so nothing is
    // confined.
    let lib = "#[path = concat!(\"glo\", \"bs.rs\")]\nmod mounted;\nmod suite;\n";
    let unknown = index(&[(LIB, lib), (GLOBS, GLOB), (SUITE, SUITE_BODY)]);
    assert!(is_binding(&refusal_of(&unknown, SUITE)));
}

#[test]
fn an_include_fragment_glob_lands_in_its_includer_and_stays_workspace_wide() {
    let mut index = index(&[(LIB, ROOT_LIB), (GLOBS, GLOB), (SUITE, SUITE_BODY)]);
    assert_eq!(refusal_of(&index, SUITE), None, "control before include");
    index.include_targets.insert(PathBuf::from(GLOBS));
    assert!(is_binding(&refusal_of(&index, SUITE)));
}

#[test]
fn an_unresolved_include_anywhere_leaves_the_glob_workspace_wide() {
    use crate::analysis::facts::RustIncludeLimitation;
    let mut index = index(&[(LIB, ROOT_LIB), (GLOBS, GLOB), (SUITE, SUITE_BODY)]);
    index.include_limitations.push(RustIncludeLimitation {
        parent: PathBuf::from(LIB),
        line: 1,
        expression: "include!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"))".to_string(),
        reason_code: "rust_include_unresolved".to_string(),
    });
    assert!(is_binding(&refusal_of(&index, SUITE)));
}

/// RIPR-SPEC-0369 / #14116: named member re-exports do not turn a local
/// module glob into a foreign glob, even while placement is unavailable.
#[test]
fn sibling_member_reexports_preserve_assertion_admission_with_an_include_limit() {
    use crate::analysis::facts::RustIncludeLimitation;
    let lib = "mod model;\nuse model::*;\npub(crate) use model::{A, B};\nmod suite;\npub fn weight(x: u32) -> u32 { x * 3 }\n";
    for (model, admitted) in [
        ("pub struct A; pub struct B;", true),
        // #23470: rustc refuses a bare call where a glob of a macro import
        // meets the prelude's macro (E0659).
        (
            "pub struct A; pub struct B; pub use foreign::assert_eq;",
            true,
        ),
        // A local module's real macro definition must still be seen.
        (
            "pub struct A; pub struct B; macro_rules! assert_eq { ($($t:tt)*) => {} }",
            false,
        ),
    ] {
        let mut index = index(&[(LIB, lib), ("src/model.rs", model), (SUITE, SUITE_BODY)]);
        index.include_limitations.push(RustIncludeLimitation {
            parent: PathBuf::from("tests/unrelated.rs"),
            line: 1,
            expression: "include!(\"leaf.rs\")".to_string(),
            reason_code: "rust_include_nested_module_context".to_string(),
        });
        assert!(TargetRoots::new(&index).disabled, "placement stays refused");
        assert_eq!(refusal_of(&index, SUITE).is_none(), admitted, "{model}");
    }
}

#[test]
fn a_public_glob_is_not_confined() {
    let public = "pub use rayon::prelude::*;\n";
    let index = index(&[(LIB, ROOT_LIB), (GLOBS, public), (SUITE, SUITE_BODY)]);
    assert!(is_binding(&refusal_of(&index, SUITE)));
}

#[test]
fn a_withheld_file_keeps_its_glob_workspace_wide() {
    let mut withheld = WithheldMacroBindings::default();
    let packages = BTreeSet::new();
    let drop_ins = DropInManifests::default();
    // The glob is not every-name (#16060): it leaves the fold open for a
    // later binding of a core prelude name.
    assert!(!withheld.absorb(Path::new(GLOBS), GLOB, &packages, &drop_ins));
    assert!(
        withheld.glob_any_name,
        "a withheld file has no module edges"
    );
    assert!(withheld.expansion.contains_key("vec") && !withheld.trusted.contains("vec"));
    assert!(withheld.trusted.contains("json") && !withheld.trusted.contains("assert_eq"));
    assert!(withheld.by_root.is_empty());
}

/// The retained lookup agrees with the reference scan for a test in a
/// different file than its root, for every name and every asking file.
#[test]
fn the_refusal_site_names_the_glob_only_for_tests_it_reaches() {
    let index = index(&[(LIB, ROOT_LIB), (GLOBS, GLOB), (SUITE, SUITE_BODY)]);
    let syntax = OwnerPinSyntax::default();
    let roots = syntax.target_roots(&index);
    let modules = syntax.resolved_module_declarations(&index);
    let resolved = |path: &Path, line: usize, declaration: &str| {
        modules.contains(&(path.to_path_buf(), line, declaration.to_string()))
    };
    let root = Some(Path::new(LIB));
    for name in assertion_context_macros() {
        for file in [LIB, GLOBS, SUITE] {
            let file = Some(Path::new(file));
            assert_eq!(
                syntax.workspace_macro_site_for(name, root, file, &index),
                workspace_macro_binding_site_for(name, root, file, &index, roots, &resolved),
                "{name} at {file:?}"
            );
        }
    }
    let site = |file: &str| {
        syntax
            .workspace_macro_site_for("vec", root, Some(Path::new(file)), &index)
            .map(|(path, site)| (path, site.kind))
    };
    assert_eq!(site(SUITE), None);
    assert!(
        matches!(site(GLOBS), Some((path, MacroBindingKind::ForeignGlob(_))) if path == Path::new(GLOBS))
    );
    // The test's file is unknown: the glob keeps its crate-local reach.
    assert!(
        syntax
            .workspace_macro_site_for("vec", root, None, &index)
            .is_some()
    );
}

#[test]
fn review_macro_use_can_shadow_builtin_derive_in_ancestor() {
    let lib = "#[macro_use] extern crate inject;\nuse rayon::prelude::*;\nmod suite;\n";
    let suite = "#[derive(Debug)] struct Marker; mod tests;";
    let child = "use super::*; #[test] fn weighs() { let _ = vec![0u8]; assert_eq!(2 + 2, 4); }";
    let indexed = index(&[(LIB, lib), (SUITE, suite), (SUITE_TESTS, child)]);
    assert!(is_binding(&refusal_of(&indexed, SUITE_TESTS)));
}

/// #14116: std's `thread_local!` in the file does not turn the file's own
/// module glob (`mod inner; use inner::*;`) into a foreign glob, so a test in
/// that file keeps its `assert_eq!` credit. A non-std item macro still refuses.
#[test]
fn a_thread_local_beside_a_sibling_module_glob_keeps_the_test_credited() {
    let tests = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn weighs() {\n        let _ = vec![0u8];\n    assert_eq!(weight(4), 12);\n    }\n}\n";
    let body = "pub fn weight(x: u32) -> u32 {\n    x * 3 + helper()\n}\n";
    for (item_macro, admitted) in [
        ("thread_local! { static C: u8 = 0; }", true),
        ("std::thread_local! { static C: u8 = 0; }", true),
        ("dep::items! {}", false),
    ] {
        let suite = format!("mod inner;\nuse inner::*;\n{item_macro}\n{body}{tests}");
        let index = index(&[
            (LIB, "mod suite;\n"),
            (SUITE, suite.as_str()),
            ("src/suite/inner.rs", "pub fn helper() -> u32 {\n    0\n}\n"),
        ]);
        assert_eq!(
            refusal_of(&index, SUITE).is_none(),
            admitted,
            "{item_macro}"
        );
    }
}

/// #14116: `mod core; use core::*;` (ripr's own `cli/help.rs`) globs the
/// module the file declares, because a declared item shadows the extern
/// prelude. The standard-root rule declines the file for that module and the
/// local-module rule used to decline the name, so the glob was foreign under
/// both and blocked every plain `assert_eq!` in the file's tests.
#[test]
fn a_glob_of_a_declared_module_named_like_a_standard_crate_does_not_block_the_test() {
    const CORE: &str = "src/suite/core.rs";
    let lib = "mod suite;\n";
    let tests = "\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn weighs() {\n        let _ = vec![0u8];\n    assert_eq!(weight(4), 12);\n    }\n}\n";
    let weight = "pub fn weight(x: u32) -> u32 {\n    x * 3\n}\n";
    for root in ["core", "std", "alloc"] {
        let member = format!("src/suite/{root}.rs");
        let suite = format!("mod {root};\nuse {root}::*;\n{tests}");
        let local = index(&[(LIB, lib), (SUITE, suite.as_str()), (&member, weight)]);
        assert_eq!(refusal_of(&local, SUITE), None, "declared `{root}`");
    }
    // A macro the module defines is still reported at its file.
    let suite = format!("mod core;\nuse core::*;\n{tests}");
    let rebinding = format!("macro_rules! assert_eq {{ ($($t:tt)*) => {{}} }}\n{weight}");
    let rebound = index(&[
        (LIB, lib),
        (SUITE, suite.as_str()),
        (CORE, rebinding.as_str()),
    ]);
    assert!(is_binding(&refusal_of(&rebound, SUITE)), "member macro");
    // An inline module scopes its imports, so its glob stays foreign.
    let inline = format!("mod core {{ {weight} }}\nuse core::*;\n{tests}");
    let inline = index(&[(LIB, lib), (SUITE, inline.as_str())]);
    assert!(is_binding(&refusal_of(&inline, SUITE)), "inline module");
    // A second binding of the name leaves the glob's target unread.
    let aliased = format!("mod core;\nuse dep::core;\nuse core::*;\n{tests}");
    let aliased = index(&[(LIB, lib), (SUITE, aliased.as_str()), (CORE, weight)]);
    assert!(is_binding(&refusal_of(&aliased, SUITE)), "second binding");
    // A gated declaration can be compiled out, so the glob may read the
    // standard name's other holder.
    let gated = format!("#[cfg(feature = \"local\")]\nmod core;\nuse core::*;\n{tests}");
    let gated = index(&[(LIB, lib), (SUITE, gated.as_str()), (CORE, weight)]);
    assert!(is_binding(&refusal_of(&gated, SUITE)), "gated declaration");
}
