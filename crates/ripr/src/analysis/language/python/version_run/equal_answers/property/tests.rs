#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A `@property` read on objects the tests build (#22970).

use super::super::tests::finding;
use crate::domain::ExposureClass;

const BOX: &str = "class Box:\n    def __init__(self, width):\n        self.width = width\n\n    @property\n    def room(self):\n        return EDIT\n";
const OLD: &str = "max(self.width - 4, 8)";
const NEW: &str = "max(self.width - 4, 10)";

/// The class of the edit with a test file of `tests`.
fn class_with(source: &str, tests: &str) -> Result<ExposureClass, String> {
    Ok(finding(source, OLD, NEW, tests)?.class)
}

/// One test of `body` beside `from src.m import Box`.
fn test_of(body: &str) -> String {
    let body: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!("from src.m import Box\n\n\ndef test_room():\n{body}")
}

// A second statement on the object (`box.width == 40`, `box = Box(12)`)
// leaves the property relation itself at `static_unknown` before this
// reading runs, so those forms are not rows here.
#[test]
fn a_read_both_versions_agree_on_is_not_exposed() -> Result<(), String> {
    for body in [
        "box = Box(40)\nassert box.room == 36",
        "assert Box(40).room == 36",
        "assert Box(width=40).room == 36",
        "assert Box(40).room == 36\nassert Box(30).room == 26",
    ] {
        let found = finding(BOX, OLD, NEW, &test_of(body))?;
        if found.class != ExposureClass::WeaklyExposed {
            return Err(format!("{body}: {:?}", found.class));
        }
        let evidence = found.missing.join("\n");
        if !evidence.contains("every related read of `room` gives the same value") {
            return Err(format!("{body} must say why: {evidence}"));
        }
    }
    // An `__init__` that computes what it stores is run too.
    let doubled = BOX.replace("self.width = width", "self.width = width * 2");
    let class = class_with(&doubled, &test_of("assert Box(20).room == 36"))?;
    if class != ExposureClass::WeaklyExposed {
        return Err(format!("a computed field: {class:?}"));
    }
    Ok(())
}

#[test]
fn a_read_that_tells_the_versions_apart_keeps_its_credit() -> Result<(), String> {
    for body in [
        "box = Box(12)\nassert box.room == 10",
        "assert Box(12).room == 10",
        "assert Box(40).room == 36\nassert Box(12).room == 10",
    ] {
        let class = class_with(BOX, &test_of(body))?;
        if class != ExposureClass::Exposed {
            return Err(format!("{body}: {class:?}"));
        }
    }
    // Another test of the file tells them apart.
    let two = format!(
        "{}\n\ndef test_small():\n    assert Box(12).room == 10\n",
        test_of("assert Box(40).room == 36")
    );
    let class = class_with(BOX, &two)?;
    if class != ExposureClass::Exposed {
        return Err(format!("a second test that tells them apart: {class:?}"));
    }
    Ok(())
}

#[test]
fn an_object_or_a_class_used_another_way_keeps_its_credit() -> Result<(), String> {
    let agrees = "assert Box(40).room == 36";
    let cases = [
        // The object goes where the reading does not follow.
        (
            BOX.to_string(),
            test_of("box = Box(12)\nshow(box)\nassert box.room == 10"),
        ),
        (
            BOX.to_string(),
            test_of("box = Box(40)\nbox.width = 12\nassert box.room == 10"),
        ),
        (
            BOX.to_string(),
            test_of("box = Box(12)\nassert getattr(box, 'room') == 10\nassert box.room > 0"),
        ),
        (
            BOX.to_string(),
            test_of("assert isinstance(Box(12), Box)\nassert Box(40).room == 36"),
        ),
        // Another method reads the property.
        (
            format!("{BOX}\n    def describe(self):\n        return str(self.room)\n"),
            test_of("assert Box(40).room == 36\nassert Box(12).describe() == '10'"),
        ),
        // The module builds one itself.
        (
            format!("{BOX}\n\ndef make():\n    return Box(12)\n"),
            test_of(agrees),
        ),
        // A base, a hook or a second binding of the name.
        (
            format!(
                "class Base:\n    pass\n\n\n{}",
                BOX.replace("class Box:", "class Box(Base):")
            ),
            test_of(agrees),
        ),
        (
            format!("{BOX}\n    def __getattr__(self, name):\n        return 12\n"),
            test_of(agrees),
        ),
        (format!("{BOX}\n    room = 3\n"), test_of(agrees)),
        // `__init__` does more than store values.
        (
            BOX.replace(
                "self.width = width",
                "self.width = width\n        register(self)",
            ),
            test_of(agrees),
        ),
        // Code outside the test builds one.
        (
            BOX.to_string(),
            "from src.m import Box\n\n\ndef make():\n    return Box(12)\n\n\ndef test_room():\n    assert Box(40).room == 36\n    assert make().room == 10\n"
                .to_string(),
        ),
        // Another project module's import.
        (
            BOX.to_string(),
            format!("import helpers\n{}", test_of(agrees)),
        ),
    ];
    for (source, tests) in cases {
        let class = class_with(&source, &tests)?;
        if class == ExposureClass::WeaklyExposed {
            let evidence = finding(&source, OLD, NEW, &tests)?.missing.join("\n");
            if evidence.contains("every related read of `room`") {
                return Err(format!(
                    "{source}\n{tests}\nmust keep the other rules' reading"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn a_property_with_nothing_that_tells_the_versions_apart_keeps_its_credit() -> Result<(), String> {
    // `a * 2` made `2 * a`: no object reads another value.
    let found = finding(
        BOX,
        "self.width * 2",
        "2 * self.width",
        &test_of("assert Box(40).room == 80"),
    )?;
    if found
        .missing
        .join("\n")
        .contains("every related read of `room`")
    {
        return Err(format!("{:?}", found.missing));
    }
    Ok(())
}
