use super::super::fact_prefetch::with_workers;
use super::super::paths::normalized_path;
use super::super::setup_file_mocks::{join_normalized, module_file_candidates, parent_dir};
use super::super::tests_extract::extract_tests;
use super::super::types::TypeScriptTest;
use super::{ModuleFacts, apply_loaded_module_prototype_writes};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

fn module_facts(file: &str, source: &str) -> ModuleFacts {
    super::module_facts(file, source).unwrap_or_default()
}

fn writes(source: &str) -> Vec<String> {
    module_facts("src/plugin.ts", source)
        .prototype_writes
        .into_iter()
        .collect()
}

#[test]
fn writes_are_counted_on_imported_prototypes_only() {
    assert_eq!(
        writes("import { Cart } from './cart';\nCart.prototype.first = () => 1;\n"),
        ["first"]
    );
    assert_eq!(
        writes("const lib = require('./lib');\nlib.Cart.prototype['total'] = () => 1;\n"),
        ["total"]
    );
    // A `require` binding declared inside a function is imported too.
    assert_eq!(
        writes(
            "function install() {\n  const { Cart } = require('./cart');\n  Cart.prototype.first = () => 1;\n}\ninstall();\n"
        ),
        ["first"]
    );
    assert_eq!(
        writes(
            "function install() {\n  const Cart = require('./cart').Cart;\n  Cart.prototype.last = () => 1;\n}\n"
        ),
        ["last"]
    );
    // The write may come before the declaration in source order.
    assert_eq!(
        writes(
            "function patch() {\n  Cart.prototype.first = () => 1;\n}\nfunction install() {\n  var { Cart } = require('./cart');\n  patch();\n}\n"
        ),
        ["first"]
    );
    assert_eq!(
        writes(
            "function install() {\n  Cart.prototype.last = () => 1;\n  var Cart = require('./cart').Cart;\n}\n"
        ),
        ["last"]
    );
    // A constructor the file declares is the owner-side rule's subject.
    assert!(
        writes("import './cart';\nfunction Cart() {}\nCart.prototype.first = () => 1;\n")
            .is_empty()
    );
    // A read, a static member and a computed key name no prototype member.
    assert!(
        writes(
            "import { Cart } from './cart';\nconst f = Cart.prototype.first;\nCart.first = f;\nCart.prototype[f.name] = f;\n"
        )
        .is_empty()
    );
}

fn static_writes(source: &str) -> Vec<String> {
    module_facts("src/plugin.ts", source)
        .static_writes
        .into_iter()
        .map(|write| format!("{}.{}", write.holder, write.member))
        .collect()
}

#[test]
fn a_static_write_keeps_the_exported_name_it_was_made_on() {
    let cases = [
        (
            "import { Cart as C } from './cart';\nC.total = () => 1;\n",
            "Cart.total",
        ),
        (
            "import * as lib from './lib';\n(lib.Cart as any).total = () => 1;\n",
            "Cart.total",
        ),
        (
            "import Cart from './cart';\nCart['total'] = () => 1;\n",
            "*Cart.total",
        ),
        (
            "const C = require('./cart').Cart;\nObject.assign(C, { total: () => 1 });\n",
            "Cart.total",
        ),
        (
            "async function f() {\n  const { Cart: C } = await import('./cart');\n  Reflect.set(C, 'total', () => 1);\n}\n",
            "Cart.total",
        ),
        (
            "import { Cart } from './cart';\nvi.spyOn(Cart, 'total').mockReturnValue(1);\n",
            "Cart.total",
        ),
        (
            "async function f() {\n  (await import('./cart')).Cart.total = () => 1;\n}\n",
            "Cart.total",
        ),
        (
            "import { Cart } from './cart';\nObject.defineProperties(Cart, { total: { value: 1 } });\n",
            "Cart.total",
        ),
        (
            "import { Cart } from './cart';\nReflect.set(Cart, `total`, () => 1);\n",
            "Cart.total",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(static_writes(source), [expected], "{source}");
        assert!(writes(source).is_empty(), "{source}");
    }
    // A read, a local object and a computed key replace nothing named here.
    assert!(
        static_writes(
            "import { Cart } from './cart';\nconst local = { total: 1 };\nlocal.total = Cart.total;\nCart[local.total] = 1;\nObject.assign({}, Cart);\n'a'.replace(Cart, 'total');\n"
        )
        .is_empty()
    );
}

#[test]
fn loads_keep_relative_literal_specifiers_at_any_depth() {
    let facts = module_facts(
        "tests/a.test.ts",
        "import a from './a';\nimport type { T } from './types';\nimport 'vitest';\nexport * from '../b';\nfunction f(name: string) {\n  require('./c');\n  require(name);\n  return import('./d');\n}\n",
    );
    assert_eq!(facts.loads, ["./a", "../b", "./c", "./d"]);
}

/// The definition the shared search must keep: one test file at a time, every
/// visited file read, and each load resolved where it is met.
fn writes_loaded_by(sources: &HashMap<PathBuf, String>, test_file: &str) -> BTreeSet<String> {
    let by_path: HashMap<String, &String> = sources
        .iter()
        .map(|(path, source)| (normalized_path(path), source))
        .collect();
    let mut written = BTreeSet::new();
    let mut seen = BTreeSet::from([test_file.to_string()]);
    let mut frontier = vec![test_file.to_string()];
    for hop in 0..=super::MAX_LOAD_HOPS {
        let mut next = Vec::new();
        for file in frontier {
            let found = by_path
                .get(&file)
                .map(|source| module_facts(&file, source))
                .unwrap_or_default();
            if hop > 0 {
                written.extend(found.prototype_writes);
            }
            if hop == super::MAX_LOAD_HOPS {
                continue;
            }
            for specifier in &found.loads {
                if seen.len() >= super::MAX_LOADED_FILES {
                    break;
                }
                let loaded = join_normalized(parent_dir(&file), specifier).and_then(|path| {
                    module_file_candidates(&path)
                        .into_iter()
                        .find(|candidate| by_path.contains_key(candidate))
                });
                if let Some(loaded) = loaded
                    && seen.insert(loaded.clone())
                {
                    next.push(loaded);
                }
            }
        }
        frontier = next;
    }
    written
}

fn patch(member: &str) -> String {
    format!("import {{ Cart }} from './cart';\nCart.prototype.{member} = () => 1;\n")
}

/// A workspace whose test files meet each bound of the search.
fn workspace() -> HashMap<PathBuf, String> {
    let mut files: Vec<(String, String)> = vec![
        ("src/cart.ts".into(), "export class Cart {}\n".into()),
        ("src/near.ts".into(), patch("near")),
        // `index` resolution, a cycle back to the chain, and a missing load.
        (
            "src/dir/index.ts".into(),
            "import '../chain1';\nimport './absent';\nexport * from '../near';\n".into(),
        ),
        ("src/fourth.ts".into(), patch("fourth")),
        ("src/fifth.ts".into(), patch("fifth")),
        // Reached on the last hop, and named only through an escape.
        (
            "src/escaped.ts".into(),
            "import { Cart } from './cart';\nCart.\\u0070rototype.escaped = () => 1;\n".into(),
        ),
        ("src/late.ts".into(), patch("late")),
        ("src/early.ts".into(), patch("early")),
        ("src/unloaded.ts".into(), patch("unloaded")),
    ];
    // near is 1 hop away, fourth and escaped are 4, fifth is 5.
    for (from, to) in [
        ("chain1", "import './chain2';\nimport './dir';\n"),
        ("chain2", "import './chain3';\n"),
        (
            "chain3",
            "import './fourth';\nimport './escaped';\nimport './chain4';\n",
        ),
        ("chain4", "import './fifth';\n"),
    ] {
        files.push((format!("src/{from}.ts"), to.to_string()));
    }
    // More loads than one search follows: `late` is past the file bound.
    let mut wide = String::from("import './early';\n");
    for index in 0..super::MAX_LOADED_FILES {
        files.push((
            format!("src/wide{index}.ts"),
            "export const n = 1;\n".into(),
        ));
        wide.push_str(&format!("import './wide{index}';\n"));
    }
    wide.push_str("import './late';\n");
    files.push(("src/wide.ts".into(), wide));
    for (name, load) in [
        ("near", "../src/near"),
        ("chain", "../src/chain1"),
        ("wide", "../src/wide"),
        ("dir", "../src/dir"),
        ("none", "../src/cart"),
    ] {
        files.push((
            format!("test/{name}.test.ts"),
            format!(
                "import '{load}';\nCart.prototype.own = () => 2;\ntest('a', () => {{ expect(1).toBe(1); }});\ntest('b', () => {{ expect(2).toBe(2); }});\n"
            ),
        ));
    }
    files
        .into_iter()
        .map(|(path, source)| (PathBuf::from(path), source))
        .collect()
}

fn replacements_by_file(
    sources: &HashMap<PathBuf, String>,
    tests: &[TypeScriptTest],
    workers: usize,
) -> Vec<(String, Vec<String>)> {
    let mut tests = tests.to_vec();
    with_workers(workers, || {
        apply_loaded_module_prototype_writes(
            Path::new("no-such-folder"),
            &[],
            sources,
            &[],
            &[],
            &mut tests,
        );
    });
    tests
        .iter()
        .map(|test| {
            (
                normalized_path(&test.file),
                test.member_replacements_in_file.to_vec(),
            )
        })
        .collect()
}

#[test]
fn the_shared_search_adds_what_a_search_per_test_file_adds() -> Result<(), String> {
    let sources = workspace();
    let mut tests = Vec::new();
    for name in ["near", "chain", "wide", "dir", "none"] {
        let path = format!("test/{name}.test.ts");
        let source = sources
            .get(Path::new(&path))
            .ok_or_else(|| format!("no source for {path}"))?;
        let found = extract_tests(Path::new(&path), source);
        if found.len() != 2 {
            return Err(format!("{path}: {} tests", found.len()));
        }
        tests.extend(found);
    }
    // A test file the snapshot does not hold loads nothing.
    tests.extend(extract_tests(
        Path::new("test/unread.test.ts"),
        "import '../src/near';\ntest('a', () => { expect(1).toBe(1); });\n",
    ));
    let expected: Vec<(String, Vec<String>)> = tests
        .iter()
        .map(|test| {
            let file = normalized_path(&test.file);
            let mut names = test.member_replacements_in_file.to_vec();
            for name in writes_loaded_by(&sources, &file) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            (file, names)
        })
        .collect();
    // The bounds the search must keep are really met by this workspace.
    let added = |file: &str| {
        writes_loaded_by(&sources, file)
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert_eq!(added("test/near.test.ts"), ["near"]);
    assert_eq!(added("test/chain.test.ts"), ["escaped", "fourth", "near"]);
    assert_eq!(added("test/wide.test.ts"), ["early"]);
    assert!(added("test/none.test.ts").is_empty());

    assert_eq!(replacements_by_file(&sources, &tests, 1), expected);
    assert_eq!(replacements_by_file(&sources, &tests, 4), expected);
    Ok(())
}
