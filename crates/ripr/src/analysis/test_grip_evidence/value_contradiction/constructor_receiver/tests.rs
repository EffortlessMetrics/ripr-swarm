#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::super::{
    InvisibilityReason, RangeChangeVisibility, ReceiverReadings, change_is_invisible_at_receiver,
    owner_change_visibility_at_receiver,
};
use super::ReceiverConstructors;
use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};

const BEFORE: &str = "self.0 == 0";
const AFTER: &str = "self.0 == 2";

/// `ByteSize` with `constructors` in its inherent block beside `is_zero`.
fn byte_size(constructors: &str) -> String {
    format!(
        "pub struct ByteSize(pub u64);\n\nimpl ByteSize {{\n{constructors}\n    pub fn is_zero(&self) -> bool {{\n        {AFTER}\n    }}\n}}\n"
    )
}

const SHIFTED: &str =
    "    pub fn b(n: u64) -> ByteSize {\n        let n = n + 1;\n        ByteSize(n)\n    }\n";

fn with_test(production: &str, body: &str) -> String {
    format!(
        "{production}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn pinned() {{\n{body}\n    }}\n}}\n"
    )
}

/// Whether constructors are established for `source`'s `is_zero`, and
/// whether the infection stage reads every asserted call as agreeing with
/// them, read from the same source as production reads them.
fn reading(source: &str) -> Result<(bool, bool), String> {
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "is_zero")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    if tests.is_empty() {
        return Err("the fixture's test is indexed".to_string());
    }
    let constructors = ReceiverConstructors::beside_owner(source, owner);
    let baseline = owner.body.as_str().replacen(AFTER, BEFORE, 1);
    if baseline == owner.body.as_str() {
        return Err("the fixture's owner holds the changed text".to_string());
    }
    let visibility = owner_change_visibility_at_receiver(
        owner,
        &baseline,
        &tests,
        false,
        constructors.as_ref(),
        None,
    );
    Ok((
        constructors.is_some(),
        matches!(
            visibility,
            RangeChangeVisibility::EveryAssertedInputAgrees(_)
        ),
    ))
}

#[test]
fn a_constructed_receiver_at_which_both_versions_agree_is_invisible() -> Result<(), String> {
    // `b(0)` stores 1: `1 == 0` and `1 == 2` are both false. `b(1 + 2)`
    // stores 4, and a `Self(..)` tail reads like the named one.
    let self_tail = SHIFTED.replace("ByteSize(n)", "Self(n)");
    for (constructors, body) in [
        (
            SHIFTED,
            "        assert_eq!(ByteSize::b(0).is_zero(), false);",
        ),
        (
            SHIFTED,
            "        assert_eq!(ByteSize::b(1 + 2).is_zero(), false);",
        ),
        (
            self_tail.as_str(),
            "        assert_eq!(ByteSize::b(0).is_zero(), false);",
        ),
        (
            SHIFTED,
            "        assert_eq!((ByteSize::b(0)).is_zero(), false);",
        ),
    ] {
        let (established, reading) = reading(&with_test(&byte_size(constructors), body))?;
        assert!(established, "{body}");
        assert!(reading, "{constructors}{body}");
    }
    Ok(())
}

#[test]
fn a_constructed_receiver_at_which_the_versions_differ_is_not_invisible() -> Result<(), String> {
    // Controls: `b(1)` stores 2, where the changed owner is true and the
    // baseline false; a plain constructor storing its argument makes `new(0)`
    // true on the baseline only.
    let plain = "    pub fn new(n: u64) -> Self {\n        Self(n)\n    }\n";
    for (constructors, body) in [
        (
            SHIFTED,
            "        assert_eq!(ByteSize::b(1).is_zero(), true);",
        ),
        (
            plain,
            "        assert_eq!(ByteSize::new(0).is_zero(), false);",
        ),
        (
            plain,
            "        assert_eq!(ByteSize::new(2).is_zero(), true);",
        ),
    ] {
        let (established, reading) = reading(&with_test(&byte_size(constructors), body))?;
        assert!(established, "{body}");
        assert!(!reading, "{constructors}{body}");
    }
    Ok(())
}

#[test]
fn a_receiver_the_constructors_do_not_establish_keeps_its_reading() -> Result<(), String> {
    // Each call names something the established constructor does not build:
    // another name, another type's fn, a generic call, a binding argument,
    // a wrong argument count, a longer path.
    for body in [
        "        assert_eq!(ByteSize::other(0).is_zero(), false);",
        "        assert_eq!(Other::b(0).is_zero(), false);",
        "        assert_eq!(ByteSize::b::<u64>(0).is_zero(), false);",
        "        let n = 0;\n        assert_eq!(ByteSize::b(n).is_zero(), false);",
        "        assert_eq!(ByteSize::b(0, 1).is_zero(), false);",
        "        assert_eq!(crate::ByteSize::b(0).is_zero(), false);",
        "        assert_eq!(b(0).is_zero(), false);",
    ] {
        let (established, reading) = reading(&with_test(&byte_size(SHIFTED), body))?;
        assert!(established, "{body}");
        assert!(!reading, "{body}");
    }
    Ok(())
}

#[test]
fn a_constructor_the_fold_cannot_read_is_not_established_or_leaves_the_call_unread()
-> Result<(), String> {
    let body = "        assert_eq!(ByteSize::b(0).is_zero(), false);";
    for constructors in [
        // The stored value comes from a call the fold does not read.
        "    pub fn b(n: u64) -> ByteSize {\n        ByteSize(shift(n))\n    }\n",
        // An early return may store something the tail does not show.
        "    pub fn b(n: u64) -> ByteSize {\n        if n == 0 {\n            return ByteSize(9);\n        }\n        ByteSize(n + 1)\n    }\n",
        // Not a tuple literal of the type at the tail.
        "    pub fn b(n: u64) -> ByteSize {\n        Default::default()\n    }\n",
        // A `cfg` could swap the constructor out.
        "    #[cfg(feature = \"shift\")]\n    pub fn b(n: u64) -> ByteSize {\n        ByteSize(n + 1)\n    }\n",
        // A generic constructor's argument type is not the spelled one.
        "    pub fn b<T: Into<u64>>(n: T) -> ByteSize {\n        ByteSize(n.into())\n    }\n",
        // A rebindable binding and a statement that changes it.
        "    pub fn b(n: u64) -> ByteSize {\n        let mut n = n;\n        n += 1;\n        ByteSize(n)\n    }\n",
        // A statement ahead of the tail that is not a plain binding.
        "    pub fn b(n: u64) -> ByteSize {\n        check(n);\n        ByteSize(n + 1)\n    }\n",
        // A pattern binding.
        "    pub fn b(n: u64) -> ByteSize {\n        let (n, _) = (n + 1, 0);\n        ByteSize(n)\n    }\n",
        // A binding the fold does not read shadows the parameter: the tail
        // must not read the argument under the binding's name.
        "    pub fn b(n: u64) -> ByteSize {\n        let n = shift(n);\n        ByteSize(n)\n    }\n",
        // A binding at a type this reading does not hold a width for.
        "    pub fn b(n: u64) -> ByteSize {\n        let n: Bytes = n + 1;\n        ByteSize(n)\n    }\n",
        // A method, not an associated fn.
        "    pub fn b(&self, n: u64) -> ByteSize {\n        ByteSize(n + 1)\n    }\n",
    ] {
        let (_, reading) = reading(&with_test(&byte_size(constructors), body))?;
        assert!(!reading, "{constructors}");
    }
    Ok(())
}

#[test]
fn a_self_type_the_file_does_not_pin_establishes_no_constructors() -> Result<(), String> {
    let body = "        assert_eq!(ByteSize::b(0).is_zero(), false);";
    let plain = byte_size(SHIFTED);
    for production in [
        // A second type of the name in another module.
        format!("{plain}\nmod other {{\n    pub enum ByteSize {{\n        Zero,\n    }}\n}}\n"),
        // The constructor is declared twice across inherent blocks.
        format!(
            "{plain}\nimpl ByteSize {{\n    pub fn b(n: u64, m: u64) -> ByteSize {{\n        ByteSize(n + m)\n    }}\n}}\n"
        ),
        // An attributed inherent block may not be compiled.
        format!(
            "{plain}\n#[cfg(feature = \"extra\")]\nimpl ByteSize {{\n    pub fn c(n: u64) -> ByteSize {{\n        ByteSize(n)\n    }}\n}}\n"
        ),
        // A generic struct's field type is not one spelled integer.
        plain.replace(
            "pub struct ByteSize(pub u64);",
            "pub struct ByteSize<T = u64>(pub T);",
        ),
        // A field type the fold does not read at its width.
        plain.replace(
            "pub struct ByteSize(pub u64);",
            "pub type Bytes = u64;\npub struct ByteSize(pub Bytes);",
        ),
        // An integer type name rebound in the file.
        format!("{plain}\n#[allow(non_camel_case_types)]\npub struct u64;\n"),
    ] {
        let (_, reading) = reading(&with_test(&production, body))?;
        assert!(!reading, "{production}");
    }
    Ok(())
}

#[test]
fn only_the_fields_the_fold_reads_are_supplied() -> Result<(), String> {
    // `Pair(u8, String)`: field 0 folds, field 1 does not; an owner reading
    // only field 0 is read, at its declared width.
    let source = "pub struct Pair(pub u8, pub String);\n\nimpl Pair {\n    pub fn of(n: u8) -> Self {\n        Self(n * 2, String::new())\n    }\n\n    pub fn is_zero(&self) -> bool {\n        self.0 == 2\n    }\n}\n";
    for (body, expected) in [
        ("        assert_eq!(Pair::of(3).is_zero(), false);", true),
        // `200 * 2` overflows `u8`: the stored value is not established.
        ("        assert_eq!(Pair::of(200).is_zero(), false);", false),
        // `1 * 2 == 2` is true changed, false on the baseline.
        ("        assert_eq!(Pair::of(1).is_zero(), true);", false),
    ] {
        let (established, reading) = reading(&with_test(source, body))?;
        assert!(established, "{body}");
        assert_eq!(reading, expected, "{body}");
    }
    Ok(())
}

#[test]
fn bindings_ahead_of_the_tail_are_folded_in_order() -> Result<(), String> {
    for (constructors, body, expected) in [
        // 0 -> 1 -> 3: `3 == 0` and `3 == 2` are both false.
        (
            "    pub fn b(n: u64) -> ByteSize {\n        let n = n + 1;\n        let m: u64 = n * 3;\n        ByteSize(m)\n    }\n",
            "        assert_eq!(ByteSize::b(0).is_zero(), false);",
            true,
        ),
        // 1 -> 2 -> 2: true changed, false on the baseline.
        (
            "    pub fn b(n: u64) -> ByteSize {\n        let n = n + 1;\n        let m: u64 = n * 1;\n        ByteSize(m)\n    }\n",
            "        assert_eq!(ByteSize::b(1).is_zero(), true);",
            false,
        ),
        // A declared `u8` binding that overflows is not a stored value.
        (
            "    pub fn b(n: u64) -> ByteSize {\n        let m: u8 = 250 + 10;\n        ByteSize(n + 1)\n    }\n",
            "        assert_eq!(ByteSize::b(0).is_zero(), false);",
            true,
        ),
        (
            "    pub fn b(n: u64) -> ByteSize {\n        let n: u8 = 250 + 10;\n        ByteSize(n as u64)\n    }\n",
            "        assert_eq!(ByteSize::b(0).is_zero(), false);",
            false,
        ),
    ] {
        let (established, reading) = reading(&with_test(&byte_size(constructors), body))?;
        assert!(established, "{constructors}");
        assert_eq!(reading, expected, "{constructors}{body}");
    }
    Ok(())
}

#[test]
fn an_undeclared_binding_is_held_to_the_narrowest_declared_width() -> Result<(), String> {
    // A `u8` parameter beside a `u64` one: the binding `m * 2` has a type
    // this reading does not infer, so it is held to `u8`, the narrowest
    // width declared, and 400 is refused although it fits the field.
    let source = "pub struct Wide(pub u64);\n\nimpl Wide {\n    pub fn of(tag: u8, m: u64) -> Self {\n        let k = m * 2;\n        Self(k)\n    }\n\n    pub fn is_zero(&self) -> bool {\n        self.0 == 2\n    }\n}\n";
    for (body, expected) in [
        ("        assert_eq!(Wide::of(0, 3).is_zero(), false);", true),
        (
            "        assert_eq!(Wide::of(0, 200).is_zero(), false);",
            false,
        ),
    ] {
        let (established, reading) = reading(&with_test(source, body))?;
        assert!(established, "{body}");
        assert_eq!(reading, expected, "{body}");
    }
    Ok(())
}

#[test]
fn an_integer_owner_is_read_at_a_constructed_receiver() -> Result<(), String> {
    // `b(0)` stores 1: `1 / 2` and `1 / 4` are both 0. `b(3)` stores 4,
    // where they differ.
    let production = "pub struct ByteSize(pub u64);\n\nimpl ByteSize {\n    pub fn b(n: u64) -> ByteSize {\n        let n = n + 1;\n        ByteSize(n)\n    }\n\n    pub fn part(&self) -> u64 {\n        self.0 / 4\n    }\n}\n";
    for (body, expected) in [
        (
            "        assert_eq!(ByteSize::b(0).part(), 0);",
            Some(InvisibilityReason::SameValueAtEveryAssertedInput),
        ),
        ("        assert_eq!(ByteSize::b(3).part(), 1);", None),
        // #19705: a byte literal beside the call is rewritten first, and the
        // rewritten texts still read the constructor-built receiver.
        (
            "        let _seen = b'3';\n        assert_eq!(ByteSize::b(0).part(), 0);",
            Some(InvisibilityReason::SameValueAtEveryAssertedInput),
        ),
        (
            "        let _seen = b'3';\n        assert_eq!(ByteSize::b(3).part(), 1);",
            None,
        ),
    ] {
        let source = with_test(production, body);
        let facts = RaRustSyntaxAdapter
            .summarize_file(std::path::Path::new("src/lib.rs"), &source)
            .map_err(|error| format!("source summarizes: {error}"))?;
        let owner = facts
            .functions
            .iter()
            .find(|function| function.name == "part")
            .ok_or("owner function is indexed")?;
        let tests = facts.tests.iter().collect::<Vec<_>>();
        let constructors = ReceiverConstructors::beside_owner(&source, owner);
        assert!(constructors.is_some(), "{body}");
        let receiver = ReceiverReadings {
            discriminants: None,
            constructors: constructors.as_ref(),
            helpers: None,
            old_owner: None,
        };
        assert_eq!(
            change_is_invisible_at_receiver(
                owner,
                "self.0 / 2",
                "self.0 / 4",
                &tests,
                receiver,
                true,
                None,
            ),
            expected,
            "{body}"
        );
        // Without the constructors the call stays unread.
        assert_eq!(
            change_is_invisible_at_receiver(
                owner,
                "self.0 / 2",
                "self.0 / 4",
                &tests,
                ReceiverReadings::default(),
                true,
                None,
            ),
            None,
            "{body}"
        );
    }
    Ok(())
}

/// The constructors of `source`, with the ones of `old` as their baseline.
fn constructors_across(
    source: &str,
    old: &str,
    owner: &crate::analysis::facts::FunctionSummary,
) -> Result<ReceiverConstructors, String> {
    let mut constructors =
        ReceiverConstructors::beside_owner(source, owner).ok_or("constructors of the source")?;
    let before = ReceiverConstructors::beside_owner(old, owner).ok_or("constructors before")?;
    constructors.before = Some(Box::new(before));
    Ok(constructors)
}

#[test]
fn a_newly_ok_from_str_arm_does_not_hide_co_changed_size() -> Result<(), String> {
    const LIB: &str = "use std::str::FromStr;\n\npub struct Size(u32);\n\nimpl Size {\n    pub fn parse(s: &str) -> Result<Self, ()> {\n        Self::from_str(s)\n    }\n\n    pub fn size(&self) -> u32 {\n        self.0 * 10\n    }\n}\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        match s {\n            \"m\" => Ok(Self(4)),\n            \"x\" => Ok(Self(1)),\n            _ => Err(()),\n        }\n    }\n}\n";

    const BASELINE: &str = "use std::str::FromStr;\n\npub struct Size(u32);\n\nimpl Size {\n    pub fn parse(s: &str) -> Result<Self, ()> {\n        Self::from_str(s)\n    }\n\n    pub fn size(&self) -> u32 {\n        self.0 * 20\n    }\n}\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        match s {\n            \"m\" => Err(()),\n            \"x\" => Ok(Self(1)),\n            _ => Err(()),\n        }\n    }\n}\n";

    let body = "        assert_eq!(Size::parse(\"m\").unwrap().size(), 40);";
    let source = with_test(LIB, body);
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "size")
        .ok_or("owner")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    let constructors = constructors_across(LIB, BASELINE, owner)?;
    assert_eq!(
        change_is_invisible_at_receiver(
            owner,
            "self.0 * 20",
            "self.0 * 10",
            &tests,
            ReceiverReadings {
                discriminants: None,
                constructors: Some(&constructors),
                helpers: None,
                old_owner: None,
            },
            true,
            None,
        ),
        None,
        "{body}"
    );
    Ok(())
}

const SIZE_COCHANGE_LIB: &str = "use std::str::FromStr;\n\npub struct Size(u32);\n\nimpl Size {\n    pub fn parse(s: &str) -> Result<Self, ()> {\n        Self::from_str(s)\n    }\n\n    pub fn size(&self) -> u32 {\n        self.0 * 10\n    }\n}\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        match s {\n            \"m\" => Ok(Self(4)),\n            _ => Err(()),\n        }\n    }\n}\n";

const SIZE_STR_PARSE_LIB: &str = "use std::str::FromStr;\n\npub enum Bad {}\n\npub struct Size(u32);\n\nimpl Size {\n    pub fn parse(s: &str) -> Result<Self, Bad> {\n        s.parse()\n    }\n\n    pub fn size(&self) -> u32 {\n        self.0 * 10\n    }\n}\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        match s {\n            \"m\" => Ok(Self(4)),\n            _ => Err(()),\n        }\n    }\n}\n";

const SIZE_COCHANGE_BASELINE: &str = "use std::str::FromStr;\n\npub struct Size(u32);\n\nimpl Size {\n    pub fn parse(s: &str) -> Result<Self, ()> {\n        Self::from_str(s)\n    }\n\n    pub fn size(&self) -> u32 {\n        self.0 * 20\n    }\n}\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        match s {\n            \"m\" => Ok(Self(2)),\n            _ => Err(()),\n        }\n    }\n}\n";

#[test]
fn co_changed_from_str_parse_receiver_hides_changed_size() -> Result<(), String> {
    let body = "        assert_eq!(Size::parse(\"m\").unwrap().size(), 40);";
    let source = with_test(SIZE_COCHANGE_LIB, body);
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "size")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    let constructors = constructors_across(SIZE_COCHANGE_LIB, SIZE_COCHANGE_BASELINE, owner)?;
    let receiver = ReceiverReadings {
        discriminants: None,
        constructors: Some(&constructors),
        helpers: None,
        old_owner: None,
    };
    assert_eq!(
        change_is_invisible_at_receiver(
            owner,
            "self.0 * 20",
            "self.0 * 10",
            &tests,
            receiver,
            true,
            None,
        ),
        Some(InvisibilityReason::SameValueAtEveryAssertedInput),
        "{body}"
    );
    Ok(())
}

#[test]
fn co_changed_from_str_parse_receiver_hides_changed_size_through_a_let_binding()
-> Result<(), String> {
    let body = "        let v = Size::parse(\"m\").unwrap();\n        assert_eq!(v.size(), 40);";
    let source = with_test(SIZE_COCHANGE_LIB, body);
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "size")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    let constructors = constructors_across(SIZE_COCHANGE_LIB, SIZE_COCHANGE_BASELINE, owner)?;
    let receiver = ReceiverReadings {
        discriminants: None,
        constructors: Some(&constructors),
        helpers: None,
        old_owner: None,
    };
    assert_eq!(
        change_is_invisible_at_receiver(
            owner,
            "self.0 * 20",
            "self.0 * 10",
            &tests,
            receiver,
            true,
            None,
        ),
        Some(InvisibilityReason::SameValueAtEveryAssertedInput),
        "{body}"
    );
    Ok(())
}

#[test]
fn str_parse_body_delegates_parse_to_from_str() -> Result<(), String> {
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), SIZE_STR_PARSE_LIB)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "size")
        .ok_or("owner")?;
    let constructors =
        ReceiverConstructors::beside_owner(SIZE_STR_PARSE_LIB, owner).ok_or("constructors")?;
    assert_eq!(
        constructors.delegates.get("parse").map(String::as_str),
        Some("from_str")
    );
    Ok(())
}

#[test]
fn from_str_constructor_lists_the_m_arm() -> Result<(), String> {
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), SIZE_COCHANGE_LIB)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "size")
        .ok_or("owner")?;
    let constructors =
        ReceiverConstructors::beside_owner(SIZE_COCHANGE_LIB, owner).ok_or("constructors")?;
    assert_eq!(
        constructors.delegates.get("parse").map(String::as_str),
        Some("from_str")
    );
    let from_str = constructors
        .constructors
        .get("from_str")
        .ok_or("from_str constructor")?;
    let arms = from_str
        .string_arms
        .as_ref()
        .ok_or("string arms on from_str")?;
    assert!(arms.contains_key("m"), "{arms:?}");
    Ok(())
}

/// `match` takes the first arm that fits, so a later `"m"` arm is not the
/// value of `"m"`, and nothing is read behind an arm that may fit any text.
#[test]
fn the_first_from_str_arm_that_takes_the_text_decides() -> Result<(), String> {
    let arm = "\"m\" => Ok(Self(4)),";
    assert!(SIZE_COCHANGE_LIB.contains(arm));
    for (arms, expected) in [
        ("\"m\" => Ok(Self(4)),", Some(4)),
        ("\"s\" => Ok(Self(1)), \"m\" => Ok(Self(4)),", Some(4)),
        (
            "\"m\" | \"x\" => Ok(Self(5)), \"m\" => Ok(Self(4)),",
            Some(5),
        ),
        (
            "\"x\" | \"m\" => Ok(Self(5)), \"m\" => Ok(Self(4)),",
            Some(5),
        ),
        ("\"m\" => Err(()), \"m\" => Ok(Self(4)),", None),
        ("MED => Ok(Self(5)), \"m\" => Ok(Self(4)),", None),
    ] {
        let source = SIZE_COCHANGE_LIB.replace(arm, arms);
        assert_eq!(size_of_m(&source)?, expected, "{arms}");
    }
    // `Self::from_str(s)` calls the inherent function, not the trait's.
    let both = SIZE_COCHANGE_LIB.replace(
        "    pub fn size(",
        "    fn from_str(s: &str) -> Result<Self, ()> {\n        Ok(Self(s.len() as u32))\n    }\n\n    pub fn size(",
    );
    assert_ne!(both, SIZE_COCHANGE_LIB);
    assert_eq!(size_of_m(&both)?, None);
    Ok(())
}

/// The field `Size::parse("m")` builds, as the constructors in `source` read.
fn size_of_m(source: &str) -> Result<Option<i128>, String> {
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "size")
        .ok_or("owner")?;
    let constructors = ReceiverConstructors::beside_owner(source, owner);
    Ok(super::super::owner_fold::receiver_call(
        "Size::parse(\"m\").unwrap().size()",
        "Size",
        "size",
        constructors.as_ref(),
    )
    .and_then(|(receiver, _)| receiver.get("0").copied()))
}

#[test]
fn parse_m_receiver_call_reads_field_from_from_str() -> Result<(), String> {
    use super::super::owner_fold::receiver_call;
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), SIZE_COCHANGE_LIB)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "size")
        .ok_or("owner")?;
    let constructors =
        ReceiverConstructors::beside_owner(SIZE_COCHANGE_LIB, owner).ok_or("constructors")?;
    let (receiver, _) = receiver_call(
        "Size::parse(\"m\").unwrap().size()",
        "Size",
        "size",
        Some(&constructors),
    )
    .ok_or("receiver_call")?;
    assert_eq!(receiver.get("0"), Some(&4));
    Ok(())
}
