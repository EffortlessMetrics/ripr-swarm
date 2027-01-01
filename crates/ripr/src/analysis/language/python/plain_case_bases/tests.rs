use super::super::module_parse::uncached_module_parses;
use super::super::owners_tests::extract_tests;
use super::*;

const PLAIN: &str = "class TestCase:\n    def check(self, value):\n        assert value\n";

fn case(class: &str) -> String {
    format!(
        "from support import TestCase\n\nclass {class}(TestCase):\n    def test_price(self):\n        self.assertEqual(price(2), 6)\n"
    )
}

/// How many tests are left, and how many modules the pass parsed.
fn drop_from(class: &str, extra: &str) -> Result<(usize, usize), String> {
    let path = PathBuf::from("tests/test_price.py");
    let source = case(class);
    let mut tests = extract_tests(&path, &source);
    if tests.len() != 1 {
        return Err(format!("expected one collected test, got {}", tests.len()));
    }
    let sources = HashMap::from([
        (path, source),
        (PathBuf::from("support.py"), PLAIN.to_string()),
        (PathBuf::from("extra.py"), extra.to_string()),
    ]);
    // Parses are counted and kept per thread, so ask on one fresh thread.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .map_err(|err| err.to_string())?;
    Ok(pool.install(|| {
        let before = uncached_module_parses();
        drop_tests_of_plain_case_base_classes(&mut tests, &sources, Path::new("no-such-root"));
        (tests.len(), uncached_module_parses() - before)
    }))
}

#[test]
fn a_pass_that_can_drop_nothing_parses_nothing() -> Result<(), String> {
    // The control: the class is dropped, from one parse of each module.
    assert_eq!(drop_from("Prices", "")?, (0, 2));
    // Some file may run every subclass, so the answer is already known.
    assert_eq!(drop_from("Prices", "TestCase.__subclasses__()\n")?, (1, 0));
    // pytest collects a `Test*` class whatever its base is.
    assert_eq!(drop_from("TestPrices", "")?, (1, 0));
    Ok(())
}
