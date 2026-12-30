#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::analysis::language::python::source_facts::parse_module_result;
use rustpython_parser::ast::Mod;
use std::path::Path;

fn owner(decorators: &[&str], class_path: &str) -> PythonOwner {
    let mut owner = super::super::static_limits::tests::owner_with(decorators, Vec::new());
    owner.class_path = class_path.to_string();
    owner
}

/// Runs the marker over `source` for one owner of class `class` decorated
/// with `decorators`, and returns its flag.
fn marked(source: &str, decorators: &[&str], class: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<m>"), source) else {
        return false;
    };
    let mut owners = vec![owner(decorators, class)];
    mark_pydantic_validators(source, &module.body, &mut owners);
    owners[0].pydantic_validator
}

const MODEL: &str = "from pydantic import BaseModel, field_validator\n\n\nclass Food(BaseModel):\n    description: str = \"\"\n\n    @field_validator(\"description\", mode=\"before\")\n    def none_to_empty(cls, v):\n        return \"\" if v is None else v\n";

#[test]
fn pydantic_validator_on_a_model_is_marked() {
    assert!(marked(MODEL, &["field_validator"], "Food"));
    let qualified = "import pydantic\n\n\nclass Food(pydantic.BaseModel):\n    @pydantic.model_validator(mode=\"after\")\n    def check(self):\n        return self\n";
    assert!(marked(qualified, &["pydantic.model_validator"], "Food"));
    let local_base = MODEL.replace(
        "class Food(BaseModel)",
        "class Base(BaseModel):\n    pass\n\n\nclass Food(Base)",
    );
    assert!(marked(&local_base, &["field_validator"], "Food"));
    let v1 = MODEL.replace("from pydantic import", "from pydantic.v1 import");
    assert!(marked(&v1, &["field_validator"], "Food"));
}

#[test]
fn lookalike_validators_are_not_marked() {
    // A local identity decorator spelled like pydantic's runs nothing at
    // construction (review of #18590).
    let local = "def field_validator(f):\n    return f\n\n\nclass Plain:\n    @field_validator\n    def check(self):\n        return 1\n";
    assert!(!marked(local, &["field_validator"], "Plain"));
    let shadowed = format!("{MODEL}\n\ndef field_validator(f):\n    return f\n");
    assert!(!marked(&shadowed, &["field_validator"], "Food"));
    let foreign = MODEL.replace("from pydantic import", "from myvalidators import");
    assert!(!marked(&foreign, &["field_validator"], "Food"));
    let aliased = MODEL.replace("field_validator\n", "field_validator as field_validator\n");
    assert!(!marked(&aliased, &["field_validator"], "Food"));
    assert!(!marked(MODEL, &["foreign.field_validator"], "Food"));
}

#[test]
fn validator_on_a_class_that_is_not_a_model_is_not_marked() {
    let plain = MODEL.replace("class Food(BaseModel)", "class Food(object)");
    assert!(!marked(&plain, &["field_validator"], "Food"));
    let imported_base = MODEL.replace("class Food(BaseModel)", "class Food(SharedBase)");
    assert!(!marked(&imported_base, &["field_validator"], "Food"));
    let nested = owner(&["field_validator"], "Outer.Food");
    assert!(!nested.pydantic_validator);
    assert!(!marked(MODEL, &["field_validator"], "Outer.Food"));
}

#[test]
fn marked_validator_gets_construction_advice() {
    let mut validator = owner(&["classmethod", "field_validator"], "Food");
    validator.pydantic_validator = true;
    assert_eq!(model_validator_class(&validator), Some("Food"));
    assert_eq!(
        decorator_guidance("field_validator", &validator),
        Some(crate::domain::PYTHON_MODEL_VALIDATOR_LIMIT)
    );
}

#[test]
fn unmarked_validator_name_keeps_the_generic_advice() {
    let lookalike = owner(&["field_validator"], "Plain");
    assert_eq!(model_validator_class(&lookalike), None);
    assert_eq!(decorator_guidance("field_validator", &lookalike), None);
    let function = owner(&["validator"], "");
    assert_eq!(decorator_guidance("validator", &function), None);
}

#[test]
fn view_and_permission_decorators_get_request_advice() {
    for decorator in [
        "login_required",
        "admins_only",
        "authorize",
        "require_sudo_mode",
        "auth.permission_required",
        "csrf_protect",
        "superuser_required",
    ] {
        assert_eq!(
            decorator_guidance(decorator, &owner(&[decorator], "")),
            Some(crate::domain::PYTHON_REQUEST_GUARD_LIMIT),
            "{decorator}"
        );
    }
}

#[test]
fn exemption_decorators_get_their_own_request_advice() {
    // An exemption accepts what its check would reject, so the advice must
    // not promise a rejected caller (review of #18590).
    for decorator in [
        "csrf_exempt",
        "login_not_required",
        "auth.login_not_required",
    ] {
        assert_eq!(
            decorator_guidance(decorator, &owner(&[decorator], "")),
            Some(crate::domain::PYTHON_REQUEST_EXEMPTION_LIMIT),
            "{decorator}"
        );
    }
    assert_eq!(
        decorator_guidance("_exempt", &owner(&["_exempt"], "")),
        None
    );
}

#[test]
fn other_decorators_keep_the_generic_advice() {
    for decorator in [
        "retry",
        "register.filter",
        "required",
        "require",
        "_required",
        "only",
    ] {
        assert_eq!(
            decorator_guidance(decorator, &owner(&[decorator], "")),
            None,
            "{decorator}"
        );
    }
}
