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
    // One scan of three modules, which also answers for the singleton
    // (#11613). The per-glob walk asked 30 x 3 per scan.
    assert_eq!(asked.get(), 3, "module resolution asked per glob");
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

const NAMES: [&str; 6] = ["assert_eq", "assert", "vec", "info", "json", "anyhow"];

/// #11613: the scan for all trusted names answers each per-name query, so a
/// file is scanned once and not once more for each of about thirty names.
#[test]
fn a_file_is_scanned_once_for_all_names() {
    let scans = |source: &str| {
        let before = BINDING_SITE_SCANS.with(Cell::get);
        let (union, singletons) = trusted_macro_binding_site_sets(
            source,
            &BTreeSet::new(),
            &NAMES,
            &NAMES,
            &|_, _| true,
            &|_| false,
        );
        let done = BINDING_SITE_SCANS.with(Cell::get) - before;
        (union.len(), singletons.len(), done)
    };
    let test = "#[test]\nfn t() { assert_eq!(vec![1], vec![1]); info!(\"json anyhow\"); }\n";
    assert_eq!(scans(&format!("wrap!(1, 2);\n{test}")), (0, 0, 1));
    // The glob is a site of the four names outside the core prelude.
    assert_eq!(scans(&format!("use foreign::*;\n{test}")), (4, 4, 1));
    // Where one name's binding makes another's, each name is still read.
    let (union, singletons, done) = scans(&format!(
        "macro_rules! vec {{ () => {{}}; }}\nvec!(#[macro_use] mod x;);\n{test}"
    ));
    assert!(union > 1 && singletons > 1, "{union} {singletons}");
    assert!(done > 1, "{done}");
}

/// The premise of the reuse above: unless the names interact, a scan for one
/// name reports exactly the sites the scan for all names has for it.
#[test]
fn a_per_name_scan_repeats_the_sites_of_the_scan_for_all_names() {
    let (mut alone, mut with_sites, mut interacting, mut differing) = (0, 0, 0, 0);
    for source in [
        "use foreign::*;",
        "use std::*;",
        "use foreign::assert_eq;",
        "use foreign::{assert, info as vec};",
        "use anyhow;",
        "use crate::x::*;",
        "extern crate other as std;",
        "extern crate core as std;",
        "#[macro_use] mod helpers;",
        "#[macro_use] extern crate foreign;",
        "#![no_implicit_prelude]",
        "macro_rules! vec { () => {}; }",
        "macro_rules! own { () => {}; }\nown!(assert_eq);",
        "macro_rules! emit { () => { use foreign::*; }; }",
        "macro_rules! emit { ($name:ident) => { macro_rules! $name { () => {} } }; }",
        "macro_rules! vec { ($name:ident) => { macro_rules! $name { () => {} } }; }",
        "macro_rules! emit { () => { macro_rules! vec { () => {} } }; }",
        "macro_rules! vec { () => {}; }\nfn f() { vec!(assert_eq!(1, 1)); }",
        "macro_rules! vec { () => {}; }\nfn f() { vec!(#[macro_use] mod x;); }",
        "fn a() { assert!(info!(1)); }\nfn b() { vec!(assert!(1)); }\nuse other::vec;",
        "wrap!(assert_eq!(mod tests;));",
        "wrap!(vec, json, vec);",
        "wrap!(plain);",
        "include!(\"other.rs\");",
        "fn f() { vec!(assert_eq!(1, 1)); }",
        "fn f() { use foreign::*; info!(\"x\"); }",
        "use compat as tracing;",
        "mod json {}",
        "mod serde_json {}\nuse other::anyhow;",
        "proptest! { fn p(x in 0..1) { assert_eq!(x, x); } }",
    ] {
        let source = format!("{source}\n#[test]\nfn t() {{ assert_eq!(1, 1); assert!(true); }}\n");
        let scan = |each_name: bool| {
            SCAN_EACH_NAME.with(|flag| flag.set(each_name));
            let before = BINDING_SITE_SCANS.with(Cell::get);
            let sites = trusted_macro_binding_site_sets(
                &source,
                &BTreeSet::new(),
                &NAMES,
                &NAMES,
                &|_, _| false,
                &|_| false,
            );
            SCAN_EACH_NAME.with(|flag| flag.set(false));
            (sites, BINDING_SITE_SCANS.with(Cell::get) - before)
        };
        let ((union, answered), scans) = scan(false);
        let ((union_again, scanned), scans_each) = scan(true);
        assert_eq!(union, union_again);
        let needed = NAMES
            .into_iter()
            .filter(|name| macro_binding_scan_needed(&source, &[name]))
            .collect::<Vec<_>>();
        // Control: the switch reads the file again for each name.
        assert_eq!(scans_each, 1 + needed.len(), "{source}");
        assert_eq!(answered, scanned, "{source}");
        let interact = scans > 1;
        if interact {
            let picked = needed
                .iter()
                .flat_map(|name| union.iter().filter(move |(found, _)| found == name))
                .cloned()
                .collect::<Vec<_>>();
            differing += usize::from(scanned != picked);
        }
        interacting += usize::from(interact);
        alone += usize::from(!interact);
        with_sites += usize::from(!interact && !union.is_empty());
    }
    assert!(alone >= 20 && with_sites >= 12, "{alone} {with_sites}");
    // Control: the interacting files are why the flag exists.
    assert!(
        interacting >= 3 && differing > 0,
        "{interacting} {differing}"
    );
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
