use super::*;

const FILTERS: &str = "from django import template\nimport datetime\n\nregister = template.Library()\n\n\n@register.filter\ndef dayssince(delta):\n    return delta.days\n";

fn owner() -> PythonOwner {
    super::super::static_limits::tests::owner_with(&["register.filter"], Vec::new())
}

fn registration(decorator: &str, source: &str) -> bool {
    is_template_registration_decorator(decorator, &owner(), source)
}

#[test]
fn every_identity_method_on_a_template_library_is_transparent() {
    for method in IDENTITY_METHODS {
        let decorator = format!("register.{method}");
        assert!(registration(&decorator, FILTERS), "{decorator}");
    }
}

#[test]
fn library_imported_by_name_is_transparent() {
    let source = FILTERS
        .replace(
            "from django import template",
            "from django.template import Library",
        )
        .replace("template.Library()", "Library()");
    assert!(registration("register.simple_tag", &source));
}

#[test]
fn other_library_methods_and_wrappers_stay_limited() {
    // `stringfilter` and an unknown method may replace the function.
    assert!(!registration("register.stringfilter", FILTERS));
    assert!(!registration("register.filter.extra", FILTERS));
    assert!(!registration("stringfilter", FILTERS));
}

#[test]
fn receiver_not_bound_to_a_django_library_stays_limited() {
    let other_module = FILTERS.replace("from django import template", "from myapp import template");
    assert!(!registration("register.filter", &other_module));
    let aliased = FILTERS.replace(
        "from django import template",
        "from django import template as template",
    );
    assert!(!registration("register.filter", &aliased));
    let other_class = FILTERS.replace("template.Library()", "template.Registry()");
    assert!(!registration("register.filter", &other_class));
    let with_args = FILTERS.replace("template.Library()", "template.Library(strict=True)");
    assert!(!registration("register.filter", &with_args));
    let unbound = FILTERS.replace("register = template.Library()\n", "");
    assert!(!registration("register.filter", &unbound));
}

#[test]
fn rebound_receiver_or_replaced_method_stays_limited() {
    let rebound = format!("{FILTERS}\nregister = Wrapper(register)\n");
    assert!(!registration("register.filter", &rebound));
    let replaced = format!("{FILTERS}\nregister.filter = wrapping_filter\n");
    assert!(!registration("register.filter", &replaced));
    let template_rebound = format!("{FILTERS}\ntemplate = object()\n");
    assert!(!registration("register.filter", &template_rebound));
}

#[test]
fn method_owner_and_unreadable_source_stay_limited() {
    let mut method = owner();
    method.class_path = "Filters".to_string();
    assert!(!is_template_registration_decorator(
        "register.filter",
        &method,
        FILTERS
    ));
    assert!(!registration("register.filter", ""));
    assert!(!registration("register.filter", "def broken(:\n"));
}
