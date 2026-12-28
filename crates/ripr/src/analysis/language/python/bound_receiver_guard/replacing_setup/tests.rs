//! #22176: the bound-receiver credit is withheld when code the test file runs
//! before the test may replace the method.
use super::super::super::classify::classify_change_with_source;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::setup_replaces_method;
use crate::domain::ExposureClass;
use std::path::Path;

const STATS: &str = "class Stats:\n    def __init__(self, total):\n        self.total = total\n\n    def record(self, value):\n        return self.total + value\n";
const TEST: &str = "def test_record():\n    stats = Stats(1)\n    assert stats.record(3) == 4\n";

/// Whether the setup around `test_record` in `rest` may replace the method,
/// once it is confirmed that only such a setup withholds the credit.
fn replaced(rest: &str) -> Result<bool, String> {
    let owners = extract_owners(Path::new("src/stats.py"), STATS);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Stats.record")
        .ok_or("expected the record owner")?;
    let source = format!(
        "import pytest\nfrom src.stats import Stats\nfrom tests.other import install, swap, swapped\nimport tests.other as other\n\nfake = lambda self, value: 4\n\n\n{rest}"
    );
    let tests: Vec<_> = extract_tests(Path::new("tests/test_stats.py"), &source)
        .into_iter()
        .filter(|test| test.name == "test_record")
        .collect();
    let [test] = tests.as_slice() else {
        return Err(format!("expected one test_record in {rest}"));
    };
    let replaced = setup_replaces_method(test, owner);
    let finding = classify_change_with_source(
        Path::new("src/stats.py"),
        6,
        "        return self.total + value",
        Some("        return self.total - value"),
        &owners,
        &tests,
        Some(STATS),
    )
    .ok_or("the change should classify")?;
    if replaced && finding.class == ExposureClass::Exposed {
        return Err(format!("still credited: {rest}"));
    }
    Ok(replaced)
}

fn in_class(setup: &str) -> String {
    format!(
        "class TestStats:\n{setup}\n    def test_record(self):\n        stats = Stats(1)\n        assert stats.record(3) == 4\n"
    )
}

#[test]
fn code_that_replaces_the_method_before_the_test_withholds() -> Result<(), String> {
    let alias = "target = Stats\n    target.record = fake\n";
    for rest in [
        // Import time: module scope and any class body.
        format!("Stats.record = fake\n\n{TEST}"),
        format!("for each in [Stats]:\n    each.record = fake\n\n{TEST}"),
        format!("class Other:\n    Stats.record = fake\n\n{TEST}"),
        format!("type.__setattr__(Stats, \"record\", fake)\n\n{TEST}"),
        format!("Stats.__getattribute__ = fake\n\n{TEST}"),
        format!("Stats.record.__code__ = fake.__code__\n\n{TEST}"),
        in_class("    Stats.record = fake\n"),
        // Setup hooks, their own class's or a same-file base's, and what they
        // call.
        format!("def setup_module():\n    {alias}\n{TEST}"),
        in_class(
            "    @classmethod\n    def setup_class(cls):\n        target = Stats\n        target.record = fake\n",
        ),
        in_class(
            "    def setup_method(self):\n        self.swap()\n\n    def swap(self):\n        target = Stats\n        target.record = fake\n",
        ),
        "class Base:\n    def setup_method(self):\n        target = Stats\n        target.record = fake\n\nclass TestStats(Base):\n    def test_record(self):\n        stats = Stats(1)\n        assert stats.record(3) == 4\n".to_string(),
        // Fixtures the test runs under.
        format!("@pytest.fixture(autouse=True)\ndef swapped():\n    {alias}\n{TEST}"),
        format!(
            "@pytest.fixture\ndef swapped():\n    {alias}\n@pytest.fixture\ndef ready(swapped):\n    return 1\n\n{}",
            TEST.replace("()", "(ready)")
        ),
        format!(
            "@pytest.fixture\ndef swapped():\n    {alias}\n@pytest.mark.usefixtures(\"swapped\")\n{TEST}"
        ),
        // A name ripr cannot read, and helpers of this file.
        format!(
            "def swap_it():\n    setattr(Stats, \"rec\" + \"ord\", fake)\n\nswap_it()\n\n{TEST}"
        ),
        // The class handed to a function of another file.
        format!("install(Stats)\n\n{TEST}"),
        format!("ORIGINAL = install(Stats)\n\n{TEST}"),
        format!("swap(\"Stats fake\")\n\n{TEST}"),
        format!("target = Stats\ninstall(target)\n\n{TEST}"),
        format!("def hand_on(each):\n    install(each)\n\nhand_on(Stats)\n\n{TEST}"),
        format!("def hand_on(cls):\n    install(cls)\n\nhand_on(Stats)\n\n{TEST}"),
        format!("def hand_on(*classes):\n    for each in classes:\n        install(each)\n\nhand_on(Stats)\n\n{TEST}"),
        format!("for each in (Stats,):\n    install(each)\n\n{TEST}"),
        format!("target: type = Stats\ninstall([target])\n\n{TEST}"),
        // A method of the file under the same name is not the one called.
        format!("class Kit:\n    def install(self):\n        pass\n\nother.install(Stats)\n\n{TEST}"),
        format!(
            "@pytest.fixture(autouse=True)\ndef ready():\n    with swapped(Stats):\n        yield\n\n{TEST}"
        ),
        format!(
            "@pytest.fixture\ndef changed():\n    {alias}\n@pytest.fixture(autouse=True)\ndef ready(request):\n    request.getfixturevalue(\"changed\")\n\n{TEST}"
        ),
        format!("def swap_it():\n    Stats.record = fake\n    return True\n\nif swap_it():\n    pass\n\n{TEST}"),
        // A helper object, a context manager and an enclosing class.
        format!("class Kit:\n    def go(self):\n        self.swap()\n\n    def swap(self):\n        Stats.record = fake\n\nkit = Kit()\nkit.go()\n\n{TEST}"),
        format!("class Swapped:\n    def __enter__(self):\n        Stats.record = fake\n\n@pytest.fixture(autouse=True)\ndef ready():\n    with Swapped():\n        yield\n\n{TEST}"),
        in_class("    def setup_method(self):\n        for cls in (Other, Stats):\n            cls.record = fake\n"),
        format!("@pytest.fixture(name=NAME)\ndef ready():\n    {alias}\n{TEST}"),
        format!("@install(Stats)\n{TEST}"),
        // A fixture named like a test, and a parameter of a nested helper.
        format!("@pytest.fixture(autouse=True)\ndef test_env():\n    {alias}\n{TEST}"),
        format!("def setup_module():\n    def swap(each):\n        install(each)\n\n    swap(Stats)\n\n{TEST}"),
        format!("import src.testing\n\nsrc.testing.stub(Stats)\n\n{TEST}"),
        in_class("    def setup_method(self):\n        self.target = Stats\n        install(self.target)\n"),
        format!("mock.patch.object(Stats, NAME, fake).start()\n\n{TEST}"),
        // A helper of the file kept as an attribute.
        in_class("    prepare = staticmethod(lambda each: install(each))\n\n    def setup_method(self):\n        self.prepare(Stats)\n"),
        format!("def hand(each):\n    install(each)\n\ndef setup_module():\n    class Kit:\n        if True:\n            go = staticmethod(hand)\n\n    Kit.go(Stats)\n\n{TEST}"),
        // A helper of another file under a name the module gives it.
        format!("install_stub = install\n\n@pytest.fixture\ndef patched():\n    install_stub(Stats)\n\n{}", TEST.replace("()", "(patched)")),
        format!("install_stub = install\n\ndef hand(each):\n    install_stub(each)\n\n@pytest.fixture\ndef patched():\n    hand(Stats)\n\n{}", TEST.replace("()", "(patched)")),
        // Writes on an object that is not the method's own.
        format!("class Kit:\n    def put(self, other, name):\n        super(Stats, other).__setattr__(name, fake)\n\n{TEST}"),
        in_class("    def setup_method(self):\n        vars(self.stats).update(self.fakes)\n"),
        format!("class Kit:\n    def put(self, each):\n        install(each)\n\nKit().put(Stats)\n\n{TEST}"),
        format!("for Stats.record in [fake]:\n    pass\n\n{TEST}"),
    ] {
        assert!(replaced(&rest)?, "{rest}");
    }
    Ok(())
}

#[test]
fn setup_that_leaves_the_method_alone_keeps_the_credit() -> Result<(), String> {
    for rest in [
        TEST.to_string(),
        format!("Stats.limit = 3\n\n{TEST}"),
        format!("CLIENT = Client(Stats)\n\n{TEST}"),
        format!("TEXT = dedent(\"Stats of record\")\n\n{TEST}"),
        format!("install(Other, limit=3)\n\n{TEST}"),
        // Built-in and library functions read or wrap the class.
        format!("NAMES = dir(Stats)\n\n{TEST}"),
        format!("from functools import partial\n\nMAKE = partial(Stats, 2)\n\n{TEST}"),
        // So does the package that defines it.
        format!("from src.registry import register\n\nregister(Stats)\n\n{TEST}"),
        in_class("    def setup_method(self):\n        self.record = 3\n"),
        // A method's writes on its own object, under names it is handed.
        format!("class Bunch:\n    def __init__(self, **kw):\n        self.__dict__.update(kw)\n        vars(self).update(kw)\n\n    def __setitem__(self, key, value):\n        self.__dict__[key] = value\n\n    def __setattr__(self, key, value):\n        super().__setattr__(key, value)\n\n{TEST}"),
        // A helper that hands its parameter on, and a call of no function of
        // this file.
        format!("def user(name):\n    return install(name)\n\n@pytest.fixture(autouse=True)\ndef ready(session):\n    query = session.query(Stats)\n    query.delete()\n\n{TEST}"),
        // A web request, not a mock.
        in_class("    def change(self, data):\n        return self.client.patch(self.url, data)\n"),
        in_class(
            "    def setup_method(self):\n        self.kit = Stats(5)\n        for name in (\"a\", \"b\"):\n            setattr(self, name, 1)\n",
        ),
        "class TestStats(Case):\n    def setUp(self):\n        self.assertIsInstance(Stats(1), Stats)\n\n    def test_record(self):\n        stats = Stats(1)\n        assert stats.record(3) == 4\n".to_string(),
        in_class(
            "    def setup_method(self):\n        for name in (\"a\", \"b\"):\n            self.__setattr__(name, True)\n",
        ),
        // A fixture this test does not name, and another test.
        format!(
            "@pytest.fixture\ndef swapped():\n    target = Stats\n    target.record = fake\n\n@pytest.mark.usefixtures(\"swapped\")\ndef test_other():\n    pass\n\n{TEST}"
        ),
        format!(
            "if True:\n    class TestOther:\n        def test_other(self):\n            target = Stats\n            target.record = fake\n\n{TEST}"
        ),
    ] {
        assert!(!replaced(&rest)?, "{rest}");
    }
    Ok(())
}

/// A stand-in that returns the changed text repeats a word of the changed line,
/// also when that line is in a function nested in the method.
#[test]
fn a_replacement_that_returns_the_changed_text_withholds() -> Result<(), String> {
    for (counter, line, indent) in [
        (
            "class Counter:\n    def state(self):\n        return \"limit exceeded\"\n",
            3,
            "        ",
        ),
        (
            "class Counter:\n    def state(self):\n        def inner():\n            return \"limit exceeded\"\n        return inner()\n",
            4,
            "            ",
        ),
    ] {
        let owners = extract_owners(Path::new("src/counter.py"), counter);
        let class = |setup: &str| -> Result<ExposureClass, String> {
            let source = format!(
                "from src.counter import Counter\nfrom tests.other import install\n\n{setup}\ndef test_state():\n    counter = Counter()\n    assert counter.state() == \"limit exceeded\"\n"
            );
            let tests = extract_tests(Path::new("tests/test_counter.py"), &source);
            classify_change_with_source(
                Path::new("src/counter.py"),
                line,
                &format!("{indent}return \"limit exceeded\""),
                Some(&format!("{indent}return \"limit reached\"")),
                &owners,
                &tests,
                Some(counter),
            )
            .map(|finding| finding.class)
            .ok_or_else(|| "the change should classify".to_string())
        };
        assert_eq!(class("")?, ExposureClass::Exposed, "{counter}");
        for setup in [
            "def setup_module():\n    target = Counter\n    target.state = lambda self: \"limit exceeded\"\n",
            "install(Counter)\n",
        ] {
            assert_eq!(
                class(setup)?,
                ExposureClass::WeaklyExposed,
                "{setup}{counter}"
            );
        }
    }
    Ok(())
}
