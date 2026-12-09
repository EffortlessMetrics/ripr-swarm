#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::related_tests"))]
use super::super::owner_call_is_direct;
use super::{ReceiverKind, receiver_kind};
use crate::analysis::RustIndex;
use crate::analysis::facts::{FunctionContainer, FunctionFact};
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use std::path::{Path, PathBuf};

/// `Unit` keeps the default `advance`; `Fast` overrides it.
const COUNTER: &str = "pub trait Counter {\n    fn step(&self) -> u32;\n    fn advance(&self) -> u32 { 4 * self.step() }\n}\n\
    pub struct Unit;\npub struct Fast;\n\
    impl Counter for Unit {\n    fn step(&self) -> u32 { 2 }\n}\n\
    impl Counter for Fast {\n    fn step(&self) -> u32 { 2 }\n    fn advance(&self) -> u32 { 8 }\n}\n";

/// `Square` implements `Shape::area` and also has an inherent `area(&self)`.
const SHAPE: &str = "pub trait Shape {\n    fn area(&self) -> u32;\n}\npub struct Square(pub u32);\n\
    impl Shape for Square {\n    fn area(&self) -> u32 { self.0 * self.0 }\n}\n\
    impl Square {\n    pub fn area(&self) -> u32 { 9 }\n}\n";

/// A parser-backed index of `production` followed by one test whose body
/// is `test_body`, so containers and symbol ids are the pipeline's own.
fn parsed_index(production: &str, test_body: &str) -> Result<RustIndex, String> {
    let source = format!(
        "{production}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{ {test_body} }}\n}}\n"
    );
    let path = Path::new("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(path, &source)?;
    let mut index = RustIndex::default();
    index.extend_tests(facts.tests.iter().cloned());
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(PathBuf::from(path), facts);
    Ok(index)
}

/// Which owner a case means.
#[derive(Clone, Copy)]
enum Owner {
    /// The `Counter` trait declaration's default `advance`. Its symbol id
    /// carries no `impl` segment, so it is selected by its container.
    DefaultAdvance,
    /// The function whose symbol id ends in this suffix.
    IdSuffix(&'static str),
}

fn is_owner(function: &FunctionFact, owner: Owner) -> bool {
    match owner {
        Owner::DefaultAdvance => {
            function.name == "advance"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Trait { trait_name } if trait_name == "Counter"
                )
        }
        Owner::IdSuffix(suffix) => function.id.0.ends_with(suffix),
    }
}

/// Whether `ripr check`'s owner-call relation credits the one test as a
/// direct call of `owner`.
fn direct(production: &str, owner: Owner, test_body: &str) -> Result<bool, String> {
    let index = parsed_index(production, test_body)?;
    let functions = index.functions();
    let mut owners = functions
        .iter()
        .filter(|function| is_owner(function, owner));
    let (Some(owner), None) = (owners.next(), owners.next()) else {
        return Err("exactly one owner matches".to_string());
    };
    let tests = index.tests();
    let (Some(test), None) = (tests.iter().next(), tests.iter().nth(1)) else {
        return Err("exactly one test is indexed".to_string());
    };
    if !test.body.contains(owner.name.as_str()) {
        return Err(format!("the test body names `{}`", owner.name));
    }
    Ok(owner_call_is_direct(test, owner, &index))
}

/// The parsed index holds exactly the default and `Fast`'s override, so a
/// changed container or id fails loudly instead of every case below passing
/// on a missing owner.
#[test]
fn the_default_method_owner_is_the_trait_declaration() -> Result<(), String> {
    let index = parsed_index(COUNTER, "Unit.advance();")?;
    let functions = index.functions();
    let advances: Vec<&FunctionFact> = functions
        .iter()
        .filter(|function| function.name == "advance")
        .collect();
    assert_eq!(advances.len(), 2);
    assert_eq!(
        advances
            .iter()
            .filter(|function| is_owner(function, Owner::DefaultAdvance))
            .count(),
        1
    );
    assert!(
        advances
            .iter()
            .any(|function| function.id.0.ends_with("impl Counter for Fast::advance")),
        "{:?}",
        advances
            .iter()
            .map(|function| function.id.0.as_str())
            .collect::<Vec<_>>()
    );
    Ok(())
}

/// #15273: every call resolves to `Fast`, whose impl overrides the default,
/// so the default never runs.
#[test]
fn calls_on_an_overriding_type_do_not_reach_the_default() -> Result<(), String> {
    for body in [
        "assert_eq!(Fast.advance(), 8);",
        "assert_eq!(Counter::advance(&Fast), 8);",
        "assert_eq!(<Fast as Counter>::advance(&Fast), 8);",
        "assert_eq!(Fast.advance(), 8); assert_eq!(Counter::advance(&Fast), 8);",
    ] {
        assert!(!direct(COUNTER, Owner::DefaultAdvance, body)?, "{body}");
    }
    Ok(())
}

/// A call on a type that keeps the default, one ripr cannot type, a mix, or
/// a path value keeps the direct relation: the default may run.
#[test]
fn a_call_that_may_run_the_default_keeps_the_relation() -> Result<(), String> {
    for body in [
        "assert_eq!(Unit.advance(), 8);",
        "assert_eq!(Counter::advance(&Unit), 8);",
        "assert_eq!(Fast.advance(), 8); assert_eq!(Unit.advance(), 8);",
        "let c = make(); assert_eq!(c.advance(), 8);",
        "fn run<C: Counter>(c: &C) -> u32 { c.advance() } assert_eq!(run(&Unit), 8);",
        "assert_eq!(Fast.advance(), 8); let f = Counter::advance; assert_eq!(f(&Unit), 8);",
    ] {
        assert!(direct(COUNTER, Owner::DefaultAdvance, body)?, "{body}");
    }
    Ok(())
}

const TRAIT_AREA: Owner = Owner::IdSuffix("impl Shape for Square::area");

/// #15273: method-call syntax on `Square` runs the inherent `area` first.
#[test]
fn method_calls_taken_by_an_inherent_twin_do_not_reach_the_trait_impl() -> Result<(), String> {
    for body in [
        "assert_eq!(Square(3).area(), 9);",
        "let s = Square(3); assert_eq!(s.area(), 9);",
    ] {
        assert!(!direct(SHAPE, TRAIT_AREA, body)?, "{body}");
    }
    Ok(())
}

/// A test that names the trait may dispatch through it (`Shape::area`,
/// `<Square as Shape>`, `dyn Shape`), so it keeps the relation.
#[test]
fn a_trait_spelling_keeps_the_relation() -> Result<(), String> {
    for body in [
        "assert_eq!(Shape::area(&Square(3)), 9);",
        "assert_eq!(<Square as Shape>::area(&Square(3)), 9);",
        "let s: &dyn Shape = &Square(3); assert_eq!(s.area(), 9); assert_eq!(Square(3).area(), 9);",
    ] {
        assert!(direct(SHAPE, TRAIT_AREA, body)?, "{body}");
    }
    Ok(())
}

/// A twin with no `self`, or with another receiver kind, does not take the
/// method call first: method probing reaches a trait impl's `&self` step
/// before an inherent `&mut self`, and a by-value trait impl before an
/// inherent `&self`.
#[test]
fn a_twin_with_another_receiver_kind_keeps_the_relation() -> Result<(), String> {
    for twin in ["pub fn area()", "pub fn area(&mut self)"] {
        let production = SHAPE.replace("pub fn area(&self)", twin);
        assert!(
            direct(&production, TRAIT_AREA, "assert_eq!(Square(3).area(), 9);")?,
            "{twin}"
        );
    }
    let by_value = SHAPE
        .replace("fn area(&self) -> u32;", "fn area(self) -> u32;")
        .replace(
            "fn area(&self) -> u32 { self.0 * self.0 }",
            "fn area(self) -> u32 { self.0 * self.0 }",
        );
    assert!(direct(
        &by_value,
        TRAIT_AREA,
        "assert_eq!(Square(3).area(), 9);"
    )?);
    Ok(())
}

/// `Square` implements `Shape::area(&self)` and has an inherent `area(self)`.
fn by_value_twin() -> String {
    SHAPE.replace("pub fn area(&self)", "pub fn area(self)")
}

/// #15428: an owned `Square` receiver starts method probing at the by-value
/// step, which finds the inherent `area(self)` before the `&` step reaches
/// the trait impl.
#[test]
fn an_owned_receiver_runs_an_inherent_by_value_twin_first() -> Result<(), String> {
    let production = by_value_twin();
    for body in [
        "assert_eq!(Square(3).area(), 9);",
        "let s = Square(3); assert_eq!(s.area(), 9);",
        "let mut s = Square(3); s.0 = 4; assert_eq!(s.area(), 9);",
        "assert_eq!(Square::area(Square(3)), 9);",
        "assert_eq!(Square(3).area(), 9); let s = Square(4); assert_eq!(s.area(), 9);",
        "assert_eq!((Square(3)).area(), 9);",
        "assert_eq!(( Square(3) ).area(), 9);",
    ] {
        assert!(!direct(&production, TRAIT_AREA, body)?, "{body}");
    }
    Ok(())
}

/// A borrowed receiver starts probing at `&Square`, where the trait's
/// `&self` method is a by-value match and comes before the inherent
/// `area(self)`. A borrow inside grouping parentheses, a parenthesised
/// tuple, and a test where one call of several may run the trait impl keep
/// the relation too.
#[test]
fn a_receiver_not_established_as_owned_keeps_the_relation() -> Result<(), String> {
    let production = by_value_twin();
    for body in [
        "assert_eq!((&Square(3)).area(), 9);",
        "let s = &Square(3); assert_eq!(s.area(), 9);",
        "let s: &Square = &Square(3); assert_eq!(s.area(), 9);",
        "assert_eq!((&Square(3)).area(), 9); assert_eq!((&(Square(3))).area(), 9);",
        "assert_eq!(Square(3).area(), 9); let s = &Square(4); assert_eq!(s.area(), 9);",
    ] {
        assert!(direct(&production, TRAIT_AREA, body)?, "{body}");
    }
    Ok(())
}

/// A constructor call is read as an owned receiver only when the type's
/// indexed constructor returns `Self` by value. `fn new() -> &'static Square`
/// hands the call a borrowed `Square`, which reaches the trait's `&self`
/// method first, so the relation stays; the same calls of a `new` returning
/// `Self` run the inherent by-value twin.
#[test]
fn a_constructor_is_owned_only_when_it_returns_self() -> Result<(), String> {
    let borrowed = by_value_twin().replace(
        "impl Square {",
        "impl Square {\n    pub fn new() -> &'static Square { &Square(4) }",
    );
    let owned = by_value_twin().replace(
        "impl Square {",
        "impl Square {\n    pub fn new() -> Self { Square(4) }",
    );
    for body in [
        "let s = Square::new(); assert_eq!(s.area(), 16);",
        "assert_eq!(Square::new().area(), 16);",
    ] {
        assert!(direct(&borrowed, TRAIT_AREA, body)?, "borrowed: {body}");
        assert!(!direct(&owned, TRAIT_AREA, body)?, "owned: {body}");
    }
    assert!(!direct(
        &borrowed,
        TRAIT_AREA,
        "let s: Square = Square(4); assert_eq!(s.area(), 16);"
    )?);
    // A qualified borrowed return names the type and is still a borrow, and
    // an inherent `default` or `from` is read by its own declared return.
    let bodies = |constructor: &str| {
        [
            format!("let s = Square::{constructor}; assert_eq!(s.area(), 16);"),
            format!("assert_eq!(Square::{constructor}.area(), 16);"),
        ]
    };
    for (written, call) in [
        (
            "pub fn new() -> &'static crate::Square { &Square(4) }",
            "new()",
        ),
        (
            "pub fn default() -> &'static Square { &Square(4) }",
            "default()",
        ),
        (
            "pub fn from(_: u32) -> &'static Square { &Square(4) }",
            "from(4)",
        ),
    ] {
        let production =
            by_value_twin().replace("impl Square {", &format!("impl Square {{\n    {written}"));
        for body in bodies(call) {
            assert!(direct(&production, TRAIT_AREA, &body)?, "{written}: {body}");
        }
    }
    let derived = format!(
        "{}impl Default for Square {{\n    fn default() -> Self {{ Square(4) }}\n}}\n\
         impl From<u32> for Square {{\n    fn from(side: u32) -> Self {{ Square(side) }}\n}}\n",
        by_value_twin()
    );
    for call in ["default()", "from(4)"] {
        for body in bodies(call) {
            assert!(!direct(&derived, TRAIT_AREA, &body)?, "trait impl: {body}");
        }
    }
    Ok(())
}

/// The by-value rule orders every pair of kinds: an inherent `&self` comes
/// before a trait `&mut self` for an owned receiver, and no inherent kind
/// comes before a by-value trait method.
#[test]
fn an_earlier_twin_step_is_read_for_each_receiver_kind() -> Result<(), String> {
    let exclusive_trait = SHAPE
        .replace("fn area(&self) -> u32;", "fn area(&mut self) -> u32;")
        .replace(
            "fn area(&self) -> u32 { self.0 * self.0 }",
            "fn area(&mut self) -> u32 { self.0 * self.0 }",
        );
    let owned = "let mut s = Square(3); assert_eq!(s.area(), 9);";
    assert!(!direct(&exclusive_trait, TRAIT_AREA, owned)?);
    let exclusive_both = exclusive_trait.replace("pub fn area(&self)", "pub fn area(self)");
    assert!(!direct(&exclusive_both, TRAIT_AREA, owned)?);
    assert!(direct(
        &exclusive_both,
        TRAIT_AREA,
        "let s = &mut Square(3); assert_eq!(s.area(), 9);"
    )?);
    Ok(())
}

/// An override the test build may not compile, a namesake `Fast` in another
/// module, or an override of one instantiation of a generic trait does not
/// establish that `Fast.advance()` skips the default.
#[test]
fn an_override_that_may_not_apply_keeps_the_relation() -> Result<(), String> {
    let gated = COUNTER.replace(
        "    fn advance(&self) -> u32 { 8 }\n",
        "    #[cfg(any())]\n    fn advance(&self) -> u32 { 8 }\n",
    );
    let namesake = format!("{COUNTER}pub mod other {{\n    pub struct Fast;\n}}\n");
    for production in [gated, namesake] {
        assert!(
            direct(
                &production,
                Owner::DefaultAdvance,
                "assert_eq!(Fast.advance(), 8);"
            )?,
            "{production}"
        );
    }
    let generic = "pub trait Counter<T> {\n    fn step(&self) -> u32;\n    fn advance(&self) -> u32 { 4 * self.step() }\n}\n\
        pub struct Fast;\n\
        impl Counter<u8> for Fast {\n    fn step(&self) -> u32 { 2 }\n    fn advance(&self) -> u32 { 8 }\n}\n\
        impl Counter<u16> for Fast {\n    fn step(&self) -> u32 { 2 }\n}\n";
    assert!(direct(
        generic,
        Owner::DefaultAdvance,
        "assert_eq!(<Fast as Counter<u16>>::advance(&Fast), 8);"
    )?);
    Ok(())
}

/// A cfg-gated twin, a namesake `Square`, or a generic self type whose
/// inherent impl may carry bounds keeps the relation.
#[test]
fn a_twin_that_may_not_apply_keeps_the_relation() -> Result<(), String> {
    let gated = SHAPE.replace(
        "    pub fn area(&self) -> u32 { 9 }\n",
        "    #[cfg(any())]\n    pub fn area(&self) -> u32 { 9 }\n",
    );
    let namesake = format!("{SHAPE}pub mod other {{\n    pub struct Square;\n}}\n");
    for production in [gated, namesake] {
        assert!(
            direct(&production, TRAIT_AREA, "assert_eq!(Square(3).area(), 9);")?,
            "{production}"
        );
    }
    let generic = "pub trait Shape {\n    fn area(&self) -> u32;\n}\npub struct Square<T>(pub T);\n\
        impl<T> Shape for Square<T> {\n    fn area(&self) -> u32 { 4 }\n}\n\
        impl<T: Copy> Square<T> {\n    pub fn area(&self) -> u32 { 9 }\n}\n";
    assert!(direct(
        generic,
        Owner::IdSuffix("impl Shape for Square<T>::area"),
        "assert_eq!(Square(String::new()).area(), 4);"
    )?);
    Ok(())
}

/// A gate on the enclosing `impl`, a `mod` or the file may compile the
/// override or twin out of the test build, and a private twin is skipped by
/// callers outside its module, so each keeps the relation.
#[test]
fn an_enclosing_gate_or_private_twin_keeps_the_relation() -> Result<(), String> {
    let gated_impl = COUNTER.replace(
        "impl Counter for Fast {",
        "#[cfg(feature = \"fast\")]\nimpl Counter for Fast {",
    );
    let gated_mod = "pub trait Counter {\n    fn step(&self) -> u32;\n    fn advance(&self) -> u32 { 4 * self.step() }\n}\n\
        pub struct Fast;\n\
        impl Counter for Fast {\n    fn step(&self) -> u32 { 2 }\n}\n\
        #[cfg(feature = \"fast\")]\nmod fast {\n    impl super::Counter for super::Fast {\n        fn step(&self) -> u32 { 2 }\n        fn advance(&self) -> u32 { 8 }\n    }\n}\n"
        .to_string();
    for production in [gated_impl, gated_mod] {
        assert!(
            direct(
                &production,
                Owner::DefaultAdvance,
                "assert_eq!(Fast.advance(), 8);"
            )?,
            "{production}"
        );
    }
    let private_twin = SHAPE.replace(
        "    pub fn area(&self) -> u32 { 9 }\n",
        "    fn area(&self) -> u32 { 9 }\n",
    );
    let gated_twin_mod = SHAPE.replace(
        "impl Square {\n    pub fn area(&self) -> u32 { 9 }\n}\n",
        "#[cfg(feature = \"twin\")]\nmod twin {\n    impl super::Square {\n        pub fn area(&self) -> u32 { 9 }\n    }\n}\n",
    );
    for production in [private_twin, gated_twin_mod] {
        assert!(
            direct(&production, TRAIT_AREA, "assert_eq!(Square(3).area(), 9);")?,
            "{production}"
        );
    }
    Ok(())
}

/// The earlier-step refusal takes only a twin every module can call: a
/// restricted `pub(crate)` by-value twin may be invisible where the test
/// calls, so the relation stays, while the plain `pub` twin refuses it.
#[test]
fn a_restricted_earlier_step_twin_keeps_the_relation() -> Result<(), String> {
    let body = "assert_eq!(Square(3).area(), 9);";
    let restricted = by_value_twin().replace("pub fn area(self)", "pub(crate) fn area(self)");
    assert!(direct(&restricted, TRAIT_AREA, body)?);
    assert!(!direct(&by_value_twin(), TRAIT_AREA, body)?);
    Ok(())
}

/// With no indexed `default` on the type, `Square::default()` is read as the
/// standard trait's owned `Self` only when no workspace trait provides an
/// associated function of that name, which could return a borrow.
#[test]
fn a_workspace_trait_providing_the_constructor_keeps_the_relation() -> Result<(), String> {
    let provided = format!(
        "{}pub trait Make {{\n    fn default() -> &'static Square {{ &Square(3) }}\n}}\nimpl Make for Square {{}}\n",
        by_value_twin()
    );
    for body in [
        "assert_eq!(Square::default().area(), 9);",
        "let s = Square::default(); assert_eq!(s.area(), 9);",
    ] {
        assert!(direct(&provided, TRAIT_AREA, body)?, "provided: {body}");
        assert!(
            !direct(&by_value_twin(), TRAIT_AREA, body)?,
            "standard: {body}"
        );
    }
    Ok(())
}

/// #16352: a typed `self: &Self`, `self: &mut Self` or `self: Self` is the
/// same receiver as `&self`, `&mut self` or `self`, and a generic bound's
/// `FnMut(&u32) -> u32` is not the parameter list. The shorthand spellings
/// read as before.
#[test]
fn the_receiver_is_read_from_the_parameter_list() {
    for (signature, kind) in [
        ("fn area(self) -> u32 {}", ReceiverKind::Value),
        ("fn area(mut self) -> u32 {}", ReceiverKind::Value),
        ("fn area(&self) -> u32 {}", ReceiverKind::Shared),
        ("fn area<'a>(&'a self) -> u32 {}", ReceiverKind::Shared),
        (
            "fn area<'a>(&'a mut self) -> u32 {}",
            ReceiverKind::Exclusive,
        ),
        ("fn into_iter(self: &Self) -> u32 {}", ReceiverKind::Shared),
        (
            "fn into_iter<'a>(self: &'a Self) -> u32 {}",
            ReceiverKind::Shared,
        ),
        (
            "fn into_iter(self: &mut Self) -> u32 {}",
            ReceiverKind::Exclusive,
        ),
        (
            "fn into_iter(self: &'a mut Self) {}",
            ReceiverKind::Exclusive,
        ),
        ("fn into_iter(self: Self) -> u32 {}", ReceiverKind::Value),
        (
            "fn into_iter(mut self: Self) -> u32 {}",
            ReceiverKind::Value,
        ),
        (
            "fn map<F: FnMut(&u32) -> u32>(&self, f: F) {}",
            ReceiverKind::Shared,
        ),
        (
            "fn map<F: FnMut(&u32) -> u32>(&mut self, f: F) {}",
            ReceiverKind::Exclusive,
        ),
        (
            "fn map<F: FnOnce(Self) -> Vec<u8>>(self, f: F) {}",
            ReceiverKind::Value,
        ),
        (
            "fn map<const N: usize = { 1 > 0 } >(&self) {}",
            ReceiverKind::Shared,
        ),
        ("fn r#type(&self) {}", ReceiverKind::Shared),
        // A comment between the signature's tokens hides nothing (#16419).
        (
            "fn area /* units */ (&self) -> u32 {}",
            ReceiverKind::Shared,
        ),
        ("fn /* note */ area(&mut self) {}", ReceiverKind::Exclusive),
        ("fn area // units\n(self) {}", ReceiverKind::Value),
        (
            "fn map<F /* f */: FnMut(&u32) -> u32>(/* recv */ &self) {}",
            ReceiverKind::Shared,
        ),
        // A name with a combining mark is read whole.
        ("fn cafe\u{301}(&self) {}", ReceiverKind::Shared),
        // A char literal's bracket closes nothing; a lifetime stays code
        // (#16419 review).
        (
            "fn area<T: Marker<'>'>>(&self, value: T) {}",
            ReceiverKind::Shared,
        ),
        (
            "fn area<T: Marker<'\\''>, 'a>(&'a self, value: T) {}",
            ReceiverKind::Shared,
        ),
        (
            "fn area<T: Marker<'\\u{3e}'>>(&mut self, value: T) {}",
            ReceiverKind::Exclusive,
        ),
        (
            "fn area<'a, T: 'a>(&'a self, value: T) {}",
            ReceiverKind::Shared,
        ),
    ] {
        assert_eq!(receiver_kind(signature), Some(kind), "{signature}");
    }
}

/// A smart-pointer receiver is none of the three probing steps, and a
/// signature this cannot read (unbalanced generics, no parameter list, a
/// non-`self` first parameter) reads as no receiver.
#[test]
fn a_smart_pointer_or_unreadable_receiver_is_not_read() {
    for signature in [
        "fn into_iter(self: Box<Self>) {}",
        "fn into_iter(self: Rc<Self>) {}",
        "fn into_iter(self: Arc<Self>) {}",
        "fn into_iter(self: Pin<&mut Self>) {}",
        "fn into_iter(self: &Box<Self>) {}",
        "fn map<F: FnMut(&u32) -> u32(&self) {}",
        "fn map<F: FnMut(&u32) -> u32>(f: F) {}",
        "fn area() -> u32 {}",
        "fn area(other: &Self) -> u32 {}",
        "struct Area(u32);",
        "fn area /* unterminated (&self) {}",
    ] {
        assert_eq!(receiver_kind(signature), None, "{signature}");
    }
}

/// #16352 on the owner-call path: an inherent twin spelled `self: &Self`
/// takes `Square(3).area()` like `&self` does, and one behind a generic
/// bound's parentheses does too; a `self: Box<Self>` twin keeps the
/// relation.
#[test]
fn a_typed_or_generic_twin_receiver_is_read_on_the_owner_call_path() -> Result<(), String> {
    let body = "assert_eq!(Square(3).area(), 9);";
    for twin in [
        "pub fn area(self: &Self)",
        "pub fn area<F: FnMut(&u32) -> u32>(&self)",
    ] {
        let production = SHAPE.replace("pub fn area(&self)", twin);
        assert!(production.contains(twin), "{twin}");
        assert!(!direct(&production, TRAIT_AREA, body)?, "{twin}");
    }
    let boxed = SHAPE.replace("pub fn area(&self)", "pub fn area(self: Box<Self>)");
    assert!(boxed.contains("self: Box<Self>"));
    assert!(direct(&boxed, TRAIT_AREA, body)?);
    Ok(())
}
