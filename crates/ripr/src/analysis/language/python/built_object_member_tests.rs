#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for reads of a built object that cannot see the changed
//! constructor argument (#20390).

use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const PLAIN: &str = "class User:\n    def __init__(self, name, role='user'):\n        self.name = name\n        self.role = role\n\n    def label(self):\n        return self.name.title()\n\n    def tag(self):\n        return self.role + '!'\n\n    def both(self):\n        return self.label() + self.tag()\n\n    def dump(self):\n        return dict(vars(self))\n\n    @property\n    def short(self):\n        return self.name[0]\n";
const DATACLASS: &str = "from dataclasses import dataclass\n\n\n@dataclass\nclass User:\n    name: str\n    role: str = 'user'\n\n    def label(self):\n        return self.name.title()\n\n    def tag(self):\n        return self.role + '!'\n";
const BUILD: &str = "\n\ndef build(name, role='user'):\n    return User(\n        name=name,\n        role=role,\n    )\n";

/// The class once `role=role,` reads `role='user',`, under one test body.
fn class_of(class: &str, body: &str) -> Result<ExposureClass, String> {
    let edited = format!("{class}{BUILD}").replace("role=role,", "role='user',");
    let line = edited
        .lines()
        .position(|text| text.contains("role='user',") && !text.contains("def"))
        .ok_or("the owner needs the changed argument")?;
    let owners = extract_owners(Path::new("src/users.py"), &edited);
    let tests = extract_tests(
        Path::new("tests/test_users.py"),
        &format!("from src.users import build\n\n\ndef test_build():\n    {body}\n"),
    );
    classify_change_with_source(
        Path::new("src/users.py"),
        line + 1,
        "        role='user',",
        Some("        role=role,"),
        &owners,
        &tests,
        Some(&edited),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "an argument change should classify".to_string())
}

#[test]
fn a_member_that_never_reads_the_argument_is_no_read_of_it() -> Result<(), String> {
    for class in [PLAIN, DATACLASS] {
        for body in [
            "user = build('ann', role='admin')\n    assert user.label() == 'Ann'",
            "user = build('ann', role='admin')\n    assert user.name == 'ann'\n    assert user.label() == 'Ann'",
            "assert build('ann', role='admin').label() == 'Ann'",
        ] {
            assert_eq!(
                class_of(class, body)?,
                ExposureClass::WeaklyExposed,
                "{class}{body}"
            );
        }
    }
    assert_eq!(
        class_of(PLAIN, "assert build('ann', role='admin').short == 'a'")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_member_that_may_read_the_argument_keeps_the_credit() -> Result<(), String> {
    for body in [
        "assert build('ann', role='admin').tag() == 'admin!'",
        // Through another method, or the whole object.
        "assert build('ann', role='admin').both() == 'Annadmin!'",
        "assert build('ann', role='admin').dump() == {'name': 'ann', 'role': 'admin'}",
        // A second assertion, or a use between the call and the assertion.
        "user = build('ann', role='admin')\n    assert user.label() == 'Ann'\n    assert user.role == 'admin'",
        "user = build('ann', role='admin')\n    rename(user)\n    assert user.label() == 'Admin'",
    ] {
        assert_eq!(class_of(PLAIN, body)?, ExposureClass::Exposed, "{body}");
    }
    let label = "assert build('ann', role='admin').label() == 'Ann'";
    for class in [
        // The constructor copies the argument, or may fail on it.
        PLAIN.replace(
            "self.role = role\n",
            "self.role = role\n        self.name = role\n",
        ),
        PLAIN.replace(
            "self.role = role\n",
            "self.role = role\n        check(role)\n",
        ),
        PLAIN.replace("self.role = role\n", "self.role = role.strip()\n"),
        DATACLASS.replace(
            "    def label",
            "    def __post_init__(self):\n        self.name = self.role\n\n    def label",
        ),
        // The module replaces the method.
        format!("{PLAIN}\n\nUser.label = User.tag\n"),
        // A base this reader does not follow.
        PLAIN.replace("class User:", "class User(Base):"),
    ] {
        assert_eq!(class_of(&class, label)?, ExposureClass::Exposed, "{class}");
    }
    Ok(())
}

#[test]
fn a_separate_test_that_may_notice_the_argument_keeps_the_credit() -> Result<(), String> {
    let label = "assert build('ann', role='admin').label() == 'Ann'";
    let users =
        format!("{PLAIN}\n\ndef role_of(name):\n    return build(name, role='admin').role\n");
    for other in [
        "def test_role():\n    assert build('ann', role='admin').role == 'admin'",
        "def test_tag():\n    assert build('ann', role='admin').tag() == 'admin!'",
        "def test_whole():\n    assert vars(build('ann', role='admin')) == {}",
        "def test_through_another():\n    assert role_of('ann') == 'admin'",
        "def test_handed_on():\n    assert apply(build, 'ann')",
        "class TestUser:\n    def test_kept(self):\n        assert self.user.role == 'admin'",
    ] {
        assert_eq!(
            class_of(&users, &format!("{label}\n\n\n{other}"))?,
            ExposureClass::Exposed,
            "{other}"
        );
    }
    for other in [
        "def test_name():\n    assert build('bob', role='admin').name == 'bob'",
        "def test_local():\n    user = build('bob', role='admin')\n    assert user.short == 'b'",
        "def test_unrelated():\n    assert 1 + 1 == 2",
    ] {
        assert_eq!(
            class_of(&users, &format!("{label}\n\n\n{other}"))?,
            ExposureClass::WeaklyExposed,
            "{other}"
        );
    }
    Ok(())
}

#[test]
fn a_position_counts_only_the_fields_that_take_an_argument() -> Result<(), String> {
    // `first` stands above `name` and `role`; the call passes both by position.
    let class = |first: &str| {
        DATACLASS
            .replace("    name: str\n", &format!("{first}    name: str\n"))
            .replace("role: str = 'user'", "role: str")
    };
    let read = |first: &str, body: &str| {
        let edited = format!(
            "{}\n\ndef build(name):\n    return User(name, 'user')\n",
            class(first)
        );
        let line = edited.lines().count();
        let owners = extract_owners(Path::new("src/users.py"), &edited);
        let tests = extract_tests(
            Path::new("tests/test_users.py"),
            &format!("from src.users import build\n\n\ndef test_build():\n    {body}\n"),
        );
        classify_change_with_source(
            Path::new("src/users.py"),
            line,
            "    return User(name, 'user')",
            Some("    return User(name, 'admin')"),
            &owners,
            &tests,
            Some(&edited),
        )
        .map(|finding| finding.class)
        .ok_or_else(|| "an argument change should classify".to_string())
    };
    let label = "assert build('ann').label() == 'Ann'";
    let role = "assert build('ann').role == 'user'";
    assert_eq!(read("", label)?, ExposureClass::WeaklyExposed);
    assert_eq!(read("", role)?, ExposureClass::Exposed);
    for first in [
        "    KIND: ClassVar[str] = 'k'\n",
        "    KIND: ClassVar = 'k'\n",
        "    KIND: typing.ClassVar[str] = 'k'\n",
        "    KIND: 'ClassVar[str]' = 'k'\n",
        "    KIND: InitVar[str] = 'k'\n",
        "    seq: int = field(init=False, default=0)\n",
    ] {
        // An `InitVar` takes the first argument, so the changed one is the name.
        let read_by_role = if first.contains("InitVar") {
            ExposureClass::WeaklyExposed
        } else {
            ExposureClass::Exposed
        };
        assert_eq!(read(first, role)?, read_by_role, "{first}");
        assert_eq!(read(first, label)?, ExposureClass::Exposed, "{first}");
    }
    Ok(())
}

/// Whether the read parses anything for one changed line of `source`'s function.
fn parses_for(source: &str, line: &str, old: &str) -> Result<bool, String> {
    let at = source
        .lines()
        .position(|text| text == line)
        .ok_or("the source needs the changed line")?;
    let owners = extract_owners(Path::new("src/users.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.owner_kind == Some(OwnerKind::Function))
        .ok_or("the source needs a function")?;
    let before = module_parse::uncached_module_parses();
    built_object_member::members_without_changed_argument(
        owner,
        source,
        at + 1,
        (Some(old), line),
        (&owners, &[]),
    );
    Ok(module_parse::uncached_module_parses() > before)
}

#[test]
fn only_a_function_that_names_a_class_of_its_module_parses_the_old_file() -> Result<(), String> {
    let plain = "def is_adult(age):\n    return age >= 18\n";
    assert!(!parses_for(
        plain,
        "    return age >= 18",
        "    return age > 18"
    )?);
    let beside = format!("{PLAIN}\n\n{plain}");
    assert!(!parses_for(
        &beside,
        "    return age >= 18",
        "    return age > 18"
    )?);
    let builds = format!("{PLAIN}\n\ndef build(name):\n    return User(name, 'user')\n");
    assert!(parses_for(
        &builds,
        "    return User(name, 'user')",
        "    return User(name, 'admin')"
    )?);
    Ok(())
}
