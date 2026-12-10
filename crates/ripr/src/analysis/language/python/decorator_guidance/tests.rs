use super::*;

fn owner(decorators: &[&str], class_path: &str) -> PythonOwner {
    let mut owner = super::super::static_limits::tests::owner_with(decorators, Vec::new());
    owner.class_path = class_path.to_string();
    owner
}

#[test]
fn validator_methods_get_construction_advice() {
    for decorator in [
        "field_validator",
        "pydantic.model_validator",
        "validator",
        "root_validator",
    ] {
        let validator = owner(&["classmethod", decorator], "Food");
        assert_eq!(
            model_validator_class(&validator),
            Some("Food"),
            "{decorator}"
        );
        assert_eq!(
            decorator_guidance(decorator, &validator),
            Some(crate::domain::PYTHON_MODEL_VALIDATOR_LIMIT),
            "{decorator}"
        );
    }
}

#[test]
fn module_level_validator_name_is_not_a_model_validator() {
    let function = owner(&["validator"], "");
    assert_eq!(model_validator_class(&function), None);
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
        "csrf_exempt",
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
