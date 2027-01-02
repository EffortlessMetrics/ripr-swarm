#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Reads of another slot of the stored-into object (#23264; RIPR-SPEC-0238).

use super::super::module_classes;
use super::super::tests::store;

#[test]
fn a_read_of_another_slot_is_told_apart() -> Result<(), String> {
    let source = "def put(p):\n    p.n = 2\n    return p.x\n";
    let read = store(source, 2, "    p.n = 1")?.ok_or("another attribute must be read")?;
    assert_eq!(read.read_beside, vec!["x"]);
    assert!(read.isolated);

    // The read before the store never holds what an earlier call stored.
    let source = "def put(d):\n    if d[\"b\"]:\n        d[\"a\"] = 2\n    return d[\"b\"]\n";
    let read = store(source, 3, "        d[\"a\"] = 1")?.ok_or("another key must be read")?;
    assert!(!read.read_before);

    for (why, source, old) in [
        (
            "the same attribute",
            "def put(p):\n    p.n = 2\n    return p.n\n",
            "    p.n = 1",
        ),
        (
            "a method of the object",
            "def put(p):\n    p.n = 2\n    return p.show()\n",
            "    p.n = 1",
        ),
        (
            "an attribute handed to other code",
            "def put(p):\n    p.n = 2\n    return fmt(p.x)\n",
            "    p.n = 1",
        ),
        (
            "the key the old version stored under",
            "def put(d):\n    d[\"b\"] = 1\n    return d[\"a\"]\n",
            "    d[\"a\"] = 1",
        ),
        (
            "a computed key",
            "def put(d, k):\n    d[\"a\"] = 2\n    return d[k]\n",
            "    d[\"a\"] = 1",
        ),
        (
            "a part of a held object",
            "def put(p):\n    p.n.a = 2\n    return p.x\n",
            "    p.n.a = 1",
        ),
    ] {
        assert!(store(source, 2, old)?.is_none(), "{why}");
    }
    Ok(())
}

#[test]
fn attributes_that_lead_back_to_their_object_are_named() -> Result<(), String> {
    for (why, class, expected) in [
        (
            "plain attributes",
            "    def __init__(self, x):\n        self.x = int(x)\n        self.n = 0\n",
            vec!["__init__"],
        ),
        (
            "a property",
            "    x = 1\n\n    @property\n    def y(self):\n        return self.n\n",
            vec!["y"],
        ),
        (
            "another way to build it",
            "    @classmethod\n    def make(cls, x):\n        return cls(x)\n",
            vec!["make"],
        ),
        (
            "a part that knows its owner",
            "    def __init__(self):\n        self.x = Part(self)\n",
            vec!["__init__", "*"],
        ),
        (
            "a part that holds a method",
            "    def show(self):\n        return self.n\n\n    def __init__(self):\n        self.x = Part(self.show)\n",
            vec!["show", "__init__", "*"],
        ),
        (
            "a function defined inside",
            "    def __init__(self):\n        self.x = Part(lambda: self.n)\n",
            vec!["__init__", "*"],
        ),
        (
            "unknown names answered by the class",
            "    def __getattr__(self, name):\n        return self.n\n",
            vec!["__getattr__", "*"],
        ),
        (
            "a property set on the class later",
            "    x = 1\n\nPart.x = property(show)\n",
            vec!["*"],
        ),
    ] {
        let classes = module_classes(&format!("class Part:\n{class}"));
        let [class] = &classes[..] else {
            return Err(format!("{why}: one class expected"));
        };
        assert_eq!(class.leads_back, expected, "{why}");
    }
    Ok(())
}
