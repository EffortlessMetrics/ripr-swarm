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
}

#[cfg(test)]
mod extern_crate_scan_tests {
use super::*;

fn walks() -> usize {
    EXTERN_CRATE_WALKS.with(std::cell::Cell::get)
}

fn memo_is_live() -> bool {
    EXTERN_CRATE_ANSWERS.with(|answers| answers.borrow().is_some())
}

/// Every module scope of `source`: the file and each inline module's
/// item list, the nodes the attribute checks pass as `module`.
fn module_scopes(source: &str) -> Result<Vec<SyntaxNode>, String> {
    let parse = parse_clean_source_file(source).ok_or("fixture must parse cleanly")?;
    let root = parse.tree().syntax().clone();
    Ok(std::iter::once(root.clone())
        .chain(
            root.descendants()
                .filter_map(ast::Module::cast)
                .filter_map(|module| module.item_list())
                .map(|list| list.syntax().clone()),
        )
        .collect())
}

/// #13703: one scan walks a module once per crate asked, however many
/// async tests it holds, and the scan's results match a scan that walks
/// the module for every ask.
#[test]
fn one_scan_walks_a_module_once_per_crate_not_once_per_test() {
    let mut source = String::new();
    for n in 0..40 {
        source.push_str(&format!(
            "#[tokio::test]\nasync fn t{n}() {{ assert_eq!(1, 1); }}\n"
        ));
    }
    let before = walks();
    let scanned = owner_pin_assertions(&source, &["assert_eq"]);
    let scan_walks = walks() - before;
    assert!(scanned.parsed);
    assert!(
        (1..=4).contains(&scan_walks),
        "{scan_walks} module walks for 40 async tests in one module"
    );
    assert!(!memo_is_live(), "the memo ends with its scan");
    assert_eq!(scanned.functions.len(), 40);
    assert!(
        scanned
            .functions
            .values()
            .all(|function| function.refusal.is_none()),
        "premise: tokio is the crate here, so every async test is read"
    );

    // The same tests under a module named `tokio`: the answer flips, so
    // the memo is not what admits them.
    let shadowed = format!("mod tokio {{}}\n{source}");
    let refused = owner_pin_assertions(&shadowed, &["assert_eq"]);
    assert!(refused.parsed);
    assert!(
        refused
            .functions
            .values()
            .all(|function| function.refusal.is_some()),
        "a local `tokio` module refuses every async test"
    );
}

/// Inside a scan the memoized answer equals a fresh walk for every
/// module scope and trusted crate, including a nested module whose
/// `use super::*;` defers to its parent, and repeated asks do not walk.
#[test]
fn memoized_answers_equal_fresh_walks() -> Result<(), String> {
    let sources = [
        "#[tokio::test]\nasync fn a() {}\nmod inner {\n    use super::*;\n    #[tokio::test]\n    async fn b() {}\n}\n",
        "mod tokio {}\nmod inner {\n    use super::*;\n    #[tokio::test]\n    async fn b() {}\n}\n",
        "use other as serial_test;\nmod inner {\n    use other::*;\n    #[test]\n    fn c() {}\n}\n",
        "extern crate real as rstest;\nmod same {\n    #[test]\n    fn d() {}\n}\nmod twin {\n    #[test]\n    fn d() {}\n}\n",
    ];
    let mut answers = BTreeSet::new();
    for source in sources {
        let scopes = module_scopes(source)?;
        assert!(scopes.len() >= 2, "premise: nested scopes in {source}");
        let fresh: Vec<bool> = scopes
            .iter()
            .flat_map(|scope| {
                TRUSTED_ATTRIBUTE_CRATES
                    .iter()
                    .map(|krate| extern_crate_path_holds_uncached(scope, krate))
            })
            .collect();
        assert!(!memo_is_live(), "no memo outside a scan");
        let scan = ExternCrateScan::enter();
        let nested = ExternCrateScan::enter();
        for _ in 0..2 {
            let memoized: Vec<bool> = scopes
                .iter()
                .flat_map(|scope| {
                    TRUSTED_ATTRIBUTE_CRATES
                        .iter()
                        .map(|krate| extern_crate_path_holds(scope, krate))
                })
                .collect();
            assert_eq!(memoized, fresh, "{source}");
        }
        let before = walks();
        for scope in &scopes {
            for krate in TRUSTED_ATTRIBUTE_CRATES {
                extern_crate_path_holds(scope, krate);
            }
        }
        assert_eq!(walks(), before, "a known answer is not walked again");
        drop(nested);
        assert!(memo_is_live(), "an inner guard leaves the outer memo");
        drop(scan);
        assert!(!memo_is_live());
        answers.extend(fresh);
    }
    assert_eq!(
        answers,
        BTreeSet::from([false, true]),
        "premise: the fixtures hold and refuse"
    );
    Ok(())
}
