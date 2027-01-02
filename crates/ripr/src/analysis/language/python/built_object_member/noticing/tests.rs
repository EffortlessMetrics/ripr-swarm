#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::callers_of;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

#[test]
fn only_product_callers_can_keep_credit_for_a_built_object() -> Result<(), String> {
    let owners = extract_owners(Path::new("users.py"), "def build():\n    return User()\n");
    let build = owners
        .iter()
        .find(|owner| owner.name == "build")
        .ok_or("missing build owner")?;
    let helper = "from users import build\n\ndef row():\n    return build().role\n";
    for (file, expected) in [("rows.py", true), ("test_rows.py", false)] {
        let callers = extract_owners(Path::new(file), helper);
        assert!(callers.iter().any(|owner| owner.name == "row"), "{file}");
        assert_eq!(
            callers_of(build, &callers).contains("row"),
            expected,
            "{file}"
        );
    }
    Ok(())
}
