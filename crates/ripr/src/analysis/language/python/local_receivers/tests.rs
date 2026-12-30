#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

//! #17644: a bare `.get(` on an instance of a test-module class is not a call
//! of a same-named owner method.
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::related_tests::{PythonRelationKind, related_test_relation};
use super::super::source_facts::extract_source_facts;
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
    // A star import can bind the owner's class under any name, so no method
    // of the class is trusted; the class itself stays known, unless a later
    // star import may rebind its name.
    let star = FAKE_CLIENT.replace(
        "from app.views import StatusView\n",
        "from app.views import *\n",
    );
    let tests = extract_tests(Path::new("tests/test_api.py"), &star);
    assert!(
        tests[0]
            .module_classes
            .iter()
            .any(|class| class.name == "FakeClient")
    );
    assert!(
        tests[0]
            .module_classes
            .iter()
            .all(|class| class.methods.is_empty())
    );
    let rebound = "class Box:\n    pass\n\n\nfrom app.views import *\n\n\ndef test_box():\n    assert put(Box(), 3) == 3\n";
    assert!(
        extract_tests(Path::new("tests/test_api.py"), rebound)[0]
            .module_classes
            .is_empty()
    );
    Ok(())
}

/// A mixin's test that another module inherits (#17852) reads the classes of
/// the module its body is written in.
#[test]
fn an_exported_mixin_test_reads_its_own_modules_classes() -> Result<(), String> {
    let module = "class FakeClient:\n    def get(self, path):\n        return 200\n\n\nclass ViewMixin:\n    def test_fake(self):\n        client = FakeClient()\n        self.assertEqual(client.get(\"/\"), 200)\n\n    def test_view(self):\n        self.assertEqual(self.view.get(None), {\"status\": 500})\n";
    let facts = extract_source_facts(Path::new("tests/test_base.py"), module);
    let owners = extract_owners(Path::new("app/views.py"), VIEW);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "StatusView.get")
        .ok_or("expected the StatusView.get owner")?;
    let related = |name: &str| {
        facts
            .exported_mixin_tests
            .iter()
            .find(|test| test.name == name)
            .map(|test| related_test_relation(test, owner).is_some())
    };
    assert_eq!(related("test_fake"), Some(false));
    assert_eq!(related("test_view"), Some(true));
    Ok(())
}

#[test]
fn a_standard_dataclass_is_a_plain_class() {
    let classes = |source: &str| {
        extract_tests(Path::new("tests/test_api.py"), source)[0]
            .module_classes
            .iter()
            .map(|class| class.name.clone())
            .collect::<Vec<_>>()
    };
    let source = "from dataclasses import dataclass\n\n\n@dataclass\nclass Point:\n    x: int = 0\n\n\ndef test_a():\n    assert Point().x == 0\n";
    assert_eq!(classes(source), vec!["Point".to_string()]);
    let options = source.replace("@dataclass\n", "@dataclass(slots=True)\n");
    assert_eq!(classes(&options), vec!["Point".to_string()]);
    // Another module's decorator may return any object.
    let foreign = source.replace("from dataclasses", "from records");
    assert!(classes(&foreign).is_empty());
    // So may a decorator the module puts in its place.
    for replaced in [
        source.replace("from dataclasses", "from .dataclasses"),
        source.replace("\n\n\n@", "\nfrom records import dataclass\n\n\n@"),
        source.replace("\n\n\n@", "\ndataclass = strict\n\n\n@"),
        source
            .replace("from dataclasses import dataclass", "import dataclasses")
            .replace(
                "\n\n\n@",
                "\ndataclasses.dataclass = strict\n\n\n@dataclasses.",
            ),
    ] {
        assert!(classes(&replaced).is_empty(), "{replaced}");
    }
    let qualified = source
        .replace("from dataclasses import dataclass", "import dataclasses")
        .replace("@dataclass", "@dataclasses.dataclass");
    assert_eq!(classes(&qualified), vec!["Point".to_string()]);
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

/// The double's `get` answers 200, and the test reads the owner's 500: each
/// form below runs the owner's `get` although the receiver is spelled as the
/// double.
fn assert_related(module: &str) -> Result<(), String> {
    assert_eq!(
        relation(module, "test_inline")?,
        Some(PythonRelationKind::SyntacticCall),
        "{module}"
    );
    Ok(())
}

fn assert_unrelated(module: &str) -> Result<(), String> {
    assert_eq!(relation(module, "test_inline")?, None, "{module}");
    Ok(())
}

#[test]
fn an_assigned_dispatch_hook_keeps_the_relation() -> Result<(), String> {
    let module = format!("{DOUBLE}{INLINE}");
    for hook in [
        "__new__ = staticmethod(lambda cls: StatusView(False))",
        "__getattribute__ = lambda self, name: getattr(StatusView(False), name)",
        "__init__: object = lambda self: vars(self).update(get=StatusView(False).get)",
    ] {
        assert_related(&module.replace(
            "class FakeClient:",
            &format!("class FakeClient:\n    {hook}\n"),
        ))?;
    }
    // A response class whose construction is hooked is not inert either.
    assert_related(&format!(
        "{}{INLINE}",
        DOUBLE
            .replace("return 200", "return Answer()")
            .replace(
                "class FakeClient:",
                "class Answer:\n    __new__ = lambda cls: StatusView(False).get(None)\n\nclass FakeClient:",
            )
    ))?;
    // Other class-body names change neither construction nor lookup.
    assert_unrelated(&module.replace(
        "class FakeClient:",
        "class FakeClient:\n    __test__ = False\n    __slots__ = ()\n",
    ))
}

#[test]
fn a_name_the_double_binds_itself_is_not_a_builtin() -> Result<(), String> {
    let module = format!("{DOUBLE}{INLINE}");
    for (from, to) in [
        // The called parameter's default is the owner's method.
        (
            "self, path):\n        return 200",
            "self, path, len=StatusView(False).get):\n        return len(path)",
        ),
        (
            "self, path):\n        return 200",
            "self, path, *, answer=StatusView(False).get(None)):\n        return answer",
        ),
        (
            "self, path):\n        return 200",
            "self, len):\n        return len(None)",
        ),
        ("return 200", "len = self.handler\n        return len(path)"),
    ] {
        assert_related(&module.replace(from, to))?;
    }
    assert_unrelated(&module.replace(
        "self, path):\n        return 200",
        "self, path, size=0):\n        return len(path or ())",
    ))
}

#[test]
fn a_class_name_the_test_binds_again_keeps_the_relation() -> Result<(), String> {
    let module = format!("{DOUBLE}{INLINE}");
    for binding in [
        "FakeClient, other = (lambda: StatusView(False)), None",
        "FakeClient: object = lambda: StatusView(False)",
        "match (lambda: StatusView(False)):\n        case FakeClient: pass",
    ] {
        assert_related(&module.replace(
            "def test_inline():\n",
            &format!("def test_inline():\n    {binding}\n"),
        ))?;
    }
    for binding in [
        "client, other = StatusView(False), None",
        "match StatusView(False):\n        case client: pass",
    ] {
        assert_related(&format!(
            "{DOUBLE}\ndef test_inline():\n    client = FakeClient()\n    {binding}\n    assert client.get(None) == {{\"status\": 500}}\n"
        ))?;
    }
    assert_unrelated(&module.replace(
        "def test_inline():\n",
        "def test_inline():\n    match 1:\n        case other: pass\n",
    ))
}

#[test]
fn a_method_written_outside_the_class_keeps_the_relation() -> Result<(), String> {
    let test = |params: &str, write: &str| {
        format!(
            "{DOUBLE}\ndef test_inline({params}):\n    client = FakeClient()\n    {write}\n    assert client.get(None) == {{\"status\": 500}}\n"
        )
    };
    for (params, write) in [
        ("", "client.get = StatusView(False).get"),
        (
            "",
            "FakeClient.get = lambda self, path: StatusView(False).get(path)",
        ),
        ("", "client.__class__ = StatusView"),
        ("", "setattr(client, \"get\", StatusView(False).get)"),
        (
            "",
            "name = \"get\"\n    setattr(client, name, StatusView(False).get)",
        ),
        (
            "monkeypatch",
            "monkeypatch.setattr(FakeClient, \"get\", lambda self, path: StatusView(False).get(path))",
        ),
        (
            "monkeypatch",
            "monkeypatch.setattr(\"tests.test_api.FakeClient.get\", lambda self, path: StatusView(False).get(path))",
        ),
    ] {
        assert_related(&test(params, write))?;
    }
    // A module-level write, and one a decorator or a fixture makes.
    let module = format!("{DOUBLE}{INLINE}");
    for write in [
        "FakeClient.get = lambda self, path: StatusView(False).get(path)\n",
        "@pytest.fixture(autouse=True)\ndef swap(monkeypatch):\n    monkeypatch.setattr(FakeClient, \"get\", lambda self, path: StatusView(False).get(path))\n",
    ] {
        assert_related(&format!("import pytest\n{DOUBLE}\n{write}{INLINE}"))?;
    }
    for decorator in [
        "@mock.patch.object(FakeClient, \"get\", lambda self, path: StatusView(False).get(path))",
        "@patch.multiple(FakeClient, get=lambda self, path: StatusView(False).get(path))",
        "@patch(\"tests.test_api.FakeClient.get\", lambda self, path: StatusView(False).get(path))",
    ] {
        assert_related(
            &module.replace("def test_inline", &format!("{decorator}\ndef test_inline")),
        )?;
    }
    // A request spelled `patch` is no mock patch.
    assert_unrelated(&format!(
        "{module}\ndef test_patch(client, url):\n    client.patch(url)\n"
    ))?;
    // A write of another member leaves the double's method in place.
    for (params, write) in [
        ("", "client.base_url = \"/\""),
        ("", "setattr(client, \"base_url\", \"/\")"),
        (
            "monkeypatch",
            "monkeypatch.setattr(FakeClient, \"base_url\", \"/\", raising=False)",
        ),
        (
            "mocker",
            "mocker.patch.object(FakeClient, \"base_url\", \"/\", create=True)",
        ),
    ] {
        assert_unrelated(&test(params, write))?;
    }
    Ok(())
}

#[test]
fn a_parenthesis_inside_a_string_argument_opens_no_call() -> Result<(), String> {
    let related = format!(
        "{DOUBLE}\ndef make_view(label):\n    return StatusView(False)\n{}",
        INLINE.replace("FakeClient()", "make_view(\"FakeClient(\")")
    );
    assert_related(&related)?;
    assert_unrelated(&format!(
        "{DOUBLE}{}",
        INLINE.replace("FakeClient()", "FakeClient(\"(\")")
    ))?;
    // The strings before the call pair up across a docstring and a comment.
    assert_unrelated(&format!(
        "{DOUBLE}{}",
        INLINE.replace(
            "test_inline():\n",
            "test_inline():\n    \"\"\"It's (inert.\"\"\"\n    # don't (\n"
        )
    ))
}

#[test]
fn a_dispatch_hook_written_inside_a_method_keeps_the_relation() -> Result<(), String> {
    let double = |constructor: &str| {
        FAKE_CLIENT
            .replace(
                "class FakeClient:\n",
                &format!("class FakeClient:\n    def __init__(self, given=None, other=None):\n{constructor}\n"),
            )
    };
    for writing in [
        "        self.__class__ = given\n",
        "        self.__dict__ = given\n",
        "        self.__dict__[\"get\"] = given\n",
        "        self.__dict__ |= given\n",
        "        members = self.__dict__\n        members[\"get\"] = given\n",
        "        members = self.__dict__\n        members |= given\n",
    ] {
        assert_related(&double(writing))?;
    }
    // A read of the instance `__dict__`, an ordinary attribute or mapping
    // write, and a write on another parameter leave `get` the double's own.
    for inert in [
        "        self.seen = self.__dict__\n",
        "        self.status = given\n",
        "        given[\"get\"] = 1\n",
        "        other.__class__ = given\n",
    ] {
        assert_unrelated(&double(inert))?;
    }
    // The same writes from a test, on an instance it holds.
    let from_test = |line: &str| {
        FAKE_CLIENT.replace(
            "    client = FakeClient()\n",
            &format!("    client = FakeClient()\n    {line}\n"),
        )
    };
    for writing in [
        "client.__dict__[\"get\"] = view_get",
        "client.__dict__.update(get=view_get)",
        "vars(client)[\"get\"] = view_get",
    ] {
        assert_related(&from_test(writing))?;
    }
    assert_unrelated(&from_test("assert client.__dict__ == {}"))
}
