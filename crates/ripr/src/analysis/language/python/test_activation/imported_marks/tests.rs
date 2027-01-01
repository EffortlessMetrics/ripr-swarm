use super::super::super::owners_tests::extract_tests;
use super::super::{activation_control, never_runs};
use super::*;

const SKIP: &str = "import pytest\nneeds = pytest.mark.skip(reason='off')\n";
fn read(header: &str, files: &[(&str, &str)]) -> PythonTest {
    let path = Path::new("tests/test_price.py");
    let source = format!("{header}\ndef test_price():\n    assert price(2) == 6\n");
    let mut sources = HashMap::from([(path.to_owned(), source.clone())]);
    sources.extend(files.iter().map(|(p, s)| (PathBuf::from(p), s.to_string())));
    let mut tests = extract_tests(path, &source);
    apply_imported_marks(&mut tests, &sources);
    assert_eq!(tests.len(), 1);
    tests.remove(0)
}

#[test]
fn a_direct_import_of_a_workspace_skip_leaves_collection_conditional() {
    for (path, module) in [
        ("flags.py", "flags"),
        ("tests/conftest.py", "conftest"),
        ("checks/flags.py", "checks.flags"),
        ("src/flags.py", "flags"),
    ] {
        let test = read(
            &format!("from {module} import needs as required\n@required"),
            &[(path, SKIP)],
        );
        assert!(
            activation_control(&test)
                .is_some_and(|name| name.starts_with("imported pytest.mark.skip from ")),
            "{path}"
        );
        assert_eq!(never_runs(&test), None);
    }
}

#[test]
fn ambiguous_imports_rebinding_and_inactive_marks_keep_credit() {
    let header = "from flags import needs\n@needs";
    for provider in [
        "import pytest\nneeds = pytest.mark.skipif(False, reason='no')\n",
        "import pytest\npytest = other\nneeds = pytest.mark.skip\n",
        "import pytest\nneeds = pytest.mark.slow\n",
        "import pytest\nneeds = pytest.mark.skip\nneeds = pytest.mark.slow\n",
    ] {
        assert_eq!(
            activation_control(&read(header, &[("flags.py", provider)])),
            None
        );
    }
    assert_eq!(
        activation_control(&read(
            header,
            &[("flags.py", SKIP), ("tests/flags.py", SKIP)]
        )),
        None
    );
    assert_eq!(
        activation_control(&read(
            "from flags import needs\nneeds = lambda fn: fn\n@needs",
            &[("flags.py", SKIP)]
        )),
        None
    );
}

#[test]
fn imported_noop_and_forwarding_decorators_have_different_activation() {
    let stub = "def disabled(fn):\n    def replacement():\n        pass\n    return replacement\n";
    let header = "from helpers import disabled as off\n@off";
    let test = read(header, &[("helpers.py", stub)]);
    assert_eq!(
        activation_control(&test),
        Some("imported decorator returning a no-op function from helpers")
    );
    assert_eq!(never_runs(&test), None);
    let live = stub.replace("pass", "return fn()");
    assert_eq!(
        activation_control(&read(header, &[("helpers.py", &live)])),
        None
    );
    let stacked = format!("{header}\n@other");
    assert_eq!(
        activation_control(&read(&stacked, &[("helpers.py", stub)])),
        None
    );
}

#[test]
fn marked_files_are_parsed_once_each_and_off_the_calling_thread() -> Result<(), String> {
    use super::super::super::module_parse::uncached_module_parses;
    // Two providers: a single item never leaves the calling thread.
    let consumer = |name: &str, provider: &str| {
        format!(
            "from {provider} import needs\n\n@needs\ndef test_{name}():\n    assert price(2) == 6\n\n@needs\ndef test_{name}_again():\n    assert price(3) == 9\n"
        )
    };
    let mut sources = HashMap::from([
        (PathBuf::from("flags.py"), SKIP.to_string()),
        (PathBuf::from("marks.py"), format!("{SKIP}# marks\n")),
    ]);
    let mut tests = Vec::new();
    for (name, provider) in [("one", "flags"), ("two", "flags"), ("three", "marks")] {
        let path = PathBuf::from(format!("tests/test_{name}.py"));
        tests.extend(extract_tests(&path, &consumer(name, provider)));
        sources.insert(path, consumer(name, provider));
    }
    let before = uncached_module_parses();
    let mut on_this_thread = tests.clone();
    apply_imported_marks(&mut on_this_thread, &sources);
    assert_eq!(uncached_module_parses(), before);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .map_err(|err| err.to_string())?;
    let parses = pool.install(|| {
        let before = uncached_module_parses();
        apply_imported_marks(&mut tests, &sources);
        uncached_module_parses() - before
    });
    // Three test files and the two modules they import from.
    assert_eq!(parses, 5);
    for test in tests.iter().chain(&on_this_thread) {
        assert!(
            activation_control(test)
                .is_some_and(|name| name.starts_with("imported pytest.mark.skip from ")),
            "{}",
            test.name
        );
    }
    Ok(())
}
