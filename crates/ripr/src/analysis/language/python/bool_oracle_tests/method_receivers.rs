//! A bare boolean assertion on a method of a provably constructed receiver
//! (#18687), and the receivers that must stay smoke.

use super::*;

const PATH_OWNER: &str = "class P():\n    def __init__(self, at):\n        self.at = at\n\n    def is_dir(self) -> bool:\n        return not self.at or self.at.endswith(\"/\")\n\n    def name(self):\n        return self.at\n";

fn tests_in(body: &[&str]) -> String {
    let lines: String = body.iter().map(|line| format!("    {line}\n")).collect();
    format!("from src.rules import P\n\n\ndef test_dir():\n{lines}")
}

fn tests_with_params(params: &str, body: &[&str]) -> String {
    let lines: String = body.iter().map(|line| format!("    {line}\n")).collect();
    format!("from src.rules import P\n\n\ndef test_dir({params}):\n{lines}")
}

#[test]
fn given_an_inline_constructor_receiver_then_bare_and_negated_asserts_are_exact_pins() {
    let source = tests_in(&["assert P(\"\").is_dir()", "assert not P(\"a\").is_dir()"]);
    let owners = extract_owners(Path::new(RULES), PATH_OWNER);
    let mut tests = extract_tests(Path::new(TESTS_PATH), &source);
    assert_eq!(tests[0].assertions.len(), 2);
    credit(&mut tests, &owners, PATH_OWNER, &source);

    let gates: Vec<_> = tests[0]
        .assertions
        .iter()
        .map(|assertion| assertion.gate_text.as_str())
        .collect();
    assert_eq!(
        gates,
        vec![
            "assert P(\"\").is_dir() == True",
            "assert P(\"a\").is_dir() == False"
        ]
    );
    assert!(
        tests[0]
            .assertions
            .iter()
            .all(|assertion| assertion.oracle_strength == OracleStrength::Strong)
    );
}

#[test]
fn given_a_local_bound_once_to_a_constructor_then_the_assert_is_an_exact_pin() {
    for body in [
        vec!["p = P(\"\")", "assert p.is_dir()"],
        vec!["p = P(\"\")", "assert not p.is_dir()"],
        vec!["p = P(\"x\")", "if True:", "    assert not p.is_dir()"],
    ] {
        let strengths = credited_strengths(PATH_OWNER, &tests_in(&body));
        assert_eq!(strengths, vec![OracleStrength::Strong], "{body:?}");
    }
}

#[test]
fn given_a_receiver_that_is_not_provably_the_class_then_the_assert_stays_smoke() {
    for (params, body) in [
        // A fixture or parameter may be any type (pathlib's `tmp_path`).
        ("tmp_path", vec!["assert tmp_path.is_dir()"]),
        ("p", vec!["assert p.is_dir()"]),
        ("", vec!["assert self.is_dir()"]),
        ("", vec!["assert P.make(\"\").is_dir()"]),
        ("", vec!["assert make_p(\"\").is_dir()"]),
        ("", vec!["assert pkg.P(\"\").is_dir()"]),
        // Rebound, looped, walrus, deleted or augmented locals.
        ("", vec!["p = P(\"\")", "p = P(\"a\")", "assert p.is_dir()"]),
        ("", vec!["p = make_p()", "assert p.is_dir()"]),
        ("", vec!["assert p.is_dir()", "p = P(\"\")"]),
        ("", vec!["for p in [P(\"\")]:", "    assert p.is_dir()"]),
        ("", vec!["p = P(\"\")", "del p", "assert p.is_dir()"]),
        ("", vec!["p = P(\"\")", "p += 1", "assert p.is_dir()"]),
        ("", vec!["(p := P(\"\"))", "assert p.is_dir()"]),
        (
            "",
            vec!["p = P(\"\")", "p.__class__ = Other", "assert p.is_dir()"],
        ),
        ("p", vec!["p = P(\"\")", "assert p.is_dir()"]),
        (
            "",
            vec![
                "p = P(\"\")",
                "def inner():",
                "    p = P(\"a\")",
                "assert p.is_dir()",
            ],
        ),
    ] {
        let source = tests_with_params(params, &body);
        let strengths = credited_strengths(PATH_OWNER, &source);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{source}");
    }
}

#[test]
fn given_a_method_without_a_provable_bool_return_then_the_assert_stays_smoke() {
    let source = tests_in(&["assert P(\"a\").name()", "assert not P(\"\").name()"]);
    assert_eq!(
        credited_strengths(PATH_OWNER, &source),
        vec![OracleStrength::Smoke; 2]
    );
    for method in [
        "    @property\n    def is_dir(self):\n        return not self.at\n",
        "    @staticmethod\n    def is_dir(at):\n        return not at\n",
        "    async def is_dir(self):\n        return not self.at\n",
        "    def is_dir(self):\n        yield not self.at\n",
        "    def is_dir(self, *rest):\n        return not self.at\n",
        "    def is_dir(self):\n        return self.at and self.at.endswith(\"/\")\n",
        "    def is_dir(self):\n        return self.helper().endswith(\"/\")\n",
        "    def is_dir(self):\n        return not self.at\n\n    is_dir = None\n",
        "    def is_dir(self):\n        return not self.at\n\n    def is_dir(self):\n        return 1\n",
    ] {
        let owner = format!("class P():\n{method}");
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{owner}");
    }
}

#[test]
fn given_a_provable_bool_method_form_then_the_assert_is_an_exact_pin() {
    for method in [
        "    def is_dir(self) -> bool:\n        return self.lookup()\n",
        "    def is_dir(self):\n        return self.at == \"\"\n",
        "    def is_dir(self) -> bool:\n        return self.at.startswith(\"/\") and self.at.isalpha()\n",
        "    def is_dir(self):\n        return \"abc\".startswith(\"a\")\n",
        "    def is_dir(self):\n        return isinstance(self.at, str)\n",
        "    def is_dir(self):\n        \"\"\"Doc.\"\"\"\n        return True\n",
    ] {
        let owner = format!("class P():\n{method}");
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Strong], "{owner}");
    }
}

#[test]
fn given_a_string_predicate_on_self_in_a_method_then_the_assert_stays_smoke() {
    // `__init__` or a later write may set `self.at` to anything with an
    // `endswith`/`isdigit` of its own.
    for method in [
        "    def is_dir(self):\n        return not self.at or self.at.endswith(\"/\")\n",
        "    def is_dir(self):\n        return self.at.endswith(\"/\")\n",
        "    def is_dir(this):\n        return this.at.parent.isdigit()\n",
        "    def is_dir(self):\n        return self.at.startswith(\"/\") and self.at.isalpha()\n",
    ] {
        let owner =
            format!("class P():\n    def __init__(self, at):\n        self.at = at\n\n{method}");
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{owner}");
    }
    // A parameter holds whatever the assertion passes: `p.is_dir(123)` raises
    // AttributeError whatever the return reads, so it is no exact pin.
    let owner = "class P():\n    def __init__(self, at):\n        self.at = at\n\n    def is_dir(self, suffix):\n        return suffix.startswith(\"/x\")\n";
    for body in [
        &["assert P(\"\").is_dir(123)"][..],
        &["p = P(\"\")", "assert p.is_dir(123)"][..],
        &["assert P(\"\").is_dir(\"/x\")"][..],
    ] {
        let strengths = credited_strengths(owner, &tests_in(body));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{body:?}");
    }
}

#[test]
fn given_a_non_literal_constructor_argument_then_the_assert_stays_smoke() {
    for body in [
        vec!["assert P(FakeAt()).is_dir()"],
        vec!["assert P(make()).is_dir()"],
        vec!["assert P(at).is_dir()"],
        vec!["assert P(*args).is_dir()"],
        vec!["assert P(at=FakeAt()).is_dir()"],
        vec!["assert P(**kwargs).is_dir()"],
        vec!["assert P(\"\", [1]).is_dir()"],
        vec!["assert not P(FakeAt()).is_dir()"],
        vec!["p = P(FakeAt())", "assert p.is_dir()"],
        vec!["p = P(at=FakeAt())", "assert not p.is_dir()"],
        vec!["p = P(*args)", "assert p.is_dir()"],
    ] {
        let strengths = credited_strengths(PATH_OWNER, &tests_in(&body));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{body:?}");
    }
    for body in [
        vec!["assert P(at=\"\").is_dir()"],
        vec!["assert P(-1, None, True, \"a\", 2.5).is_dir()"],
        vec!["p = P(at=\"\")", "assert p.is_dir()"],
    ] {
        let strengths = credited_strengths(PATH_OWNER, &tests_in(&body));
        assert_eq!(strengths, vec![OracleStrength::Strong], "{body:?}");
    }
}

#[test]
fn given_an_attribute_write_on_the_local_then_the_assert_stays_smoke() {
    for write in [
        "p.at = FakeAt()",
        "p.at += \"x\"",
        "p.at: str = \"x\"",
        "p.is_dir = lambda: False",
        "p.at.parent = 1",
        "p.items[0] = 1",
        "p.a, other = 1, 2",
        "[p.a, other] = 1, 2",
        "del p.at",
        "for p.at in [1]:\n        pass",
        "with ctx() as p.at:\n        pass",
        "if cond:\n        p.at = 1",
        "try:\n        p.at = 1\n    except Exception:\n        pass",
    ] {
        for order in [true, false] {
            let (first, second) = if order {
                ("p = P(\"\")", write)
            } else {
                (write, "p = P(\"\")")
            };
            // The write after construction (and before it, which would not
            // even bind) both refuse.
            let source = format!(
                "from src.rules import P\n\n\ndef test_dir():\n    {first}\n    {second}\n    assert p.is_dir()\n"
            );
            let strengths = credited_strengths(PATH_OWNER, &source);
            assert_eq!(strengths, vec![OracleStrength::Smoke], "{source}");
        }
    }
    // A write to another local's attribute is not the receiver's.
    let source = tests_in(&["p = P(\"\")", "other.at = 1", "assert p.is_dir()"]);
    assert_eq!(
        credited_strengths(PATH_OWNER, &source),
        vec![OracleStrength::Strong]
    );
}

#[test]
fn given_a_replaced_method_in_the_owner_module_then_the_assert_stays_smoke() {
    for tail in [
        "\n\nP.is_dir = lambda self: False\n",
        "\n\nAlias = P\nAlias.is_dir = lambda self: False\n",
        "\n\nsetattr(P, \"is_dir\", lambda self: False)\n",
        "\n\ndel P.is_dir\n",
        "\n\nimport sys\nif sys.version_info < (4,):\n    P.is_dir = lambda self: False\n",
        "\n\ntry:\n    pass\nexcept ImportError:\n    P.is_dir = lambda self: False\n",
        "\n\ndef patch():\n    P.is_dir = lambda self: False\n",
        "\n\nfor _ in range(1):\n    other.is_dir = None\n",
        "\n\nwith ctx():\n    P.is_dir += 1\n",
    ] {
        let owner = format!("{PATH_OWNER}{tail}");
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{owner}");
    }
    // An instance attribute named like the method shadows it too.
    let owner = PATH_OWNER.replace("self.at = at", "self.is_dir = at");
    assert_eq!(
        credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"])),
        vec![OracleStrength::Smoke],
        "{owner}"
    );
    // A write to another attribute name leaves the credit.
    let owner = format!("{PATH_OWNER}\n\nother.other = 1\n");
    assert_eq!(
        credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"])),
        vec![OracleStrength::Strong]
    );
}

#[test]
fn given_a_base_class_then_the_assert_stays_smoke() {
    for header in [
        "class P(Base):",
        "class P(Base, object):",
        "class P(object, Base):",
        "class P(pkg.Base):",
        "class P(make_base()):",
        "class P(*bases):",
    ] {
        let owner = PATH_OWNER.replacen("class P():", header, 1);
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{owner}");
    }
    let owner = PATH_OWNER.replacen("class P():", "class P(object):", 1);
    assert_eq!(
        credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"])),
        vec![OracleStrength::Strong]
    );
    let owner = PATH_OWNER.replacen("class P():", "class P(metaclass=Meta):", 1);
    assert_eq!(
        credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"])),
        vec![OracleStrength::Smoke]
    );
}

#[test]
fn given_a_class_defined_in_the_test_file_then_the_assert_stays_smoke() {
    // Repo mode never takes an owner from a test file, and the class's own
    // `def` binds the method name there: the credit route does not exist.
    let source = format!("{PATH_OWNER}\n\ndef test_dir():\n    assert P(\"\").is_dir()\n");
    let owners = extract_owners(Path::new(TESTS_PATH), &source);
    let mut tests = extract_tests(Path::new(TESTS_PATH), &source);
    credit(&mut tests, &owners, &source, &source);
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Smoke
    );
}

#[test]
fn given_a_rebound_builtin_predicate_then_the_assert_stays_smoke() {
    let owner = "def isinstance(a, b):\n    return a\n\n\nclass P():\n    def is_dir(self):\n        return isinstance(self.at, str)\n";
    let strengths = credited_strengths(owner, &tests_in(&["assert P(\"\").is_dir()"]));
    assert_eq!(strengths, vec![OracleStrength::Smoke]);
}

#[test]
fn given_a_builtin_predicate_rebound_by_a_named_expression_then_the_assert_stays_smoke() {
    let class = "class P():\n    def is_dir(self):\n        return isinstance(self.at, str)\n";
    let tests = tests_in(&["assert P(\"\").is_dir()"]);
    // Positive control: the unshadowed builtin reads as a bool.
    assert_eq!(
        credited_strengths(class, &tests),
        vec![OracleStrength::Strong]
    );
    // `:=` binds in the module scope from an `if` condition, a `while`
    // condition or a plain expression statement, and may sit behind a
    // backslash continuation.
    for prefix in [
        "if (isinstance := lambda a, b: \"ready\"):\n    pass\n",
        "while (isinstance := None):\n    pass\n",
        "(isinstance := lambda a, b: \"ready\")\n",
        "if (isinstance \\\n        := lambda a, b: \"ready\"):\n    pass\n",
    ] {
        let owner = format!("{prefix}\n\n{class}");
        assert_eq!(
            credited_strengths(&owner, &tests),
            vec![OracleStrength::Smoke],
            "{owner}"
        );
    }
}

#[test]
fn given_an_ambiguous_or_foreign_class_then_the_assert_stays_smoke() {
    // Two classes define the method, only one is imported: the import decides.
    let two =
        format!("{PATH_OWNER}\n\nclass Q():\n    def is_dir(self):\n        return self.at\n");
    assert_eq!(
        credited_strengths(&two, &tests_in(&["assert P(\"\").is_dir()"])),
        vec![OracleStrength::Strong]
    );
    let source = "from src.rules import Q\n\n\ndef test_dir():\n    assert Q(\"\").is_dir()\n";
    assert_eq!(
        credited_strengths(&two, source),
        vec![OracleStrength::Smoke]
    );
    // A class twice defined in the module, a class import from elsewhere, a
    // decorated class or a construction hook.
    for owner in [
        format!("{PATH_OWNER}\n\nclass P():\n    pass\n"),
        format!("@wrap\n{PATH_OWNER}"),
        format!("{PATH_OWNER}\n    def __new__(cls, at):\n        return other\n"),
    ] {
        assert_eq!(
            credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"])),
            vec![OracleStrength::Smoke],
            "{owner}"
        );
    }
    let foreign = "from elsewhere import P\n\n\ndef test_dir():\n    assert P(\"\").is_dir()\n";
    assert_eq!(
        credited_strengths(PATH_OWNER, foreign),
        vec![OracleStrength::Smoke]
    );
}

#[test]
fn given_a_test_that_patches_the_class_or_method_then_the_assert_stays_smoke() {
    for prelude in [
        "from unittest import mock\n\n\n@mock.patch.object(P, \"is_dir\", return_value=False)\n",
        "import pytest\n\n\n@pytest.fixture\ndef patched(monkeypatch):\n    monkeypatch.setattr(P, \"is_dir\", lambda self: False)\n\n\n",
        "P.is_dir = lambda self: False\n\n\n",
    ] {
        let source = format!(
            "from src.rules import P\n{prelude}def test_dir():\n    assert P(\"\").is_dir()\n"
        );
        let strengths = credited_strengths(PATH_OWNER, &source);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{source}");
    }
}

#[test]
fn given_a_credited_method_assert_then_the_changed_return_is_exposed() -> Result<(), String> {
    let source = tests_in(&["assert P(\"\").is_dir()"]);
    let owners = extract_owners(Path::new(RULES), PATH_OWNER);
    let mut tests = extract_tests(Path::new(TESTS_PATH), &source);
    credit(&mut tests, &owners, PATH_OWNER, &source);
    let finding = classify_change(
        Path::new(RULES),
        6,
        "        return self.at.endswith(\"/\")",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the changed method".to_string())?;

    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn given_a_class_rewrite_outside_the_class_body_then_the_assert_stays_smoke() {
    for tail in [
        // A construction hook or `__init__` swapped after the class body.
        "\n\ndef _new(cls, *rest):\n    return object.__new__(cls)\n\n\nP.__new__ = _new\n",
        "\n\ndef _init(self, at):\n    self.at = at\n\n\nP.__init__ = _init\n",
        "\n\nAlias = P\nAlias.__new__ = None\n",
        "\n\nobject.__setattr__(P, \"x\", 1)\n",
        "\n\nP.__dict__\n",
    ] {
        let owner = format!("{PATH_OWNER}{tail}");
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{owner}");
    }
}

#[test]
fn given_a_class_rewrite_in_the_test_file_outside_the_test_then_the_assert_stays_smoke() {
    for prelude in [
        "def _init(self, at):\n    self.at = at\n\n\nP.__init__ = _init\n",
        "def _new(cls, *rest):\n    return object.__new__(cls)\n\n\nP.__new__ = _new\n",
        "def swap(o):\n    o.__class__ = Q\n",
        "Q = P\nQ.__new__ = None\n",
    ] {
        let source = format!(
            "from src.rules import P\n\n\n{prelude}\n\ndef test_dir():\n    assert P(\"\").is_dir()\n"
        );
        let strengths = credited_strengths(PATH_OWNER, &source);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{source}");
    }
    let source = "from src.rules import P\n\n\ndef swap(o):\n    o.__class__ = Q\n\n\ndef test_dir():\n    p = P(\"\")\n    swap(p)\n    assert p.is_dir()\n";
    assert_eq!(
        credited_strengths(PATH_OWNER, source),
        vec![OracleStrength::Smoke]
    );
}

#[test]
fn given_an_init_that_does_more_than_store_plain_values_then_the_assert_stays_smoke() {
    let check = |init: &str| {
        let owner = format!(
            "class P():\n{init}\n    def is_dir(self) -> bool:\n        return self.at == \"\"\n"
        );
        credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]))
    };
    for init in [
        "    def __init__(self, at):\n        fix(self)\n        self.at = at\n",
        "    def __init__(self, at):\n        super().__init__()\n        self.at = at\n",
        "    def __init__(self, at):\n        if at:\n            self.at = at\n",
        "    def __init__(self, at):\n        self.at = at.strip()\n",
        "    def __init__(self, at):\n        other = at\n        self.at = other\n",
        "    def __init__(self, at):\n        self.at, self.b = at, 1\n",
        "    def __init__(self, at):\n        self.__class__ = Q\n",
        "    @helper\n    def __init__(self, at):\n        self.at = at\n",
        "    __init__ = make_init()\n",
    ] {
        assert_eq!(check(init), vec![OracleStrength::Smoke], "{init}");
    }
    for init in [
        "    def __init__(self, at):\n        self.at = at\n",
        "    def __init__(self, at):\n        \"\"\"Doc.\"\"\"\n        self.at = at\n        self.n: int = 0\n        self.flag = None\n",
        "",
    ] {
        assert_eq!(check(init), vec![OracleStrength::Strong], "{init}");
    }
}

#[test]
fn given_a_package_init_that_rewrites_the_class_then_the_assert_stays_smoke() {
    let tests_source = tests_in(&["assert P(\"\").is_dir()"]);
    let owners = extract_owners(Path::new(RULES), PATH_OWNER);
    let strength_with = |package_init: Option<&str>| {
        let mut tests = extract_tests(Path::new(TESTS_PATH), &tests_source);
        bool_oracle::credit_bare_bool_asserts(&mut tests, &owners, |path| {
            if path == Path::new(TESTS_PATH) {
                Some(tests_source.as_str())
            } else if path == Path::new(RULES) {
                Some(PATH_OWNER)
            } else if path == Path::new("src/__init__.py") {
                package_init
            } else {
                None
            }
        });
        tests[0].assertions[0].oracle_strength.clone()
    };
    assert_eq!(strength_with(None), OracleStrength::Strong);
    assert_eq!(
        strength_with(Some("from .rules import P\n")),
        OracleStrength::Strong
    );
    for init in [
        "from .rules import P\nP.is_dir = lambda self: False\n",
        "from .rules import P\nP.__new__ = None\n",
        "from .rules import P\nsetattr(P, \"is_dir\", None)\n",
        // The module's export is rebound: `from src.rules import P` then
        // reaches the replacement, not the class the owner defines.
        "from . import rules\n\n\nclass Replacement:\n    def is_dir(self):\n        return True\n\n\nrules.P = Replacement\n",
        "from . import rules as impl\nimpl.P = object\n",
        "import src.rules\nsrc.rules.P = object\n",
        "from . import rules\ndel rules.P\n",
    ] {
        assert_eq!(strength_with(Some(init)), OracleStrength::Smoke, "{init}");
    }
}

#[test]
fn given_a_namespace_subpackage_then_the_enclosing_package_init_is_still_read() {
    const OWNER_FILE: &str = "src/ns/rules.py";
    let tests_source =
        "from src.ns.rules import P\n\n\ndef test_dir():\n    assert P(\"\").is_dir()\n";
    let owners = extract_owners(Path::new(OWNER_FILE), PATH_OWNER);
    // `src/ns/` has no `__init__.py`; `src/` and the root may have one.
    let strength_with = |init_path: &str, package_init: Option<&str>| {
        let mut tests = extract_tests(Path::new(TESTS_PATH), tests_source);
        bool_oracle::credit_bare_bool_asserts(&mut tests, &owners, |path| {
            if path == Path::new(TESTS_PATH) {
                Some(tests_source)
            } else if path == Path::new(OWNER_FILE) {
                Some(PATH_OWNER)
            } else if path == Path::new(init_path) {
                package_init
            } else {
                None
            }
        });
        tests[0].assertions[0].oracle_strength.clone()
    };
    // A gap without a rewrite keeps the credit.
    assert_eq!(
        strength_with("src/__init__.py", None),
        OracleStrength::Strong
    );
    assert_eq!(
        strength_with("src/__init__.py", Some("from .ns.rules import P\n")),
        OracleStrength::Strong
    );
    let rewrite = "from .ns.rules import P\nP.is_dir = lambda self: True\n";
    for init_path in ["src/__init__.py", "__init__.py"] {
        assert_eq!(
            strength_with(init_path, Some(rewrite)),
            OracleStrength::Smoke,
            "{init_path}"
        );
    }
    // An initializer that does not parse is not trusted.
    assert_eq!(
        strength_with("src/__init__.py", Some("def (:\n")),
        OracleStrength::Smoke
    );
}

#[test]
fn given_a_receiver_local_used_beyond_direct_asserts_then_the_assert_stays_smoke() {
    for extra in [
        "q = p",
        "q = [p]",
        "q = (p, 1)",
        "helper(p)",
        "x = p.at",
        "p.reset()",
        "x = p.is_dir()",
        "print(f\"{p}\")",
        "assert p.is_dir() and p.is_dir()",
        // An assert on another method runs that method on the receiver first.
        "assert p.name()",
        "assert not p.name()",
    ] {
        let source = tests_in(&["p = P(\"\")", extra, "assert p.is_dir()"]);
        let strengths = credited_strengths(PATH_OWNER, &source);
        assert_eq!(strengths.last(), Some(&OracleStrength::Smoke), "{source}");
    }
    // Repeated direct asserts on the local are all its own receiver uses.
    let source = tests_in(&["p = P(\"\")", "assert p.is_dir()", "assert not p.is_dir()"]);
    assert_eq!(
        credited_strengths(PATH_OWNER, &source),
        vec![OracleStrength::Strong; 2]
    );
}

#[test]
fn given_a_class_attribute_write_then_the_assert_stays_smoke() {
    let assert_dir = "def test_dir():\n    assert P(\"\").is_dir()\n";
    for source in [
        // In the test function, at test-module level and through an alias.
        "from src.rules import P\n\n\ndef test_dir():\n    P.at = prop\n    assert P(\"\").is_dir()\n".to_string(),
        format!("from src.rules import P\n\nP.at = prop\n\n\n{assert_dir}"),
        format!("from src.rules import P\n\nP.x.y = 1\n\n\n{assert_dir}"),
        format!("from src.rules import P\n\nQ = P\nQ.at = prop\n\n\n{assert_dir}"),
        format!("from src.rules import P\nimport src\n\nsrc.rules.P.at = prop\n\n\n{assert_dir}"),
        "from src.rules import P as R\n\nR.at = prop\n\n\ndef test_dir():\n    assert R(\"\").is_dir()\n".to_string(),
        // A second import alias and an annotated alias of the class.
        format!("from src.rules import P\nfrom src.rules import P as Q2\n\n\n{assert_dir}    Q2.at = prop\n"),
        format!("from src.rules import P\n\nQ: type = P\nQ.at = prop\n\n\n{assert_dir}"),
    ] {
        let strengths = credited_strengths(PATH_OWNER, &source);
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{source}");
    }
    // In the owner module, directly, through an alias and nested.
    for tail in [
        "\n\nP.at = prop\n",
        "\n\nAlias = P\nAlias.at = prop\n",
        "\n\nP.x.y = 1\n",
        "\n\ndef patch():\n    P.at = prop\n",
    ] {
        let owner = format!("{PATH_OWNER}{tail}");
        let strengths = credited_strengths(&owner, &tests_in(&["assert P(\"\").is_dir()"]));
        assert_eq!(strengths, vec![OracleStrength::Smoke], "{owner}");
    }
}
