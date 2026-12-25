#![cfg(not(ripr_lib_test_skip = "analysis::language::read_order"))]
use super::nearest_to_change_first;
use std::path::{Path, PathBuf};

fn ordered(files: &[&str], changed: &[&str]) -> Vec<String> {
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    let changed: Vec<&Path> = changed.iter().map(Path::new).collect();
    nearest_to_change_first(&files, &changed)
        .iter()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect()
}

#[test]
fn the_changed_file_then_its_tests_then_its_neighbours() {
    assert_eq!(
        ordered(
            &[
                "apps/web/a.ts",
                "packages/cart/src/index.ts",
                "packages/cart/src/price/round.ts",
                "packages/cart/src/price/total.ts",
                "tests/total.api.test.ts",
                "tests/unrelated.test.ts",
            ],
            &["packages/cart/src/price/total.ts"],
        ),
        [
            "packages/cart/src/price/total.ts",
            "tests/total.api.test.ts",
            "packages/cart/src/price/round.ts",
            "packages/cart/src/index.ts",
            "apps/web/a.ts",
            "tests/unrelated.test.ts",
        ]
    );
}

#[test]
fn each_test_naming_convention_is_read_before_other_files() {
    for test in [
        "z/price.test.ts",
        "z/price.spec.tsx",
        "z/__tests__/price.ts",
        "z/test_price.py",
        "z/price_test.py",
    ] {
        assert_eq!(
            ordered(&["src/other.ts", test], &["src/price.ts"]),
            [test, "src/other.ts"],
            "{test}"
        );
    }
    // A file that only shares the name is no test of the changed module.
    assert_eq!(
        ordered(&["src/other.ts", "z/price.ts"], &["src/price.ts"]),
        ["src/other.ts", "z/price.ts"]
    );
}

#[test]
fn files_equally_far_from_the_change_keep_their_order() {
    assert_eq!(
        ordered(&["b/x.ts", "a/x.ts", "c/x.ts"], &["src/price.ts"]),
        ["b/x.ts", "a/x.ts", "c/x.ts"]
    );
}

#[test]
fn a_conftest_that_applies_is_read_right_after_the_tests_it_configures() {
    assert_eq!(
        ordered(
            &[
                "conftest.py",
                "docs/conftest.py",
                "shop/zbig.py",
                "tests/conftest.py",
                "tests/test_discount.py",
            ],
            &["shop/discount.py"],
        ),
        [
            "tests/test_discount.py",
            "conftest.py",
            "tests/conftest.py",
            "shop/zbig.py",
            "docs/conftest.py",
        ]
    );
}
