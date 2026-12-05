use super::*;

fn has_foreign_glob(source: &str) -> bool {
    trusted_macro_binding_sites(
        source,
        &BTreeSet::new(),
        // `vec`, not `assert_eq`: #16060 keeps a core prelude macro out
        // of the foreign-glob sites, because a glob cannot rebind one.
        // A probe on `assert_eq` could never observe the site this test
        // is about.
        &["vec"],
        &|_, _| false,
        &|_| false,
    )
    .iter()
    .any(|(_, site)| matches!(site.kind, MacroBindingKind::ForeignGlob(_)))
}

/// A root glob of a module this file declares is not a foreign glob:
/// the sibling-module proof (#14031, RIPR-SPEC-0369) covers an out-of-line
/// module, and the inline proof covers an inline module whose body cannot
/// bind the root's tests. Every other shape keeps its foreign-glob site.
#[test]
fn only_a_proven_root_glob_site_is_removed() {
    let safe = "mod unrelated { pub const OTHER:i32=1; }\nuse unrelated::*;\n#[test] fn checks() { assert_eq!(1,1); }\n";
    assert!(!has_foreign_glob(safe));
    // The out-of-line sibling module is the file's own module: the glob
    // reads that module's items, which the workspace scan reports at
    // their own file.
    assert!(
        !has_foreign_glob("mod unrelated; use unrelated::*;"),
        "a root glob of a module the file declares is not foreign"
    );
    for source in [
        "mod unrelated { pub use external::assert_eq; } use unrelated::*;",
        "mod unrelated { mod nested { pub use external::assert_eq; } } use unrelated::*;",
        "mod unrelated { macro_rules! assert_eq { ($($t:tt)*) => {} } } use unrelated::*;",
        "mod unrelated { generated::items!(); } use unrelated::*;",
        "#[cfg(any())] mod unrelated { pub const OTHER:i32=1; } use unrelated::*;",
        "mod unrelated { mod nested; } use unrelated::*;",
        "mod unrelated { pub const OTHER:i32=1; } use unrelated::*; use foreign::*;",
        "mod unrelated { pub const OTHER:i32=1; } use unrelated::*; macro_rules! assert_eq { ($($t:tt)*) => {} }",
        "mod unrelated { pub const OTHER:i32=1; } use unrelated::*; use foreign as unrelated;",
        "mod unrelated { pub const OTHER:i32=1; } use {unrelated::*, foreign as unrelated};",
        "mod unrelated { pub const OTHER:i32=1; } use unrelated::{self, *};",
        "mod unrelated { pub const OTHER:i32=1; } fn unrelated() {} use unrelated::*;",
        "mod unrelated { pub const OTHER:i32=1; } type unrelated = (); use unrelated::*;",
        "mod unrelated { pub const OTHER:i32=1; } mod unrelated {} use unrelated::*;",
        "#[macro_use] extern crate foreign; mod unrelated { pub const OTHER:i32=1; } use unrelated::*;",
        "mod unrelated { pub const OTHER:i32=1; } use ::unrelated::*;",
    ] {
        assert!(has_foreign_glob(source), "{source}");
    }
    let macro_2 = "mod unrelated { macro assert_eq($($t:tt)*) {} } use unrelated::*;";
    assert!(
        !trusted_macro_binding_sites(
            macro_2,
            &BTreeSet::new(),
            &["assert_eq"],
            &|_, _| false,
            &|_| false
        )
        .is_empty()
    );
    let mixed = "mod unrelated { pub const OTHER:i32=1; } use unrelated::*; use foreign::*;";
    let sites = trusted_macro_binding_sites(
        mixed,
        &BTreeSet::new(),
        // `vec` again: the case counts the surviving foreign glob, and a
        // core prelude macro never carries one (#16060).
        &["vec"],
        &|_, _| false,
        &|_| false,
    );
    let globs = sites
        .iter()
        .filter_map(|(_, site)| match &site.kind {
            MacroBindingKind::ForeignGlob(path) => Some(path.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(globs.len(), 1, "{globs:?}");
    assert!(globs[0].contains("foreign"), "{globs:?}");
}

#[test]
fn many_distinct_inline_globs_are_scanned_with_one_file_inventory() {
    for count in [1, 100, 1000] {
        let mut source = String::new();
        for n in 0..count {
            source.push_str(&format!(
                "mod local{n} {{ pub const VALUE:i32={n}; }}\nuse local{n}::*;\n"
            ));
        }
        source.push_str("#[test] fn checks() { assert_eq!(1,1); }\n");
        ROOT_INLINE_GLOB_INDEX_COUNT.with(|counter| counter.set(0));
        let start = std::time::Instant::now();
        let sites = trusted_macro_binding_sites(
            &source,
            &BTreeSet::new(),
            &["assert_eq"],
            &|_, _| false,
            &|_| false,
        );
        let elapsed = start.elapsed();
        assert!(
            sites.is_empty(),
            "{count} inline globs left sites: {sites:?}"
        );
        assert_eq!(
            ROOT_INLINE_GLOB_INDEX_COUNT.with(|counter| counter.get()),
            1
        );
        eprintln!(
            "inline-glob-inventory: globs={count} bytes={} elapsed_us={}",
            source.len(),
            elapsed.as_micros()
        );
    }
}
