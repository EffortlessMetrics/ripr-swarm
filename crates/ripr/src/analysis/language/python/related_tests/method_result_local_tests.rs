#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #17650: a local bound once to the owner method's result on a receiver
//! bound to the owner class is the method's output.
use super::super::owners_tests::{extract_owners, extract_tests};
use super::owner_method_result_locals;
use std::path::Path;

const OWNER: &str = "class View:\n    max_age = 30\n\n    def patch_cache_headers(self, response):\n        response[\"Cache-Control\"] = \"no-store\"\n        return response\n";

fn result_locals(test_body: &str) -> Result<Vec<String>, String> {
    let owners = extract_owners(Path::new("app/cache.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "View.patch_cache_headers")
        .ok_or("expected the patch_cache_headers owner")?;
    let source = format!(
        "from app.cache import View\n\n\nclass Other:\n    def patch_cache_headers(self, r):\n        return r\n\n\ndef test_headers(view):\n{test_body}"
    );
    let tests = extract_tests(Path::new("tests/test_cache.py"), &source);
    let test = tests
        .iter()
        .find(|test| test.name == "test_headers")
        .ok_or("expected the test")?;
    Ok(owner_method_result_locals(
        test,
        owner,
        "View",
        "patch_cache_headers",
    ))
}

#[test]
fn a_result_bound_from_a_bound_receiver_is_the_methods_output() -> Result<(), String> {
    let inline = "    response = View().patch_cache_headers({})\n    assert response[\"Cache-Control\"] == \"no-store\"\n";
    assert_eq!(result_locals(inline)?, vec!["response".to_string()]);
    let local = "    v = View()\n    response = v.patch_cache_headers({})\n    assert response[\"Cache-Control\"] == \"no-store\"\n";
    assert_eq!(result_locals(local)?, vec!["response".to_string()]);
    Ok(())
}

#[test]
fn a_result_from_another_receiver_or_a_partial_value_is_not() -> Result<(), String> {
    for body in [
        // Another class's method of the same name.
        "    response = Other().patch_cache_headers({})\n    assert response[\"Cache-Control\"] == \"no-store\"\n",
        // An unresolved fixture receiver.
        "    response = view.patch_cache_headers({})\n    assert response[\"Cache-Control\"] == \"no-store\"\n",
        // Not the whole value.
        "    response = View().patch_cache_headers({}) or {}\n    assert response[\"Cache-Control\"] == \"no-store\"\n",
        // Assigned twice.
        "    response = View().patch_cache_headers({})\n    response = {}\n    assert response == {}\n",
    ] {
        assert!(result_locals(body)?.is_empty(), "{body}");
    }
    Ok(())
}
