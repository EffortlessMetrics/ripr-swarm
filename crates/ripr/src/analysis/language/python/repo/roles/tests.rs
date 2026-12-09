#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;

fn role(path: &str) -> PythonFileRole {
    classify_python_file_role(Path::new(path))
}

#[test]
fn classifies_plain_source_as_production() {
    assert_eq!(role("app.py"), PythonFileRole::Production);
    assert_eq!(role("src/pkg/core.py"), PythonFileRole::Production);
}

#[test]
fn classifies_physical_tests_by_name_and_directory() {
    assert_eq!(role("test_app.py"), PythonFileRole::PhysicalTest);
    assert_eq!(role("app_test.py"), PythonFileRole::PhysicalTest);
    assert_eq!(role("tests/test_app.py"), PythonFileRole::PhysicalTest);
    assert_eq!(role("tests/helpers.py"), PythonFileRole::PhysicalTest);
    assert_eq!(role("src/pkg/test_core.py"), PythonFileRole::PhysicalTest);
}

#[test]
fn classifies_conftest_as_inline_helper_before_test_directory() {
    assert_eq!(role("conftest.py"), PythonFileRole::InlineHelper);
    // tests/conftest.py is support, not a test case.
    assert_eq!(role("tests/conftest.py"), PythonFileRole::InlineHelper);
}

#[test]
fn classifies_generated_families() {
    assert_eq!(role("gen_pb2.py"), PythonFileRole::Generated);
    assert_eq!(role("gen_pb2_grpc.py"), PythonFileRole::Generated);
    assert_eq!(role("client.generated.py"), PythonFileRole::Generated);
    assert_eq!(role("client_generated.py"), PythonFileRole::Generated);
    assert_eq!(role("generated_client.py"), PythonFileRole::Generated);
    // Near-misses stay production (#3672): no suffix terminates on them
    // and the `generated_` prefix does not apply.
    assert_eq!(role("regenerated_client.py"), PythonFileRole::Production);
    assert_eq!(role("pb2.py"), PythonFileRole::Production);
}

#[test]
fn classifies_environment_cache_and_vendor_roles() {
    assert_eq!(
        role(".venv/lib/pkg.py"),
        PythonFileRole::ExcludedEnvironment
    );
    assert_eq!(role("venv/lib/pkg.py"), PythonFileRole::ExcludedEnvironment);
    assert_eq!(role("env/lib/pkg.py"), PythonFileRole::ExcludedEnvironment);
    assert_eq!(
        role(".tox/py310/lib/pkg.py"),
        PythonFileRole::ExcludedEnvironment
    );
    assert_eq!(
        role("site-packages/pkg.py"),
        PythonFileRole::ExcludedEnvironment
    );
    assert_eq!(
        role("pkg/__pycache__/core.py"),
        PythonFileRole::ExcludedEnvironment
    );
    assert_eq!(
        role(".pytest_cache/data.py"),
        PythonFileRole::ExcludedEnvironment
    );
    assert_eq!(
        role(".mypy_cache/data.py"),
        PythonFileRole::ExcludedEnvironment
    );
    // The vendor family the config authority names; the repo discovery
    // walk does not prune it, so discovered vendor files must land in a
    // typed role.
    assert_eq!(role("vendor/dep.py"), PythonFileRole::ExcludedEnvironment);
}

#[test]
fn excluded_environment_takes_precedence_over_generated() {
    assert_eq!(
        role(".venv/lib/gen_pb2.py"),
        PythonFileRole::ExcludedEnvironment
    );
}

#[test]
fn classifies_unrouted_paths_as_unknown() {
    assert_eq!(role("README.md"), PythonFileRole::Unknown);
    assert_eq!(role("src/app.ts"), PythonFileRole::Unknown);
    assert_eq!(role("src/main.rs"), PythonFileRole::Unknown);
}

#[test]
fn excluded_roles_are_exactly_generated_and_environment() {
    assert!(role_is_excluded_from_analysis(PythonFileRole::Generated));
    assert!(role_is_excluded_from_analysis(
        PythonFileRole::ExcludedEnvironment
    ));
    assert!(!role_is_excluded_from_analysis(PythonFileRole::Production));
    assert!(!role_is_excluded_from_analysis(
        PythonFileRole::PhysicalTest
    ));
    assert!(!role_is_excluded_from_analysis(
        PythonFileRole::InlineHelper
    ));
    assert!(!role_is_excluded_from_analysis(PythonFileRole::Unknown));
}

#[test]
fn role_labels_are_stable() {
    assert_eq!(PythonFileRole::Production.as_str(), "production");
    assert_eq!(PythonFileRole::PhysicalTest.as_str(), "physical_test");
    assert_eq!(PythonFileRole::InlineHelper.as_str(), "inline_helper");
    assert_eq!(PythonFileRole::Generated.as_str(), "generated");
    assert_eq!(
        PythonFileRole::ExcludedEnvironment.as_str(),
        "excluded_environment"
    );
    assert_eq!(PythonFileRole::Unknown.as_str(), "unknown");
}
