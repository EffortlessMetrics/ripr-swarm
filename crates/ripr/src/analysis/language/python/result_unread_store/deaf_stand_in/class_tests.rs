#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A changed argument that a stub class of the test file ignores (#23305;
//! RIPR-SPEC-0238).

use super::tests::class_of;
use crate::domain::ExposureClass;

const LINE: (&str, &str) = ("    return c.get(x)", "    return c.get(x + 1)");
const DEAF: &str = "class Stub:\n    def get(self, x):\n        return 5";

fn with_class(stub: &str, body: &str) -> Result<ExposureClass, String> {
    let source = format!("def load(c, x):\n{}\n", LINE.1);
    let head = format!("from lib import load\n\n\n{stub}");
    class_of(&source, LINE, &head, body)
}

#[test]
fn a_stub_class_that_ignores_the_argument_earns_no_credit() -> Result<(), String> {
    let inline = "assert load(Stub(), 1) == 5";
    let local = "c = Stub()\nassert load(c, 1) == 5";
    for (stub, body) in [
        (DEAF, inline),
        (DEAF, local),
        (
            "class Stub:\n    def __init__(self):\n        self.calls = 0\n\n    def get(self, x):\n        self.calls += 1\n        return 5",
            "c = Stub()\nassert load(c, 1) == 5\nassert c.calls == 1",
        ),
        (
            "class Row:\n    def value(self):\n        return 5\n\n\nclass Stub:\n    def get(self, *args, **options):\n        return Row().value()",
            inline,
        ),
        (
            "class Stub:\n    @staticmethod\n    def get(x):\n        return 5",
            inline,
        ),
        (
            "class Stub(object):\n    @classmethod\n    def get(cls, x):\n        return 5",
            inline,
        ),
        (
            "class Stub:\n    v = 1\n\n    def get(self, x):\n        return self.v",
            "c = Stub()\nc.v = 5\nassert load(c, 1) == 5",
        ),
        (
            "",
            "class Stub:\n    def get(self, x):\n        return 5\n\nassert load(Stub(), 1) == 5",
        ),
    ] {
        assert_eq!(
            with_class(stub, body)?,
            ExposureClass::WeaklyExposed,
            "{stub}\n{body}"
        );
    }
    Ok(())
}

#[test]
fn a_stub_class_that_may_read_the_argument_keeps_the_credit() -> Result<(), String> {
    let inline = "assert load(Stub(), 1) == 1";
    for (stub, body) in [
        (
            "class Stub:\n    def get(self, x):\n        return x",
            inline,
        ),
        (
            "class Stub:\n    def get(self, x):\n        self.seen = x\n        return 5",
            "c = Stub()\nassert load(c, 1) == 5\nassert c.seen == 1",
        ),
        (
            "class Stub:\n    def get(self, x):\n        return locals()[\"x\"]",
            inline,
        ),
        (
            "import sys\n\n\nclass Stub:\n    def get(self, x):\n        return sys._getframe().f_locals[\"x\"]",
            inline,
        ),
        (
            "class Stub:\n    def get(*args):\n        return args[1]",
            inline,
        ),
        // `x + 1` raises for a text.
        (DEAF, "assert load(Stub(), \"a\") == 5"),
        // One of the two calls notices.
        (
            DEAF,
            "assert load(Stub(), 1) == 5\nassert load({1: 9}, 1) == 9",
        ),
    ] {
        assert_eq!(
            with_class(stub, body)?,
            ExposureClass::Exposed,
            "{stub}\n{body}"
        );
    }
    Ok(())
}

/// Places that a walk over a function's expressions easily leaves out.
#[test]
fn an_argument_read_in_a_corner_of_the_stub_keeps_the_credit() -> Result<(), String> {
    for body in [
        "return (lambda j=x: j)()",
        "return (lambda *, j=x: j)()",
        "match 1:\n    case _ if x == 2:\n        return 5\nreturn 6",
        "match 2:\n    case x.real:\n        return 5\nreturn 6",
        "match [2]:\n    case [x.real]:\n        return 5\nreturn 6",
        "def q(a: x): ...\nreturn q.__annotations__[\"a\"]",
        "try:\n    raise KeyError\nexcept x as error:\n    return 5",
    ] {
        let stub = format!(
            "class Stub:\n    def get(self, x):\n        {}",
            body.replace('\n', "\n        ")
        );
        let inline = "assert load(Stub(), 1) == 5";
        assert_eq!(with_class(&stub, inline)?, ExposureClass::Exposed, "{body}");
        let local = format!(
            "def get(x):\n    {}\n\nassert load(get, 1) == 5",
            body.replace('\n', "\n    ")
        );
        let source = "def load(get, x):\n    return get(x + 1)\n";
        assert_eq!(
            class_of(
                source,
                ("    return get(x)", "    return get(x + 1)"),
                "from lib import load",
                &local
            )?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_method_that_may_be_replaced_keeps_the_credit() -> Result<(), String> {
    let inline = "assert load(Stub(), 1) == 1";
    for (stub, body) in [
        (
            "class Stub:\n    def __init__(self):\n        self.get = lambda x: x\n\n    def get(self, x):\n        return 5",
            inline,
        ),
        (
            "class Stub:\n    def __getattribute__(self, name):\n        return lambda x: x\n\n    def get(self, x):\n        return 5",
            inline,
        ),
        (
            "def same(method):\n    return lambda self, x: x\n\n\nclass Stub:\n    @same\n    def get(self, x):\n        return 5",
            inline,
        ),
        (
            "class Stub:\n    def get(self, x):\n        return 5\n\n\nStub.get = lambda self, x: x",
            inline,
        ),
        (
            "class Stub:\n    def get(self, x):\n        return 5\n\n    def get(self, x):\n        return x",
            inline,
        ),
        (
            DEAF,
            "c = Stub()\nc.get = lambda x: x\nassert load(c, 1) == 1",
        ),
        (
            "class Stub:\n    def get(self, x):\n        return 5\n\n\ndef prepare(c):\n    setattr(c, \"get\", lambda x: x)",
            "c = Stub()\nprepare(c)\nassert load(c, 1) == 1",
        ),
        (
            "class Stub:\n    def get(self, x):\n        return 5\n\n\nexec(\"Stub.get = lambda self, x: x\")",
            inline,
        ),
        (
            "class Real:\n    def get(self, x):\n        return x\n\n\nclass Stub:\n    def get(self, x):\n        return 5",
            "Stub = Real\nassert load(Stub(), 1) == 1",
        ),
    ] {
        assert_eq!(
            with_class(stub, body)?,
            ExposureClass::Exposed,
            "{stub}\n{body}"
        );
    }
    Ok(())
}
