#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! `core_schema.bytes_schema(..)` on an imported module is not a call of the
//! method `Generator.bytes_schema`.
use super::super::owners_tests::{extract_owners, extract_tests};
use super::{PythonRelationKind, apply_rival_definition_modules, related_test_relation};
use std::path::Path;

const GENERATOR: &str =
    "class Generator:\n    def bytes_schema(self, schema):\n        return schema\n";
const CORE: &str = "def bytes_schema(size):\n    return size\n";
const CORE_FILE: &str = "core/python/core_lib/core_schema.py";

/// How a test file holding `source` relates to `Generator.bytes_schema` in
/// `app/gen.py`, beside a workspace file `core_file` holding `core`.
fn relation(
    core_file: &str,
    core: &str,
    source: &str,
) -> Result<Option<PythonRelationKind>, String> {
    let mut owners = extract_owners(Path::new("app/gen.py"), GENERATOR);
    owners.extend(extract_owners(Path::new(core_file), core));
    apply_rival_definition_modules(&mut owners, &[]);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Generator.bytes_schema")
        .ok_or("expected the method owner")?;
    let tests = extract_tests(Path::new("tests/test_schema.py"), source);
    let [test] = tests.as_slice() else {
        return Err(format!("expected one test in {source}"));
    };
    Ok(related_test_relation(test, owner))
}

#[test]
fn a_call_on_another_module_does_not_relate_to_the_method() -> Result<(), String> {
    for source in [
        "from core_lib import core_schema\n\ndef test_it():\n    assert core_schema.bytes_schema(1) == 1\n",
        "from core_lib import core_schema as cs\n\ndef test_it():\n    assert cs.bytes_schema(1) == 1\n",
        "import core_lib.core_schema as cs\n\ndef test_it():\n    assert cs.bytes_schema(1) == 1\n",
        // The test's own name is no evidence either.
        "from core_lib import core_schema\n\ndef test_bytes_schema():\n    assert core_schema.bytes_schema(1) == 1\n",
        // A comment and a longer name are not mentions of the method.
        "from core_lib import core_schema\n\ndef test_it():\n    # gen.bytes_schema(1)\n    assert core_schema.bytes_schema(1) == core_schema.bytes_schemas\n",
    ] {
        assert_eq!(relation(CORE_FILE, CORE, source)?, None, "{source}");
    }
    // pydantic's own docstring calls the function; that is not a wrapped call.
    let documented = "def bytes_schema(size):\n    \"\"\"Example:\n\n    schema = core_schema.bytes_schema(1)\n    \"\"\"\n    return size  # gen.bytes_schema\n";
    let source = "from core_lib import core_schema\n\ndef test_it():\n    assert core_schema.bytes_schema(1) == 1\n";
    assert_eq!(relation(CORE_FILE, documented, source)?, None);
    Ok(())
}

#[test]
fn every_other_receiver_keeps_the_relation() -> Result<(), String> {
    let module = "from core_lib import core_schema\n\ndef test_it():\n    assert core_schema.bytes_schema(1) == 1\n";
    for (why, core_file, core, source) in [
        (
            "the method is called too",
            CORE_FILE,
            CORE,
            "from app.gen import Generator\nfrom core_lib import core_schema\n\ndef test_it():\n    gen = Generator()\n    assert gen.bytes_schema(1) == core_schema.bytes_schema(1)\n",
        ),
        (
            "an unknown receiver",
            CORE_FILE,
            CORE,
            "from core_lib import core_schema\n\ndef test_it(gen):\n    assert gen.bytes_schema(1) == core_schema.bytes_schema(1)\n",
        ),
        (
            "the function wraps the method",
            CORE_FILE,
            "from app.gen import Generator\n\ndef bytes_schema(size):\n    return Generator().bytes_schema(size)\n",
            module,
        ),
        (
            "the function calls the method on a module-level instance",
            CORE_FILE,
            "from app.gen import Generator\n\n_default = Generator()\n\ndef bytes_schema(size):\n    return _default.bytes_schema(size)\n",
            module,
        ),
        (
            "a helper of the function calls the method",
            CORE_FILE,
            "from app.gen import Generator\n\ndef _build(size):\n    return Generator().bytes_schema(size)\n\ndef bytes_schema(size):\n    return _build(size)\n",
            module,
        ),
        (
            "the module does not define the function",
            CORE_FILE,
            "bytes_schema = make()\n",
            module,
        ),
        (
            "the import names another module",
            "core/python/core_lib/other_schema.py",
            CORE,
            module,
        ),
        (
            "a partial segment is not the module",
            "core/python/my_core_lib/core_schema.py",
            CORE,
            module,
        ),
        (
            "a parameter shadows the module",
            CORE_FILE,
            CORE,
            "from core_lib import core_schema\n\ndef test_it(core_schema):\n    assert core_schema.bytes_schema(1) == 1\n",
        ),
        (
            "the test binds the name again",
            CORE_FILE,
            CORE,
            "from core_lib import core_schema\n\ndef test_it():\n    core_schema = make()\n    assert core_schema.bytes_schema(1) == 1\n",
        ),
        (
            "a member of the module",
            CORE_FILE,
            CORE,
            "from core_lib import core_schema\n\ndef test_it():\n    assert core_schema.default.bytes_schema(1) == 1\n",
        ),
        (
            "the owner's own module",
            "lib/app/gen.py",
            CORE,
            "from app import gen\n\ndef test_it():\n    assert gen.bytes_schema(1) == 1\n",
        ),
    ] {
        assert_eq!(
            relation(core_file, core, source)?,
            Some(PythonRelationKind::SyntacticCall),
            "{why}"
        );
    }
    Ok(())
}
