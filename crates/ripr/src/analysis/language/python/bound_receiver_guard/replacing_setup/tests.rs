//! #22176: the bound-receiver credit is withheld when code the test file runs
//! before the test may replace the method.
use super::super::super::classify::classify_change_with_source;
use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::setup_replaces_owner;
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
    let replaced = setup_replaces_owner(test, owner);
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

const PRICES: &str = "RATE = 3\n\n\ndef price(value):\n    return value + 2\n\n\nclass Stats:\n    def record(self, value):\n        self.total = value + 2\n";

/// Whether the edit on `line` of `PRICES`, from `+ 1`, is credited by the test
/// `test_it` of a test file that ends with `rest`.
fn credited(line: usize, rest: &str) -> Result<bool, String> {
    let owners = extract_owners(Path::new("src/prices.py"), PRICES);
    let source = format!(
        "import pytest\nimport src.prices\nfrom src import orders, prices\nfrom src.prices import Stats\nfrom tests.other import install\n\nfake = lambda *args: 5\n\n\n{rest}"
    );
    let tests: Vec<_> = extract_tests(Path::new("tests/test_prices.py"), &source)
        .into_iter()
        .filter(|test| test.name == "test_it")
        .collect();
    if tests.len() != 1 {
        return Err(format!("expected one test_it in {rest}"));
    }
    let written = PRICES.lines().nth(line - 1).ok_or("no such line")?;
    let finding = classify_change_with_source(
        Path::new("src/prices.py"),
        line,
        written,
        Some(&written.replace("+ 2", "+ 1")),
        &owners,
        &tests,
        Some(PRICES),
    )
    .ok_or("the change should classify")?;
    Ok(finding.class == ExposureClass::Exposed)
}

const PRICE_TEST: &str = "def test_it():\n    assert prices.price(3) == 5\n";
const FIELD_TEST: &str =
    "def test_it():\n    stats = Stats()\n    stats.record(3)\n    assert stats.total == 5\n";

/// #22236: a function replaced on its module, by a write whose object the test
/// file names some other way, or by a function that is handed the module.
#[test]
fn a_function_replaced_on_its_module_withholds() -> Result<(), String> {
    assert!(credited(5, PRICE_TEST)?);
    for setup in [
        "target = prices\ntarget.price = fake\n",
        "target = src.prices\ntarget.price = fake\n",
        "for each in [prices]:\n    each.price = fake\n",
        "class Kit:\n    pass\n\n\nKit.target = prices\nKit.target.price = fake\n",
        "@pytest.fixture(autouse=True)\ndef swapped():\n    target = prices\n    target.price = fake\n",
        "@pytest.fixture(autouse=True)\ndef swapped(request):\n    request.prices = prices\n    request.prices.price = fake\n",
        // Through a parameter of a helper of the file.
        "def swap(module):\n    module.price = fake\n\n\nswap(prices)\n",
        "def swap(module, name):\n    setattr(module, name, fake)\n\n\nswap(prices, \"price\")\n",
        "def swap(module):\n    pytest.MonkeyPatch().setattr(target=module, name=\"price\", value=fake)\n\n\nswap(prices)\n",
        "from unittest import mock\n\n\ndef swap(module):\n    mock.patch.dict(module.__dict__, {\"price\": fake}).start()\n\n\nswap(prices)\n",
        "from unittest import mock\n\n\ndef swap(module):\n    mock.patch.dict(module.__dict__, price=fake).start()\n\n\nswap(prices)\n",
        "def bridge(module):\n    install(module)\n\n\nbridge(prices)\n",
        "bridge = lambda module: install(module)\nbridge(prices)\n",
        "def str(module):\n    module.price = fake\n\n\nstr(prices)\n",
        "import src.prices as src\n\n\ndef swap(module):\n    module.price = fake\n\n\nswap(src)\n",
        "class Base:\n    module = prices\n\n    def setup_method(self):\n        self.module.price = fake\n",
        // On the imported name, where the fixture rules do not look.
        "def swap():\n    prices.price = fake\n\n\nswap()\n",
        "def swap():\n    prices.price = fake\n\n\n@pytest.fixture(autouse=True)\ndef swapped():\n    swap()\n",
        "class Base:\n    prices.price = fake\n",
        "def setup_prices():\n    prices.price = fake\n\n\nsetup_prices()\n",
        // In a string.
        "from unittest import mock\n\n\ndef swap():\n    mock.patch(\"src.prices.price\", fake).start()\n\n\nswap()\n",
        "from unittest import mock\n\n\ndef swap():\n    mock.patch.multiple(\"src.prices\", price=fake).start()\n\n\nswap()\n",
        "from unittest import mock\n\nTARGET = \"src.prices.price\"\n\n\ndef swap():\n    mock.patch(TARGET, fake).start()\n\n\nswap()\n",
        // Under a second name of the module.
        "import src.prices as second\n\nsecond.price = fake\n",
        // By a helper that hands the module to a method or a constructor.
        "class Kit:\n    def setup_method(self):\n        self.install(prices)\n\n    def install(self, module):\n        self.swap(module)\n\n    def swap(self, module):\n        module.price = fake\n",
        "class Kit:\n    def __init__(self, module):\n        module.price = fake\n\n\ndef swap(module):\n    Kit(module)\n\n\nswap(prices)\n",
        "class Base:\n    def __init__(self, module):\n        module.price = fake\n\n\nclass Kit(Base):\n    def __enter__(self):\n        return self\n\n\nwith Kit(prices):\n    pass\n",
        // A name of the module, read inside a function that reuses it.
        "row = prices\n\n\ndef swap(row=row):\n    row.price = fake\n\n\nswap()\n",
        "row = prices\n\n\ndef swap():\n    row.price = fake\n    return lambda row: row\n\n\nswap()\n",
        "for each in sorted([prices], key=str):\n    each.price = fake\n",
        // By a function of another test file.
        "install(prices)\n",
        "install(src.prices, price=fake)\n",
        "@pytest.fixture(autouse=True)\ndef swapped():\n    install(prices)\n",
    ] {
        assert!(
            !credited(5, &format!("{setup}\n\n{PRICE_TEST}"))?,
            "{setup}"
        );
    }
    Ok(())
}

/// #22236: other objects have an attribute of the function's name too.
#[test]
fn a_write_on_another_object_leaves_the_function_alone() -> Result<(), String> {
    for setup in [
        "order = orders.Order()\norder.price = 3\n",
        "@pytest.fixture(autouse=True)\ndef order():\n    order = make()\n    order.price = 3\n",
        "class Order:\n    def __init__(self, **fields):\n        self.__dict__.update(fields)\n",
        "@pytest.fixture\ndef order():\n    order = make()\n    for name in [\"a\"]:\n        setattr(order, name, 1)\n    return order\n",
        "def fill(order):\n    order.price = 3\n\n\nfill(make())\n",
        // For the tests of another class only.
        "class TestOther:\n    def setup_method(self):\n        self.kept = prices.price\n        prices.price = fake\n\n    def teardown_method(self):\n        prices.price = self.kept\n\n    def test_other(self):\n        assert prices.price(1) == 5\n",
        "class TestOther:\n    def setup_method(self):\n        self.mod = prices\n\n    def teardown_method(self):\n        self.mod.price = self.kept\n",
        "for item in prices.catalog():\n    item.price = 3\n",
        "class Cart:\n    def __init__(self):\n        self.prices = make()\n        self.prices.price = 3\n",
        // One helper writes on what it is handed, another is handed the module.
        "def fill(order):\n    order.price = 3\n\n\ndef log(module):\n    return module.__name__\n\n\nlog(prices)\n",
        "def swap():\n    pytest.MonkeyPatch().setattr(\"src.orders.price\", fake)\n\n\nswap()\n",
        // Two helpers use one name for different objects.
        "def fill():\n    module = make()\n    module.price = 3\n\n\ndef log():\n    module = prices\n    return module.__name__\n\n\nfill()\nlog()\n",
        "def fill(order):\n    order.price = 3\n\n\nlabel = str(prices)\n",
        "for item in build(prices):\n    item.price = 3\n",
        // Put back after the test.
        "def restore():\n    prices.price = kept\n\n\nclass Kit:\n    def teardown_method(self):\n        restore()\n",
        "TARGET = \"src.prices.price\"\n\n\nclass TestOther:\n    @pytest.fixture(autouse=True)\n    def swapped(self):\n        pytest.MonkeyPatch().setattr(TARGET, fake)\n\n    def test_other(self):\n        assert prices.price(1) == 5\n",
        "from unittest import mock\n\n\n@mock.patch(\"src.prices.price\", fake)\nclass TestOther:\n    def test_other(self):\n        assert prices.price(1) == 5\n",
        // The package, not the module, and a module of the tests.
        "target = src\ntarget.price = fake\n",
        "from . import prices as samples\n\ntarget = samples\ntarget.price = fake\n",
        // The name is a value.
        "def mark(module):\n    setattr(module, \"label\", \"price\")\n\n\nmark(prices)\n",
        // A file named like the module.
        "@pytest.fixture(autouse=True)\ndef rows():\n    install(\"prices.json\")\n",
        // Another function of the module, and another module.
        "target = prices\ntarget.tax = fake\n",
        "install(orders)\n",
    ] {
        assert!(credited(5, &format!("{setup}\n\n{PRICE_TEST}"))?, "{setup}");
    }
    Ok(())
}

/// #22236: the stand-in stores the field the test reads.
#[test]
fn a_field_stored_by_a_stand_in_withholds() -> Result<(), String> {
    assert!(credited(10, FIELD_TEST)?);
    for setup in [
        "def put(self, value):\n    self.total = 5\n\n\nStats.record = put\n",
        "@pytest.fixture(autouse=True)\ndef swapped():\n    target = Stats\n    target.record = fake\n",
        "install(Stats)\n",
    ] {
        assert!(
            !credited(10, &format!("{setup}\n\n{FIELD_TEST}"))?,
            "{setup}"
        );
    }
    // Under a computed name, on the class or on an object that cannot be it.
    let each = "def fill(target, data):\n    for name in data:\n        setattr(target, name, 5)\n";
    assert!(!credited(
        10,
        &format!("{each}\n\nfill(Stats, [\"record\"])\n\n\n{FIELD_TEST}")
    )?);
    assert!(!credited(
        10,
        &format!("for name in [\"record\"]:\n    setattr(Stats, name, fake)\n\n\n{FIELD_TEST}")
    )?);
    for setup in [
        "def swap(name):\n    setattr(prices.Stats, name, fake)\n\n\nswap(\"record\")\n",
        "def swap(module, name):\n    setattr(module.Stats, name, fake)\n\n\nswap(prices, \"record\")\n",
        "def swap(name):\n    setattr(Stats().__class__, name, fake)\n\n\nswap(\"record\")\n",
    ] {
        assert!(
            !credited(10, &format!("{setup}\n\n{FIELD_TEST}"))?,
            "{setup}"
        );
    }
    for unrelated in [
        "@pytest.fixture(autouse=True)\ndef total():\n    make().total = 5\n",
        "def build(**data):\n    order = orders.Order()\n    for name, value in data.items():\n        setattr(order, name, value)\n    return order\n\n\nORDER = build(a=1)\n",
    ] {
        assert!(
            credited(10, &format!("{unrelated}\n\n{FIELD_TEST}"))?,
            "{unrelated}"
        );
    }
    Ok(())
}
