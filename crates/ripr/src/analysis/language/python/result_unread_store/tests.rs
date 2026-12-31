use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;

/// The store read from the changed `line` of `source`, whose old text is
/// `old`.
fn store(source: &str, line: usize, old: &str) -> Result<Option<UnreadStore>, String> {
    let owners = extract_owners(Path::new("app/svc.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.start_line <= line && line <= owner.end_line)
        .ok_or("the source must hold an owner around the changed line")?;
    let text = source
        .lines()
        .nth(line - 1)
        .ok_or("the source must hold the changed line")?;
    Ok(UnreadStore::of(source, owner, line, text, Some(old)))
}

#[test]
fn a_store_no_result_carries_is_read_with_its_slot() -> Result<(), String> {
    let source = "def put(d, n):\n    d[\"a\"] = n + 1\n    return n\n";
    let read = store(source, 2, "    d[\"a\"] = n")?.ok_or("the item store must be read")?;
    assert_eq!(read.root, Root::Parameter);
    assert_eq!(read.target, "d[\"a\"]");
    assert_eq!(read.keys, vec!["a", "a"]);
    // `n + 1` raises for a string where `n` did not.
    assert_eq!(read.numeric, vec!["n"]);
    assert!(read.isolated);
    assert!(!read.read_before);

    // So does `-n`.
    let source = "def put(d, n):\n    d[\"a\"] = -n\n    return n\n";
    let read = store(source, 2, "    d[\"a\"] = n")?.ok_or("the negation must be read")?;
    assert_eq!(read.numeric, vec!["n"]);

    let source = "def put(d, n):\n    x = n * 4\n    return n\n";
    let read = store(source, 2, "    x = n * 3")?.ok_or("the unused local must be read")?;
    assert_eq!(read.root, Root::Local);
    // Both versions multiply, so both raise on the same inputs.
    assert!(read.numeric.is_empty());

    let source = "LOG = {}\n\n\ndef put(n):\n    LOG[\"a\"] = n\n    return n\n";
    let read = store(source, 5, "    LOG[\"a\"] = None")?.ok_or("the module store must be read")?;
    assert_eq!(read.root, Root::Module);

    // The owner itself wrote the number the line adds to.
    let source = "def put(d, n):\n    x = 1\n    x += n + 1\n    return n\n";
    let read = store(source, 3, "    x += n")?.ok_or("the number must be read")?;
    assert_eq!(read.root, Root::Local);
    // Only a print reads the local.
    let source =
        "def put(d, n):\n    x = n + 1\n    if n > 0:\n        print(f\"got {x}\")\n    return n\n";
    let read = store(source, 2, "    x = n")?.ok_or("the printed local must be read")?;
    assert!(read.printed);
    assert!(read.missing_summary("put").contains("capsys"));
    // The owner gives the parameter an empty default first.
    for source in [
        "def put(n, d=None):\n    d = d or {}\n    d[\"a\"] = 2\n    return n\n",
        "def put(n, d=None):\n    if d is None: d = {}\n    d[\"a\"] = 2\n    return n\n",
    ] {
        let read = store(source, 3, "    d[\"a\"] = 1")?.ok_or("the default must be followed")?;
        assert_eq!(read.root, Root::Parameter);
        assert!(read.defaulted);
        assert!(!read.read_before);
    }
    // A parameter must be handed a number instead.
    let source = "def put(d, n):\n    d += 2\n    return n\n";
    let read = store(source, 2, "    d += 1")?.ok_or("the parameter must be read")?;
    assert_eq!(read.numeric, vec!["d"]);
    Ok(())
}

#[test]
fn a_store_that_may_reach_a_result_is_not_read() -> Result<(), String> {
    for (case, source, line, old) in [
        (
            "the container is returned",
            "def put(d, n):\n    d[\"a\"] = 2\n    return d\n",
            2,
            "    d[\"a\"] = 1",
        ),
        (
            "an in-place addition may reach the object through a local",
            "def put(d, n):\n    x = d\n    x += 2\n    return d\n",
            3,
            "    x += 1",
        ),
        (
            "one of two bindings is no number",
            "def put(d, n):\n    x = 0\n    if n > 0:\n        x = d\n    x += 2\n    return n\n",
            5,
            "    x += 1",
        ),
        (
            "the frame hands out the local",
            "def put(d, n):\n    x = 2\n    return sys._getframe().f_locals\n",
            2,
            "    x = 1",
        ),
        (
            "the default is an object of the module",
            "def put(n, d=None):\n    d = d or CACHE\n    d[\"a\"] = 2\n    return n\n",
            3,
            "    d[\"a\"] = 1",
        ),
        (
            "the parameter is bound again after its default",
            "def put(n, d=None):\n    d = d or {}\n    d = CACHE\n    d[\"a\"] = 2\n    return n\n",
            4,
            "    d[\"a\"] = 1",
        ),
        (
            "a second name keeps the given object",
            "def put(n, d=None):\n    e = d\n    d = d or {}\n    d[\"a\"] = 2\n    return e\n",
            4,
            "    d[\"a\"] = 1",
        ),
        (
            "another function takes the printed local",
            "def put(d, n):\n    x = 2\n    log(x)\n    return n\n",
            2,
            "    x = 1",
        ),
        (
            "the container is handed on",
            "def put(d, n):\n    d[\"a\"] = 2\n    return total(d)\n",
            2,
            "    d[\"a\"] = 1",
        ),
        (
            "the inner object was read before",
            "def put(d, n):\n    inner = d[\"a\"]\n    d[\"a\"][\"b\"] = 2\n    return inner\n",
            3,
            "    d[\"a\"][\"b\"] = 1",
        ),
        (
            "a new key changes the length",
            "def put(d, n):\n    d[\"b\"] = 2\n    return len(d)\n",
            2,
            "    d[\"a\"] = 2",
        ),
        (
            "the parameter is rebound",
            "def put(d, n):\n    d = d or LOG\n    d[\"a\"] = 2\n    return n\n",
            3,
            "    d[\"a\"] = 1",
        ),
        (
            "the store runs once per round",
            "def put(d, n):\n    for i in range(n):\n        d[\"a\"] = 2\n    return n\n",
            3,
            "        d[\"a\"] = 1",
        ),
        (
            "a nested function stores it",
            "def put(d, n):\n    def later():\n        d[\"a\"] = 2\n    return n\n",
            3,
            "        d[\"a\"] = 1",
        ),
        (
            "the value runs code",
            "def put(d, n):\n    d[\"a\"] = n.pop(1)\n    return n\n",
            2,
            "    d[\"a\"] = n.pop(0)",
        ),
        (
            "another index may raise",
            "def put(d, n):\n    d[\"a\"] = n[1]\n    return n\n",
            2,
            "    d[\"a\"] = n[0]",
        ),
        (
            "the divisor becomes zero",
            "def put(d, n):\n    d[\"a\"] = n / 0\n    return n\n",
            2,
            "    d[\"a\"] = n / 2",
        ),
        (
            "the owner is a generator",
            "def put(d, n):\n    d[\"a\"] = 2\n    yield n\n",
            2,
            "    d[\"a\"] = 1",
        ),
        (
            "locals() holds the local",
            "def put(d, n):\n    x = 2\n    return locals()\n",
            2,
            "    x = 1",
        ),
        (
            "the local is read later",
            "def put(d, n):\n    x = 2\n    return x\n",
            2,
            "    x = 1",
        ),
        (
            "another function reads the module object",
            "LOG = {}\n\n\ndef last():\n    return LOG[\"a\"]\n\n\ndef put(n):\n    LOG[\"a\"] = 2\n    return n\n",
            9,
            "    LOG[\"a\"] = 1",
        ),
        (
            "the module object is not built here",
            "from app import LOG\n\n\ndef put(n):\n    LOG[\"a\"] = 2\n    return n\n",
            5,
            "    LOG[\"a\"] = 1",
        ),
        (
            "an enclosing function may read the name",
            "def outer(n):\n    x = 0\n    def put(n):\n        nonlocal x\n        x = 2\n        return n\n    put(n)\n    return x\n",
            5,
            "        x = 1",
        ),
        (
            "the old line was another statement",
            "def put(d, n):\n    d[\"a\"] = 2\n    return n\n",
            2,
            "    n = 2",
        ),
    ] {
        assert!(store(source, line, old)?.is_none(), "{case}: {source}");
    }
    Ok(())
}

#[test]
fn callers_are_followed_through_one_another() -> Result<(), String> {
    let source = "def put(d, n):\n    d[\"a\"] = 2\n    return n\n\n\ndef use(n):\n    d = {}\n    put(d, n)\n    return d[\"a\"]\n\n\ndef top(n):\n    return use(n)\n\n\ndef other(n):\n    return n\n";
    let read = store(source, 2, "    d[\"a\"] = 1")?.ok_or("the store must be read")?;
    assert_eq!(read.callers, vec!["use", "top"]);
    Ok(())
}

#[test]
fn a_store_in_a_block_that_runs_once_is_read() -> Result<(), String> {
    for (source, line, old) in [
        (
            "def put(d, n):\n    if n > 0:\n        d[\"a\"] = 2\n    return n\n",
            3,
            "        d[\"a\"] = 1",
        ),
        (
            "def put(d, n):\n    try:\n        return n\n    finally:\n        d[\"a\"] = 2\n",
            5,
            "        d[\"a\"] = 1",
        ),
    ] {
        let read = store(source, line, old)?.ok_or("the store must be read")?;
        assert_eq!(read.root, Root::Parameter, "{source}");
    }
    Ok(())
}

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
            "    x = 1\n\nP.x = property(show)\n",
            vec!["*"],
        ),
    ] {
        let classes = module_classes(&format!("class P:\n{class}"));
        let [class] = &classes[..] else {
            return Err(format!("{why}: one class expected"));
        };
        assert_eq!(class.leads_back, expected, "{why}");
    }
    Ok(())
}
