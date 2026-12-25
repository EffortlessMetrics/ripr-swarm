#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
//! #18222: work the macro-site scan repeats per queried name. A file is
//! scanned once for the union of trusted names and once more per singleton
//! name, so a per-node check that does not depend on the names, or a
//! whole-tree walk per import, multiplies across those scans.

use super::*;
use std::cell::Cell;
use std::collections::BTreeSet;

fn globs_and_modules(globs: usize) -> String {
    let mut source = String::from("mod a;\nmod b;\nmod c;\n");
    for i in 0..globs {
        source.push_str(&format!("use foreign{i}::*;\n"));
    }
    source.push_str("#[test]\nfn t() { assert_eq!(vec![1], vec![1]); }\n");
    source
}

/// Each private file-level foreign glob (which can rebind `vec`, not a
/// core prelude macro) asks whether every out-of-line
/// `mod` of the file resolves. The answer is the file's, so a scan asks
/// each module once, not once per glob.
#[test]
fn out_of_line_modules_are_resolved_once_per_scan_not_per_glob() {
    let source = globs_and_modules(30);
    let asked = Cell::new(0usize);
    let resolved = |_: usize, _: &str| {
        asked.set(asked.get() + 1);
        true
    };
    let (union, singletons) = trusted_macro_binding_site_sets(
        &source,
        &BTreeSet::new(),
        &["assert_eq", "vec"],
        &["vec"],
        &resolved,
        &|_| false,
    );
    // Fixture control: every glob is a foreign-glob site, confined to the
    // module because all three modules resolve.
    let globs: Vec<_> = union
        .iter()
        .filter(|(name, site)| {
            name == "vec" && matches!(site.kind, MacroBindingKind::ForeignGlob(_))
        })
        .collect();
    assert_eq!(globs.len(), 30);
    assert!(globs.iter().all(|(_, site)| site.module_local));
    assert_eq!(
        singletons
            .iter()
            .filter(|(_, site)| matches!(site.kind, MacroBindingKind::ForeignGlob(_)))
            .count(),
        30
    );
    // Two scans (the union and one singleton) of three modules each. The
    // per-glob walk asked 30 x 3 per scan.
    assert_eq!(asked.get(), 6, "module resolution asked per glob");
}

/// The memo keeps the answer: one unresolved module still leaves every
/// glob unconfined, and the walk stops at it as before.
#[test]
fn an_unresolved_module_still_unconfines_every_glob() {
    let source = globs_and_modules(5);
    let asked = std::cell::RefCell::new(Vec::new());
    let resolved = |_: usize, declaration: &str| {
        asked.borrow_mut().push(declaration.to_string());
        declaration != "mod b;"
    };
    let (union, _) = trusted_macro_binding_site_sets(
        &source,
        &BTreeSet::new(),
        &["vec"],
        &[],
        &resolved,
        &|_| false,
    );
    let globs: Vec<_> = union
        .iter()
        .filter(|(_, site)| matches!(site.kind, MacroBindingKind::ForeignGlob(_)))
        .collect();
    assert_eq!(globs.len(), 5);
    assert!(globs.iter().all(|(_, site)| !site.module_local));
    assert_eq!(*asked.borrow(), ["mod a;", "mod b;"]);
}

/// Only a scan that queries a leveled logging macro can report a
/// `tracing`/`log` rebinding, so the other per-name scans skip that
/// per-node check. The site itself is still reported.
#[test]
fn logging_root_checks_run_only_for_scans_naming_a_logging_macro() {
    let source =
        "use compat as tracing;\nuse other::thing;\n#[test]\nfn t() { assert_eq!(1, 1); }\n";
    let _ = take_logging_root_checks();
    let (union, singletons) = trusted_macro_binding_site_sets(
        source,
        &BTreeSet::new(),
        &["assert_eq", "info"],
        &["assert_eq"],
        &|_, _| true,
        &|_| false,
    );
    let union_checks = take_logging_root_checks();
    assert!(union_checks > 0, "the union scan queries `info`");
    assert!(
        union
            .iter()
            .any(|(name, site)| name == "info" && site.kind == MacroBindingKind::Import),
        "{union:?}"
    );
    assert!(singletons.iter().all(|(name, _)| name == "assert_eq"));
    // The `assert_eq` singleton alone, with no logging macro queried.
    let _ = trusted_macro_binding_site_sets(
        source,
        &BTreeSet::new(),
        &["assert_eq"],
        &["assert_eq"],
        &|_, _| true,
        &|_| false,
    );
    assert_eq!(take_logging_root_checks(), 0);
}

/// The narrowed lookup agrees with normalizing every package name.
#[test]
fn workspace_package_lookup_matches_normalized_names() {
    let packages: BTreeSet<String> = [
        "a",
        "a-b",
        "a_c",
        "ab",
        "sp-runtime",
        "sp-runtime-interface",
        "sp_core",
        "x-y-z",
        "x_y-q",
        "frame",
        "frame-support",
        "",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let roots = [
        "a",
        "a_b",
        "a_c",
        "ab",
        "a_",
        "b",
        "sp_runtime",
        "sp_runtime_interface",
        "sp_core",
        "sp",
        "sp_",
        "x_y_z",
        "x_y_q",
        "x_y",
        "frame",
        "frame_support",
        "frame_",
        "",
        "_",
        "a__b",
        "a-b",
        "sp-runtime",
        "x-y_z",
        "-",
        "a_-b",
    ];
    for root in roots {
        let normalized = packages
            .iter()
            .any(|package| package.replace('-', "_") == root);
        assert_eq!(
            names_workspace_package(&packages, root),
            normalized,
            "root {root:?}"
        );
    }
    // Discriminating controls: hyphenated packages answer to the `_` root.
    assert!(names_workspace_package(&packages, "sp_runtime"));
    assert!(names_workspace_package(&packages, "x_y_z"));
    assert!(!names_workspace_package(&packages, "sp_runtim"));
    // A root spelling `-` matches no normalized name, even the package
    // spelled the same way.
    assert!(!names_workspace_package(&packages, "sp-runtime"));
}
