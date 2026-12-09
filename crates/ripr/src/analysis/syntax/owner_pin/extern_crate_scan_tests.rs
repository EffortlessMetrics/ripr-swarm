#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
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
