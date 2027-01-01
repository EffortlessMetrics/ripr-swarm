#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::super::{InvisibilityReason, change_is_invisible_at_receiver_discriminants};
use super::{ReceiverDiscriminants, discriminant_function};
use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};

const ENUMS: &str = "#[repr(usize)]\n#[derive(Clone, Copy, Debug, PartialEq)]\npub enum Level {\n    Error = 1,\n    Warn,\n    Info,\n    Debug,\n    Trace,\n}\nimpl Level {\n    fn from_usize(u: usize) -> Option<Level> {\n        match u {\n            1 => Some(Level::Error),\n            2 => Some(Level::Warn),\n            3 => Some(Level::Info),\n            4 => Some(Level::Debug),\n            5 => Some(Level::Trace),\n            _ => None,\n        }\n    }\n}\n#[repr(usize)]\n#[derive(Clone, Copy, Debug, PartialEq)]\npub enum LevelFilter {\n    Off,\n    Error,\n    Warn,\n    Info,\n    Debug,\n    Trace,\n}\n";

const BEFORE: &str = "Level::from_usize(*self as usize)";
const AFTER: &str = "Level::from_usize((*self as usize).min(4))";

fn source(owner_impl: &str, test: &str) -> String {
    format!("{ENUMS}{owner_impl}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n{test}\n}}\n")
}

fn owner_impl(tail: &str) -> String {
    format!(
        "impl LevelFilter {{\n    pub fn to_level(&self) -> Option<Level> {{\n        {tail}\n    }}\n}}"
    )
}

/// The reading the infection stage makes for `source`'s `to_level`, with the
/// discriminants read from the same source as production reads them.
fn reading(
    source: &str,
    before: &str,
    after: &str,
) -> Result<(bool, Option<InvisibilityReason>), String> {
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "to_level")
        .ok_or("owner function is indexed")?;
    let tests = facts.tests.iter().collect::<Vec<_>>();
    if tests.is_empty() {
        return Err("the fixture's test is indexed".to_string());
    }
    let discriminants = ReceiverDiscriminants::beside_owner(source, owner);
    Ok((
        discriminants.is_some(),
        change_is_invisible_at_receiver_discriminants(
            owner,
            before,
            after,
            &tests,
            None,
            discriminants.as_ref(),
        ),
    ))
}

fn test_calling(variants: &[(&str, &str)]) -> String {
    let assertions: String = variants
        .iter()
        .map(|(expected, variant)| {
            format!("        assert_eq!({expected}, LevelFilter::{variant}.to_level());\n")
        })
        .collect();
    format!("    #[test]\n    fn test_to_level() {{\n{assertions}    }}")
}

#[test]
fn variants_below_the_clamp_cannot_see_it() -> Result<(), String> {
    let test = test_calling(&[
        ("Some(Level::Error)", "Error"),
        ("None", "Off"),
        ("Some(Level::Debug)", "Debug"),
    ]);
    let source = source(&owner_impl(AFTER), &test);
    assert_eq!(
        reading(&source, BEFORE, AFTER)?,
        (
            true,
            Some(InvisibilityReason::SameValueAtEveryAssertedInput)
        )
    );
    Ok(())
}

#[test]
fn a_variant_above_the_clamp_keeps_the_reading() -> Result<(), String> {
    let test = test_calling(&[
        ("Some(Level::Error)", "Error"),
        ("Some(Level::Trace)", "Trace"),
    ]);
    let source = source(&owner_impl(AFTER), &test);
    assert_eq!(reading(&source, BEFORE, AFTER)?, (true, None));
    Ok(())
}

#[test]
fn a_clamp_no_variant_reaches_is_not_reported() -> Result<(), String> {
    // Every discriminant is at most 5, so `.min(5)` changes no variant's
    // value: an equivalent rewrite, which the reading does not report.
    let after = "Level::from_usize((*self as usize).min(5))";
    let test = test_calling(&[("Some(Level::Error)", "Error")]);
    let source = source(&owner_impl(after), &test);
    assert_eq!(reading(&source, BEFORE, after)?, (true, None));
    Ok(())
}

#[test]
fn a_receiver_that_is_not_a_spelled_variant_keeps_the_reading() -> Result<(), String> {
    for call in [
        "let mut filter = LevelFilter::Error; filter = LevelFilter::Trace;\n        assert_eq!(Some(Level::Error), filter.to_level());",
        "assert_eq!(Some(Level::Error), LevelFilter::max().to_level());",
        "assert_eq!(Some(Level::Error), Other::Error.to_level());",
        "assert_eq!(Some(Level::Error), LevelFilter::to_level(&LevelFilter::Error));",
        "assert_eq!(Some(Level::Error), crate::LevelFilter::Error.to_level());",
    ] {
        let test = format!("    #[test]\n    fn test_to_level() {{\n        {call}\n    }}");
        let source = source(&owner_impl(AFTER), &test);
        assert_eq!(reading(&source, BEFORE, AFTER)?, (true, None), "{call}");
    }
    Ok(())
}

/// #22396: a plain `let` names the variant it holds.
#[test]
fn a_variant_held_in_a_plain_local_reads_as_the_variant() -> Result<(), String> {
    let expected = [
        (
            "Error",
            Some(InvisibilityReason::SameValueAtEveryAssertedInput),
        ),
        ("Trace", None),
    ];
    for (variant, reason) in expected {
        let test = format!(
            "    #[test]\n    fn test_to_level() {{\n        let filter = LevelFilter::{variant};\n        assert_eq!(Some(Level::{variant}), filter.to_level());\n    }}"
        );
        let source = source(&owner_impl(AFTER), &test);
        assert_eq!(
            reading(&source, BEFORE, AFTER)?,
            (true, reason),
            "{variant}"
        );
    }
    Ok(())
}

#[test]
fn a_second_call_outside_an_assertion_keeps_the_reading() -> Result<(), String> {
    let test = "    #[test]\n    fn test_to_level() {\n        assert_eq!(Some(Level::Error), LevelFilter::Error.to_level());\n        let _ = LevelFilter::Trace.to_level();\n    }";
    let source = source(&owner_impl(AFTER), test);
    assert_eq!(reading(&source, BEFORE, AFTER)?, (true, None));
    Ok(())
}

fn discriminants_of(declaration: &str) -> Result<Option<ReceiverDiscriminants>, String> {
    let source = format!(
        "{declaration}\nimpl Kind {{\n    pub fn to_level(&self) -> usize {{\n        *self as usize\n    }}\n}}\n"
    );
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("src/lib.rs"), &source)
        .map_err(|error| format!("source summarizes: {error}"))?;
    let owner = facts
        .functions
        .iter()
        .find(|function| function.name == "to_level")
        .ok_or("owner function is indexed")?;
    Ok(ReceiverDiscriminants::beside_owner(&source, owner))
}

#[test]
fn discriminants_follow_the_declaration() -> Result<(), String> {
    let read = discriminants_of("enum Kind { A, B = 5, C, D = -2, E }")?
        .ok_or("a plain fieldless enum is read")?;
    assert_eq!(read.values().collect::<Vec<_>>(), vec![-2, -1, 0, 5, 6]);
    assert_eq!(
        read.variant_call_argument("Kind::C.to_level()", "to_level"),
        Some(6)
    );
    assert_eq!(
        read.variant_call_argument("(Kind::E).to_level()", "to_level"),
        Some(-1)
    );
    assert_eq!(
        read.variant_call_argument("Kind::F.to_level()", "to_level"),
        None
    );
    assert_eq!(
        read.variant_call_argument("Kind::C.other()", "to_level"),
        None
    );
    assert_eq!(
        read.variant_call_argument("Kind::C.to_level(1)", "to_level"),
        None
    );
    Ok(())
}

#[test]
fn an_enum_that_is_not_plainly_fieldless_is_not_read() -> Result<(), String> {
    for declaration in [
        "enum Kind { A, B(u8) }",
        "enum Kind { A, B { x: u8 } }",
        "enum Kind { A, #[cfg(unix)] B, C }",
        "enum Kind { A = FIRST, B }\nconst FIRST: isize = 3;",
        "enum Kind { A = 1 + 1, B }",
        "enum Kind<T> { A, B, C(T) }",
        "enum Kind {}",
        // Two declarations of the name in one file: which one the impl
        // means is not read.
        "enum Kind { A, B }\nmod inner { pub enum Kind { A = 7 } }",
        // The declaration is in another scope than the impl.
        "mod inner { pub enum Kind { A, B } }\nuse inner::Kind;",
        "struct Kind;",
    ] {
        assert_eq!(discriminants_of(declaration)?, None, "{declaration}");
    }
    Ok(())
}

fn free_form(method: &str, declaration: &str) -> Result<Option<String>, String> {
    let read = discriminants_of(declaration)?.ok_or("the enum is read")?;
    Ok(discriminant_function(method, &read))
}

#[test]
fn the_receiver_cast_becomes_one_parameter() -> Result<(), String> {
    let declaration = "enum Kind { A, B, C }";
    assert_eq!(
        free_form("fn f(&self) -> usize { (*self as usize).min(1) + (*self) as usize }", declaration)?,
        Some(
            "fn f(ripr_receiver_discriminant: usize) -> usize { (ripr_receiver_discriminant).min(1) + ripr_receiver_discriminant }"
                .to_string()
        )
    );
    assert_eq!(
        free_form("fn f(self) -> u8 { self as u8 }", declaration)?,
        Some(
            "fn f(ripr_receiver_discriminant: u8) -> u8 { ripr_receiver_discriminant }".to_string()
        )
    );
    Ok(())
}

#[test]
fn any_other_use_of_the_receiver_is_not_read() -> Result<(), String> {
    let declaration = "enum Kind { A, B, C }";
    for method in [
        // No cast at all.
        "fn f(&self) -> usize { 3 }",
        // The receiver read another way beside the cast.
        "fn f(&self) -> usize { (*self as usize) + self.weight() }",
        "fn f(&self) -> usize { if matches!(self, Kind::A) { 0 } else { *self as usize } }",
        // A reference cast is not the discriminant.
        "fn f(&self) -> usize { self as *const Kind as usize }",
        // Two cast types, or a type that is not a primitive integer.
        "fn f(&self) -> usize { (*self as u8) as usize + (*self as usize) }",
        "fn f(&self) -> f64 { *self as f64 }",
        // Another parameter, a mutable, typed or generic method.
        "fn f(&self, n: usize) -> usize { *self as usize + n }",
        "fn f(&mut self) -> usize { *self as usize }",
        "fn f(self: &Self) -> usize { *self as usize }",
        "fn f<T>(&self) -> usize { *self as usize }",
        // The generated name is the owner's own.
        "fn f(&self) -> usize { let ripr_receiver_discriminant = 1; *self as usize }",
    ] {
        assert_eq!(free_form(method, declaration)?, None, "{method}");
    }
    Ok(())
}

#[test]
fn a_discriminant_the_cast_type_cannot_hold_is_not_read() -> Result<(), String> {
    // `Kind::B as u8` wraps 300 to 44 and `Kind::C as u8` wraps -1 to 255.
    assert_eq!(
        free_form(
            "fn f(&self) -> u8 { *self as u8 }",
            "enum Kind { A, B = 300 }"
        )?,
        None
    );
    assert_eq!(
        free_form(
            "fn f(&self) -> u8 { *self as u8 }",
            "enum Kind { A, C = -1 }"
        )?,
        None
    );
    assert_eq!(
        free_form(
            "fn f(&self) -> i16 { *self as i16 }",
            "enum Kind { A, C = -1 }"
        )?,
        Some(
            "fn f(ripr_receiver_discriminant: i16) -> i16 { ripr_receiver_discriminant }"
                .to_string()
        )
    );
    Ok(())
}
