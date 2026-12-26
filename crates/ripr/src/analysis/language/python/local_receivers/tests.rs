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
