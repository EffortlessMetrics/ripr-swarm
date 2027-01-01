#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::domain::StaticLimitKind;
use std::path::PathBuf;

fn from_functools(name: &str) -> PythonImport {
    PythonImport {
        imported: name.to_string(),
        alias: name.to_string(),
        source_module: "functools".to_string(),
    }
}

fn import_functools() -> PythonImport {
    PythonImport {
        imported: "functools".to_string(),
        alias: "functools".to_string(),
        source_module: String::new(),
    }
}

pub(in crate::analysis::language::python) fn owner_with(
    decorators: &[&str],
    imports: Vec<PythonImport>,
) -> PythonOwner {
    PythonOwner {
        name: "owner".to_string(),
        qualified_name: "owner".to_string(),
        file: PathBuf::from("src/owner.py"),
        start_line: 1,
        end_line: 4,
        owner_kind: None,
        decorators: decorators.iter().map(|name| (*name).to_string()).collect(),
        imports: imports.into(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    }
}

fn decorator_limit(owner: &PythonOwner) -> Option<StaticLimitKind> {
    static_limit_for_change("return amount + 2", owner, &[]).map(|limit| limit.kind)
}

#[test]
fn functools_memoization_decorators_do_not_limit() {
    for name in ["lru_cache", "cache", "cached_property"] {
        let qualified = format!("functools.{name}");
        assert!(
            !is_transparent_owner_decorator(&qualified),
            "qualified `{qualified}` needs owner import context"
        );
        let owner = owner_with(&[name], vec![from_functools(name)]);
        assert!(
            is_transparent_owner_decorator_for_owner(name, &owner),
            "expected bare `{name}` imported from functools to be transparent"
        );
        assert_eq!(
            decorator_limit(&owner),
            None,
            "imported `{name}` must not emit decorator_indirection"
        );
        assert_eq!(
            decorator_limit(&owner_with(&[qualified.as_str()], vec![import_functools()])),
            None,
            "`{qualified}` with `import functools` must not emit decorator_indirection"
        );
        assert_eq!(
            decorator_limit(&owner_with(&[qualified.as_str()], Vec::new())),
            None,
            "`{qualified}` with no competing import is the stdlib spelling"
        );
    }
}

fn from_module(module: &str, name: &str, alias: &str) -> PythonImport {
    PythonImport {
        imported: name.to_string(),
        alias: alias.to_string(),
        source_module: module.to_string(),
    }
}

fn import_module(module: &str, alias: &str) -> PythonImport {
    PythonImport {
        imported: module.to_string(),
        alias: alias.to_string(),
        source_module: String::new(),
    }
}

#[test]
fn typing_marker_decorators_do_not_limit() {
    for (module, name) in [
        ("typing", "final"),
        ("typing", "override"),
        ("typing", "no_type_check"),
        ("typing_extensions", "final"),
        ("typing_extensions", "override"),
    ] {
        let qualified = format!("{module}.{name}");
        assert!(!is_transparent_owner_decorator(name));
        let bare = owner_with(&[name], vec![from_module(module, name, name)]);
        assert_eq!(decorator_limit(&bare), None, "from {module} import {name}");
        let aliased = owner_with(&["mark"], vec![from_module(module, name, "mark")]);
        assert_eq!(decorator_limit(&aliased), None, "aliased {qualified}");
        let qualified_owner =
            owner_with(&[qualified.as_str()], vec![import_module(module, module)]);
        assert_eq!(decorator_limit(&qualified_owner), None, "{qualified}");
        let module_alias = owner_with(
            &[format!("t.{name}").as_str()],
            vec![import_module(module, "t")],
        );
        assert_eq!(decorator_limit(&module_alias), None, "t.{name}");
    }
}

fn parsed_limit(source: &str) -> Result<Option<StaticLimitKind>, String> {
    let owner =
        super::super::owners_tests::extract_owners(std::path::Path::new("src/rates.py"), source)
            .into_iter()
            .find(|owner| owner.name == "rate")
            .ok_or_else(|| "owner `rate` was not extracted".to_string())?;
    Ok(decorator_limit(&owner))
}

#[test]
fn parsed_typing_markers_limit_only_when_called_or_redefined() -> Result<(), String> {
    let limited = Some(StaticLimitKind::DecoratorIndirection);
    for plain in [
        "from typing import final\n\n@final\ndef rate(n):\n    return n + 1\n",
        "import typing\n\n@typing.final\ndef rate(n):\n    return n + 1\n",
        "import typing as t\n\n@t.final\ndef rate(n):\n    return n + 1\n",
        "from typing import final\n\n@final\nclass rate:\n    pass\n",
        "from typing import (\n    final,\n    override,\n)\n\n@final\ndef rate(n):\n    return n + 1\n",
    ] {
        assert_eq!(parsed_limit(plain)?, None, "{plain}");
    }
    for wrapped in [
        // the decorator expression is a call, so its result wraps the owner
        "from typing import final\n\ndef wrapper(fn):\n    return lambda n: 0\n\n@final(wrapper)\ndef rate(n):\n    return n + 1\n",
        // the marker name is redefined after the import
        "from typing import final\n\ndef final(fn):\n    return lambda n: 0\n\n@final\ndef rate(n):\n    return n + 1\n",
        "from typing import final\n\nfinal = make_wrapper()\n\n@final\ndef rate(n):\n    return n + 1\n",
        // the module receiver is rebound after the import
        "import typing\n\ntyping = shim\n\n@typing.final\ndef rate(n):\n    return n + 1\n",
        // conditional, try/except, tuple-target and star-import rebinds
        "from typing import final\nimport os\n\nif os.environ.get(\"X\"):\n    def final(fn):\n        return lambda n: 0\n\n@final\ndef rate(n):\n    return n + 1\n",
        "from typing import final\n\ntry:\n    from helpers import final\nexcept ImportError:\n    pass\n\n@final\ndef rate(n):\n    return n + 1\n",
        "from typing import final\n\nfinal, other = make()\n\n@final\ndef rate(n):\n    return n + 1\n",
        "from typing import final\nfrom helpers import *\n\n@final\ndef rate(n):\n    return n + 1\n",
        // star imports and rebinds hidden behind other statements
        "from typing import final\nimport os; from helpers import *\n\n@final\ndef rate(n):\n    return n + 1\n",
        "from typing import final\ntry:\n    from helpers import *\nexcept ImportError:\n    pass\n\n@final\ndef rate(n):\n    return n + 1\n",
        "from typing import final  # see (legacy\nfinal = wrapper\n# )\n\n@final\ndef rate(n):\n    return n + 1\n",
        "import typing as t\n\nt = shim\n\n@t.final\ndef rate(n):\n    return n + 1\n",
        "from typing import final as f\n\nf = wrapper\n\n@f\ndef rate(n):\n    return n + 1\n",
        "from typing import final\n\nfor final in wrappers:\n    pass\n\n@final\ndef rate(n):\n    return n + 1\n",
        "import typing\n\n@typing.final(wrapper)\ndef rate(n):\n    return n + 1\n",
        // a walrus rebind inside the marker's own decorator line
        "from typing import final\n\ndef w(f):\n    return lambda n: 0\n\n@final(final := w)\ndef other(n):\n    return n\n\n@final\ndef rate(n):\n    return n + 1\n",
        "import typing\n\nshim = None\n\n@typing.final(typing := shim)\ndef other(n):\n    return n\n\n@typing.final\ndef rate(n):\n    return n + 1\n",
        // parentheses inside string literals must not balance the call
        "from typing import final\n\n@final\n@wrap(\"(\")[0] or g(\")\")\ndef rate(n):\n    return n + 1\n",
        "from typing import final\n\n@final\n@wrap(\"(\") if c else g(\")\")\ndef rate(n):\n    return n + 1\n",
        // unreadable decorator shapes the head alone does not reveal
        "from typing import final\n\n@final\n@wrap(x)[0]\ndef rate(n):\n    return n + 1\n",
        "from typing import final\n\n@final\n@wrap(x) if c else y\ndef rate(n):\n    return n + 1\n",
        // a rebind on the line that closes a typing import block
        "from typing import (\n    final,\n); final = wrapper\n\n@final\ndef rate(n):\n    return n + 1\n",
        // a star import split by a backslash continuation
        "from typing import final\nfrom helpers import \\\n    *\n\n@final\ndef rate(n):\n    return n + 1\n",
        "from typing import final\nif c: from helpers import *\n\n@final\ndef rate(n):\n    return n + 1\n",
        // class-scope rebind of the marker
        "from typing import override\n\nclass A(B):\n    def override(fn):\n        return lambda *a: 0\n\n    @override\n    def rate(self, n):\n        return n + 1\n",
        // an unreadable decorator stacked with the marker
        "from typing import final\n\n@final\n@registry[\"x\"]\ndef rate(n):\n    return n + 1\n",
        "from typing import final\n\n@final\n@(lambda f: wrapper)\ndef rate(n):\n    return n + 1\n",
    ] {
        assert_eq!(parsed_limit(wrapped)?, limited, "{wrapped}");
    }
    Ok(())
}

#[test]
fn typing_marker_rebound_or_local_stays_limited() {
    let limited = Some(StaticLimitKind::DecoratorIndirection);
    // local same-name decorator with no typing import
    for name in ["final", "override", "no_type_check"] {
        assert_eq!(decorator_limit(&owner_with(&[name], Vec::new())), limited);
    }
    // bare name also bound from another module
    let competing = owner_with(
        &["final"],
        vec![
            from_module("typing", "final", "final"),
            from_module("helpers", "final", "final"),
        ],
    );
    assert_eq!(decorator_limit(&competing), limited);
    // bare name only from another module
    let other = owner_with(
        &["override"],
        vec![from_module("helpers", "override", "override")],
    );
    assert_eq!(decorator_limit(&other), limited);
    // receiver rebound to a non-typing module
    let rebound = owner_with(&["typing.final"], vec![import_module("wrappers", "typing")]);
    assert_eq!(decorator_limit(&rebound), limited);
    let from_rebound = owner_with(
        &["typing.final"],
        vec![from_module("helpers", "typing", "typing")],
    );
    assert_eq!(decorator_limit(&from_rebound), limited);
    // alias bound to a non-typing module
    let alias = owner_with(&["t.final"], vec![import_module("wrappers", "t")]);
    assert_eq!(decorator_limit(&alias), limited);
    // typing_extensions has no no_type_check marker we trust
    let ext = owner_with(
        &["typing_extensions.no_type_check"],
        vec![import_module("typing_extensions", "typing_extensions")],
    );
    assert_eq!(decorator_limit(&ext), limited);
}

#[test]
fn typing_overload_and_call_reshaping_decorators_stay_limited() {
    let limited = Some(StaticLimitKind::DecoratorIndirection);
    for (module, name) in [
        ("typing", "overload"),
        ("abc", "abstractmethod"),
        ("contextlib", "contextmanager"),
        ("typing", "final_not_real"),
    ] {
        let owner = owner_with(&[name], vec![from_module(module, name, name)]);
        assert_eq!(decorator_limit(&owner), limited, "{module}.{name}");
    }
    // a typing marker stacked with an unresolved decorator stays limited
    let mixed = owner_with(
        &["final", "retry"],
        vec![from_module("typing", "final", "final")],
    );
    assert_eq!(decorator_limit(&mixed), limited);
}

#[test]
fn functools_imported_from_another_module_stays_limited() {
    let owner = owner_with(
        &["functools.lru_cache"],
        vec![PythonImport {
            imported: "functools".to_string(),
            alias: "functools".to_string(),
            source_module: "helpers".to_string(),
        }],
    );
    assert_eq!(
        decorator_limit(&owner),
        Some(StaticLimitKind::DecoratorIndirection)
    );
}

#[test]
fn local_lru_cache_without_functools_import_stays_limited() {
    for name in ["lru_cache", "cache", "cached_property"] {
        let owner = owner_with(&[name], Vec::new());
        assert!(
            !is_transparent_owner_decorator(name),
            "bare `{name}` without import context must stay limited"
        );
        assert_eq!(
            decorator_limit(&owner),
            Some(StaticLimitKind::DecoratorIndirection),
            "local `{name}` must keep decorator_indirection"
        );
        let other_module = owner_with(
            &[name],
            vec![PythonImport {
                imported: name.to_string(),
                alias: name.to_string(),
                source_module: "helpers".to_string(),
            }],
        );
        assert_eq!(
            decorator_limit(&other_module),
            Some(StaticLimitKind::DecoratorIndirection),
            "`{name}` imported from a non-functools module must stay limited"
        );
    }
}

#[test]
fn retry_and_unrelated_decorators_stay_limited_with_functools_present() {
    let functools = vec![from_functools("lru_cache"), import_functools()];
    for decorator in ["retry", "retry.with_backoff", "cache.get", "post", "wraps"] {
        let owner = owner_with(&[decorator], functools.clone());
        assert!(
            !is_transparent_owner_decorator(decorator),
            "expected `{decorator}` to remain a static limit"
        );
        assert_eq!(
            decorator_limit(&owner),
            Some(StaticLimitKind::DecoratorIndirection),
            "`{decorator}` must keep decorator_indirection even when functools is imported"
        );
    }
}

#[test]
fn memoization_plus_retry_still_limits() {
    let owner = owner_with(&["lru_cache", "retry"], vec![from_functools("lru_cache")]);
    assert_eq!(
        decorator_limit(&owner),
        Some(StaticLimitKind::DecoratorIndirection)
    );
}

#[test]
fn aliased_functools_module_memoization_is_transparent() {
    let owner = owner_with(
        &["ft.lru_cache"],
        vec![PythonImport {
            imported: "functools".to_string(),
            alias: "ft".to_string(),
            source_module: String::new(),
        }],
    );
    assert_eq!(decorator_limit(&owner), None);
}

#[test]
fn aliased_from_functools_import_is_transparent() {
    let owner = owner_with(
        &["memoize"],
        vec![PythonImport {
            imported: "lru_cache".to_string(),
            alias: "memoize".to_string(),
            source_module: "functools".to_string(),
        }],
    );
    assert_eq!(decorator_limit(&owner), None);
}

#[test]
fn functools_aliased_from_another_module_stays_limited() {
    let owner = owner_with(
        &["functools.cache"],
        vec![PythonImport {
            imported: "wrappers".to_string(),
            alias: "functools".to_string(),
            source_module: String::new(),
        }],
    );
    assert_eq!(
        decorator_limit(&owner),
        Some(StaticLimitKind::DecoratorIndirection)
    );
}

#[test]
fn competing_bare_cache_import_stays_limited() {
    let owner = owner_with(
        &["cache"],
        vec![
            PythonImport {
                imported: "cache".to_string(),
                alias: "cache".to_string(),
                source_module: "wrappers".to_string(),
            },
            from_functools("cache"),
        ],
    );
    assert_eq!(
        decorator_limit(&owner),
        Some(StaticLimitKind::DecoratorIndirection)
    );
}

#[test]
fn competing_module_alias_stays_limited() {
    let owner = owner_with(
        &["ft.lru_cache"],
        vec![
            PythonImport {
                imported: "wrappers".to_string(),
                alias: "ft".to_string(),
                source_module: String::new(),
            },
            PythonImport {
                imported: "functools".to_string(),
                alias: "ft".to_string(),
                source_module: String::new(),
            },
        ],
    );
    assert_eq!(
        decorator_limit(&owner),
        Some(StaticLimitKind::DecoratorIndirection)
    );
}

/// One-argument `type(x)` reads a class and creates nothing (#18824), so it
/// is not a metaprogramming limit. Every other spelling keeps the limit.
#[test]
fn one_argument_type_call_is_not_metaprogramming() {
    for code in [
        "    return type(x)",
        "    return builtins.type(x)",
        "    return f\"{type(x)}\"",
        "        raise TypeError(f'text must be str, not {type(text).__name__}')",
        "    if type(value) is int:",
        "    return type(items[0]).__name__ == \"Row\"",
        "    return type(lookup(a, b)) == type(other)",
        "    return type(d[\"a,b\"])",
        "    return type (x)",
    ] {
        assert!(!contains_metaprogramming(code), "{code}");
    }
    for code in [
        "    return type(name, bases, ns)",
        "    Model = type(\"Model\", (Base,), {\"id\": 1})",
        "    return type(*args)",
        "    return type()",
        "    return type(self)(value)",
        "    return type(x) (value)",
        "    cls = type(",
        "    return type(name,",
        "    return type(\"unclosed)",
        "    return type(x) is int and type(name, bases, ns)",
        "    return type(x]",
    ] {
        assert!(contains_metaprogramming(code), "{code}");
    }
}

/// Token-shaped detection reads names, not substrings (RIPR-SPEC-0238
/// rule 8): a call named `content_type`, the word `lambda` inside a string
/// and an HTTP client's `.patch` are not metaprogramming, lambda syntax or a
/// mocked module.
#[test]
fn substring_lookalikes_are_not_metaprogramming_lambda_or_mock_patch() {
    for code in ["    return content_type(x)", "    return my_setattr(x)"] {
        assert!(!contains_metaprogramming(code), "{code}");
    }
    // Fail closed where string hiding is unsafe: f-string expressions run.
    for code in [
        "    return f\"{type(name, bases, ns)}\"",
        "    return f\"{setattr(o, n, v)}\"",
        "    return type(name, (Base,), {})",
        "    return builtins.type(name, bases, ns)",
        "    setattr(obj, name, value)",
        "    return cls.__getattr__(name)",
    ] {
        assert!(contains_metaprogramming(code), "{code}");
    }
    for code in [
        "    return \"lambda x\"",
        "    return 'a lambda (x)'",
        "    return lambdas(x)",
        "    return my_lambda + 1",
    ] {
        assert!(!contains_lambda_keyword(code), "{code}");
    }
    for code in [
        "    return lambda x: x",
        "    key = lambda: 0",
        "    return f\"{(lambda x: x)(1)}\"",
        "    \"\"\"; k = lambda x: x",
        "    return sorted(items, key=lambda(x))",
    ] {
        assert!(contains_lambda_keyword(code), "{code}");
    }
    let none: Vec<PythonImport> = Vec::new();
    for body in [
        "    client.patch(\"/x\")\n",
        "    self.client.patch(\"/x\")\n",
        "    response = requests.patch(url)\n",
        "    session.patch(url, json={})\n",
    ] {
        assert!(!body_calls_patch(body, "patch(", &none), "{body}");
    }
    let from_mock = vec![PythonImport {
        imported: "mock".to_string(),
        alias: "m".to_string(),
        source_module: "unittest".to_string(),
    }];
    for (body, imports) in [
        ("    patch(\"os.getcwd\")\n", &none),
        ("    mock.patch(\"os.getcwd\")\n", &none),
        ("    unittest.mock.patch(\"os.getcwd\")\n", &none),
        ("    mocker.patch(\"os.getcwd\")\n", &none),
        ("    m.patch(\"os.getcwd\")\n", &from_mock),
        ("    self.mocker.patch(\"os.getcwd\")\n", &none),
        ("    mock_client.patch(\"/x\")\n", &none),
        // An unrecognized receiver fails closed.
        ("    other_client.patch(\"/x\")\n", &none),
        (
            "    client = mock.Mock()\n    client.patch(\"/x\")\n",
            &none,
        ),
    ] {
        assert!(body_calls_patch(body, "patch(", imports), "{body}");
    }
    assert!(body_calls_patch(
        "    mocker.patch.object(a, \"b\")\n",
        "patch.object(",
        &none
    ));
}

#[test]
fn a_signature_declares_its_parameters_and_the_body_uses_them() {
    let cases = [
        ("def test_x(fee):\n    pass\n", false),
        ("def test_x(\n    fee,\n):\n    pass\n", false),
        (
            "@mark\ndef test_x(\n    fee: dict[str, int] = {'a': 1},\n) -> None:\n    pass\n",
            false,
        ),
        ("async def test_x(\n    fee,\n):\n    pass\n", false),
        (
            "    def test_x(\n        self,\n        fee,\n    ):\n        pass\n",
            false,
        ),
        ("def test_x(\n    fee,  # ):\n):\n    pass\n", false),
        ("def test_x(\n    fee,\n):\n    assert fee\n", true),
        ("def test_x(fee): assert fee\n", true),
        ("def test_x(\n    fee,\n): return fee\n", true),
        // A triple-quoted default the colon scan cannot follow keeps the
        // old line rule, so the body use still counts.
        (
            "def test_x(fee, note=\"\"\"a\nb\"\"\"):\n    assert fee\n    text = \"\"\"\n    1) step: x\n    \"\"\"\n",
            true,
        ),
    ];
    for (body, uses) in cases {
        assert_eq!(body_uses_identifier(body, "fee"), uses, "{body:?}");
    }
    // A nested def's header is still not a use.
    assert!(!body_uses_identifier(
        "def test_x(fee):\n    def helper(fee):\n        pass\n",
        "fee"
    ));
}

#[test]
fn pytest_collection_controls_keep_their_own_diagnosis() {
    let (cause, next) = crate::domain::PYTHON_PYTEST_COLLECTION_LIMIT;
    for (control, detail) in [
        ("pytest.collection(python_functions)", next),
        ("pytest.collection(__test__ = False)", next),
    ] {
        // An absent diagnosis reads as "" and fails the cause prefix below.
        let missing =
            super::collection_control_missing("test_price", control, None).unwrap_or_default();
        assert!(missing.starts_with(cause), "{control}: {missing}");
        assert!(
            missing.contains("test_price") && missing.contains(detail),
            "{control}: {missing}"
        );
    }
    for decorator in ["pytest.mark.skip", "custom.wrapper", "pytest.collection"] {
        assert_eq!(
            super::collection_control_missing("test_price", decorator, None),
            None
        );
    }
}

/// #19328: the unevaluated `approx` band limit names pytest's full default tolerances.
#[test]
fn unevaluated_approx_band_limit_names_pytests_default_rel_and_abs() -> Result<(), String> {
    use super::super::assertion_selection::PythonAssertionFocus;
    use super::super::owners_tests::{extract_owners, extract_tests};
    use super::super::probe_shape;
    use super::super::related_tests::related_test_candidates;
    use std::path::Path;

    let owner_source = "def band(text):\n    return int(text) + 1\n";
    let old = "    return int(text) + 1";
    let new = "    return int(text) + 1 + 1e-9";
    let test_source = "def test_band():\n    assert band(\"1\") == pytest.approx(2.0)\n";
    let owners = extract_owners(Path::new("band.py"), owner_source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "band")
        .ok_or_else(|| "expected owner `band`".to_string())?;
    let tests = extract_tests(Path::new("test_band.py"), test_source);
    let candidates = related_test_candidates(owner, &tests);
    if candidates.is_empty() {
        return Err("expected a related test candidate".to_string());
    }
    let focus =
        PythonAssertionFocus::for_change(probe_shape::classify_probe_shape(new).0, new, Some(old));
    let limit = static_limit_for_focused_change(
        new,
        Some(old),
        None,
        &focus,
        owner,
        super::super::approx_band::PythonBandSource {
            text: owner_source,
            old_text: None,
            sole_line_replacement: false,
        },
        &candidates,
    )
    .ok_or_else(|| "expected an unevaluated approx band static limit".to_string())?;
    if limit.kind != StaticLimitKind::UnsupportedSyntax {
        return Err(format!("expected unsupported_syntax, got {:?}", limit.kind));
    }
    if !limit.missing.contains("rel=1e-6") {
        return Err(format!(
            "expected rel=1e-6 in limit text, got {}",
            limit.missing
        ));
    }
    if !limit.missing.contains("abs=1e-12") {
        return Err(format!(
            "expected abs=1e-12 in limit text, got {}",
            limit.missing
        ));
    }
    Ok(())
}
