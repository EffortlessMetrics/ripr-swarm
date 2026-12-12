//! #17644: a bare `.get(` on an instance of a test-module class is not a call
//! of a same-named owner method.
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::related_tests::{PythonRelationKind, related_test_relation};
use std::path::Path;

const VIEW: &str = "class StatusView:\n    def __init__(self, healthy):\n        self.healthy = healthy\n\n    def get(self, request):\n        status_code = 200 if self.healthy else 500\n        return {\"status\": status_code}\n";

fn relation(test_module: &str, test_name: &str) -> Result<Option<PythonRelationKind>, String> {
    let owners = extract_owners(Path::new("app/views.py"), VIEW);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "StatusView.get")
        .ok_or("expected the StatusView.get owner")?;
    let tests = extract_tests(Path::new("tests/test_api.py"), test_module);
    let test = tests
        .iter()
        .find(|test| test.name == test_name)
        .ok_or("expected the named test")?;
    Ok(related_test_relation(test, owner))
}

const FAKE_CLIENT: &str = "from app.views import StatusView\n\n\nclass FakeClient:\n    def get(self, path):\n        return 200\n\n\ndef test_inline():\n    assert FakeClient().get(\"/\") == 200\n\n\ndef test_local():\n    client = FakeClient()\n    assert client.get(\"/\") == 200\n\n\ndef test_view():\n    view = StatusView(False)\n    assert view.get(None) == {\"status\": 500}\n\n\ndef test_unresolved(client):\n    assert client.get(\"/\") == 200\n";

#[test]
fn a_method_call_on_a_test_module_class_does_not_relate_the_owner() -> Result<(), String> {
    let tests = extract_tests(Path::new("tests/test_api.py"), FAKE_CLIENT);
    let classes = &tests[0].module_classes;
    assert_eq!(classes.len(), 1);
    assert_eq!(classes[0].name, "FakeClient");
    assert_eq!(classes[0].methods, vec!["get".to_string()]);
    assert_eq!(relation(FAKE_CLIENT, "test_inline")?, None);
    assert_eq!(relation(FAKE_CLIENT, "test_local")?, None);
    Ok(())
}

#[test]
fn an_owner_or_unresolved_receiver_keeps_the_relation() -> Result<(), String> {
    assert_eq!(
        relation(FAKE_CLIENT, "test_view")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    // A fixture receiver is not resolved, so its call still relates.
    assert_eq!(
        relation(FAKE_CLIENT, "test_unresolved")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    Ok(())
}

#[test]
fn a_test_class_that_could_inherit_the_owner_method_is_not_foreign() -> Result<(), String> {
    // A base class may be the owner's class: no plain class, so no exclusion.
    let subclass = FAKE_CLIENT.replace("class FakeClient:", "class FakeClient(StatusView):");
    assert!(
        extract_tests(Path::new("tests/test_api.py"), &subclass)[0]
            .module_classes
            .is_empty()
    );
    assert_eq!(
        relation(&subclass, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    // A class that does not define `get` itself is not an exclusion either.
    let other_method =
        FAKE_CLIENT.replace("    def get(self, path):", "    def lookup(self, path):");
    assert_eq!(
        relation(&other_method, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    // An imported name that the module also defines is ambiguous.
    let shadowed = FAKE_CLIENT.replace(
        "from app.views import StatusView\n",
        "from app.views import StatusView\nfrom app.clients import FakeClient\n",
    );
    assert_eq!(
        relation(&shadowed, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    Ok(())
}

#[test]
fn a_test_double_that_may_delegate_to_the_owner_keeps_the_relation() -> Result<(), String> {
    // The double's `get` calls the owner's `get`: the test still drives it.
    let delegating = FAKE_CLIENT.replace(
        "        return 200\n",
        "        return StatusView(False).get(None)\n",
    );
    assert!(
        extract_tests(Path::new("tests/test_api.py"), &delegating)[0].module_classes[0]
            .methods
            .is_empty()
    );
    assert_eq!(
        relation(&delegating, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    // Any `.get(` call in the body keeps the relation, whatever the receiver.
    let wrapped = FAKE_CLIENT.replace(
        "        return 200\n",
        "        return self.inner.get(path)\n",
    );
    assert_eq!(
        relation(&wrapped, "test_local")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    // An imported name or a module-level helper may reach the owner.
    let imported = FAKE_CLIENT.replace("        return 200\n", "        return StatusView\n");
    assert_eq!(
        relation(&imported, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    let helper = format!(
        "{}\n\ndef make_status(path):\n    return 200\n",
        FAKE_CLIENT.replace("        return 200\n", "        return make_status(path)\n")
    );
    assert_eq!(
        relation(&helper, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    // Delegation through a sibling method, a stored callable or a
    // module-level alias is not read, so any such call keeps the relation.
    let sibling = FAKE_CLIENT.replace(
        "        return 200\n",
        "        return self._call(path)\n\n    def _call(self, path):\n        return StatusView(True).get(path)\n",
    );
    assert!(
        extract_tests(Path::new("tests/test_api.py"), &sibling)[0].module_classes[0]
            .methods
            .is_empty()
    );
    assert_eq!(
        relation(&sibling, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    let stored = FAKE_CLIENT.replace(
        "        return 200\n",
        "        return self.handler(path)\n",
    );
    assert_eq!(
        relation(&stored, "test_local")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    let alias = format!(
        "{}\n\nhandler = StatusView(True).get\n",
        FAKE_CLIENT.replace("        return 200\n", "        return handler(path)\n")
    );
    assert_eq!(
        relation(&alias, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    // A builtin call or the construction of a method-less module class runs
    // no module code, so the double stays foreign.
    let inert = format!(
        "{}\n\nclass FakeResponse:\n    status_code = 200\n",
        FAKE_CLIENT.replace(
            "        return 200\n",
            "        return FakeResponse() if len(path) else dict(path=path)\n"
        )
    );
    assert_eq!(relation(&inert, "test_inline")?, None);
    // A star import can bind the owner's class under any name.
    let star = FAKE_CLIENT.replace(
        "from app.views import StatusView\n",
        "from app.views import *\n",
    );
    assert!(
        extract_tests(Path::new("tests/test_api.py"), &star)[0]
            .module_classes
            .is_empty()
    );
    Ok(())
}

const DOUBLE: &str = "from app.views import StatusView\n\nclass FakeClient:\n    def get(self, path):\n        return 200\n";
const INLINE: &str =
    "\ndef test_inline():\n    assert FakeClient().get(None) == {\"status\": 500}\n";

#[test]
fn an_injected_instance_method_keeps_the_relation() -> Result<(), String> {
    let injected = format!("{DOUBLE}{INLINE}")
        .replace(
            "class FakeClient:",
            "class FakeClient:\n    def __init__(self, impl):\n        self.get = impl\n",
        )
        .replace("FakeClient()", "FakeClient(StatusView(False).get)");
    assert_eq!(
        relation(&injected, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    // Setting an unrelated field does not replace the inert method.
    let inert = injected
        .replace("self.get = impl", "self.handler = impl")
        .replace("{\"status\": 500}", "200");
    assert_eq!(relation(&inert, "test_inline")?, None);
    Ok(())
}

#[test]
fn a_conditional_or_shadowed_receiver_keeps_the_relation() -> Result<(), String> {
    let local = format!(
        "{DOUBLE}\ndef test_local():\n    view = StatusView(False)\n    client = FakeClient() if view.healthy else view\n    assert client.get(None) == {{\"status\": 500}}\n"
    );
    assert_eq!(
        relation(&local, "test_local")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    let plain = local
        .replace(
            "FakeClient() if view.healthy else view",
            "FakeClient(\n    )  # inert",
        )
        .replace("{\"status\": 500}", "200");
    assert_eq!(relation(&plain, "test_local")?, None);

    let param = format!(
        "import pytest\n{DOUBLE}\n@pytest.mark.parametrize('FakeClient', [StatusView]){INLINE}"
    )
    .replace("test_inline()", "test_inline(FakeClient)")
    .replace("FakeClient()", "FakeClient(False)");
    assert_eq!(
        relation(&param, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall)
    );
    assert_eq!(relation(FAKE_CLIENT, "test_inline")?, None);
    Ok(())
}

#[test]
fn a_wrapped_replaced_or_guarded_method_keeps_the_relation() -> Result<(), String> {
    let module = format!("{DOUBLE}{INLINE}");
    let decorated = module.replace(
        "class FakeClient:",
        "def forward(fn):\n    return lambda self, path: StatusView(False).get(path)\n\nclass FakeClient:\n    @forward",
    );
    let replaced = format!("{DOUBLE}    get = StatusView(False).get\n{INLINE}");
    let guarded = module.replace(
        "return 200",
        "match path:\n            case _ if StatusView(False).get(path)[\"status\"] == 500:\n                return {\"status\": 500}",
    );
    let unpacked = format!("{DOUBLE}\nFakeClient, = (StatusView,)\n{INLINE}")
        .replace("FakeClient()", "FakeClient(False)");
    for candidate in [decorated, replaced, guarded, unpacked] {
        assert_eq!(
            relation(&candidate, "test_inline")?,
            Some(PythonRelationKind::SyntacticCall),
            "{candidate}"
        );
    }
    let plain = module.replace("{\"status\": 500}", "200");
    assert_eq!(relation(&plain, "test_inline")?, None);
    Ok(())
}

#[test]
fn conftest_dispatch_uses_its_own_module() -> Result<(), String> {
    use super::super::fixtures_tests::workspace;

    let fixture = "import pytest\nfrom app.views import StatusView as FakeClient\n\n@pytest.fixture\ndef answer():\n    return FakeClient(False).get(None)\n";
    let plain = INLINE.replace("{\"status\": 500}", "200");
    let module = format!(
        "{DOUBLE}{plain}\n\ndef test_answer(answer):\n    assert answer == {{\"status\": 500}}\n"
    );
    let (owners, tests) = workspace(&[
        ("app/views.py", VIEW),
        ("tests/conftest.py", fixture),
        ("tests/test_api.py", &module),
    ]);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "StatusView.get")
        .ok_or("expected the StatusView.get owner")?;
    let test = |name: &str| {
        tests
            .iter()
            .find(|test| test.name == name)
            .ok_or("missing test")
    };
    assert_eq!(
        related_test_relation(test("test_answer")?, owner),
        Some(PythonRelationKind::FixtureOwnerCall)
    );
    assert_eq!(related_test_relation(test("test_inline")?, owner), None);
    Ok(())
}

#[test]
fn inert_builtin_descriptors_and_unrelated_bindings_stay_excluded() -> Result<(), String> {
    let plain = format!("{DOUBLE}{INLINE}").replace("{\"status\": 500}", "200");
    let static_method = plain.replace("def get(self, path)", "@staticmethod\n    def get(path)");
    let class_method = plain.replace(
        "def get(self, path)",
        "@classmethod\n    def get(cls, path)",
    );
    let unrelated = format!("{plain}\nmatch 1:\n    case other: pass\n");
    let other_field = plain
        .replace(
            "class FakeClient:",
            "class Record: pass\n\nclass FakeClient:\n    def __init__(self, other):\n        other.get = 0\n",
        )
        .replace("FakeClient()", "FakeClient(Record())");
    for module in [&static_method, &class_method, &unrelated, &other_field] {
        assert_eq!(relation(module, "test_inline")?, None, "{module}");
    }

    let shadowed = format!(
        "def staticmethod(fn):\n    return lambda self, path: StatusView(False).get(path)\n\n{}",
        static_method.replace("== 200", "== {\"status\": 500}")
    );
    let captured = format!("{DOUBLE}\nmatch StatusView:\n    case FakeClient: pass\n{INLINE}")
        .replace("FakeClient()", "FakeClient(False)");
    let alias = other_field
        .replace("other.get = 0", "other = self\n        other.get = impl")
        .replace("self, other", "self, other, impl")
        .replace(
            "FakeClient(Record())",
            "FakeClient(Record(), StatusView(False).get)",
        )
        .replace("== 200", "== {\"status\": 500}");
    for module in [shadowed, captured, alias] {
        assert_eq!(
            relation(&module, "test_inline")?,
            Some(PythonRelationKind::SyntacticCall),
            "{module}"
        );
    }
    Ok(())
}
