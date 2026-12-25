#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;

const FILTERS: &str = "from django import template\nimport datetime\n\nregister = template.Library()\n\n\n@register.filter\ndef dayssince(delta):\n    return delta.days\n";

fn owner() -> PythonOwner {
    let mut owner =
        super::super::static_limits::tests::owner_with(&["register.filter"], Vec::new());
    owner.name = "dayssince".to_string();
    owner.qualified_name = "dayssince".to_string();
    owner
}

fn registration(decorator: &str, source: &str) -> bool {
    is_template_registration_decorator(decorator, &owner(), source)
}

#[test]
fn every_identity_method_on_a_template_library_is_transparent() {
    for method in IDENTITY_METHODS {
        let decorator = format!("register.{method}");
        let called = FILTERS.replace("@register.filter\n", &format!("@{decorator}(\"x\")\n"));
        assert!(registration(&decorator, &called), "{decorator}(...)");
        if method != "inclusion_tag" {
            let bare = FILTERS.replace("@register.filter\n", &format!("@{decorator}\n"));
            assert!(registration(&decorator, &bare), "{decorator}");
        }
    }
}

#[test]
fn bare_inclusion_tag_stays_limited() {
    // Bare `@register.inclusion_tag` passes the function as the template
    // name, so the owner's name binds Django's inner decorator, which never
    // runs the body (review of #18590).
    let bare = FILTERS.replace("@register.filter\n", "@register.inclusion_tag\n");
    assert!(!registration("register.inclusion_tag", &bare));
}

#[test]
fn call_with_a_non_literal_argument_stays_limited() {
    // `@register.filter(replace)` returns `replace`, so the owner's name binds
    // `replace(owner)` and a direct call may never run the body.
    for (decorator, call) in [
        ("register.filter", "@register.filter(replace)"),
        ("register.tag", "@register.tag(replace)"),
        ("register.simple_tag", "@register.simple_tag(replace)"),
        (
            "register.filter",
            "@register.filter(\"x\", filter_func=replace)",
        ),
        ("register.filter", "@register.filter(**options)"),
    ] {
        let source = FILTERS.replace("@register.filter\n", &format!("{call}\n"));
        assert!(!registration(decorator, &source), "{call}");
    }
    let flags = FILTERS.replace("@register.filter\n", "@register.filter(is_safe=True)\n");
    assert!(registration("register.filter", &flags));
}

#[test]
fn decorator_must_be_on_the_owner_itself() {
    // The method name alone does not count: the owner's own `def` must carry
    // the registration, and the owner name must be bound once.
    let other = format!("{FILTERS}\n\n@register.simple_tag\ndef other():\n    return 1\n");
    assert!(!registration("register.simple_tag", &other));
    let rebound = format!("{FILTERS}\n\ndayssince = wrap(dayssince)\n");
    assert!(!registration("register.filter", &rebound));
}

#[test]
fn library_imported_by_name_is_transparent() {
    let source = FILTERS
        .replace(
            "from django import template",
            "from django.template import Library",
        )
        .replace("template.Library()", "Library()");
    assert!(registration("register.filter", &source));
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
