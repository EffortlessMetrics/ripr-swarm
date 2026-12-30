#![cfg(not(ripr_lib_test_skip = "analysis::classify::related_tests"))]
use super::super::owner_call_is_direct;
use crate::analysis::RustIndex;
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use std::path::{Path, PathBuf};

/// `BytesMut` and `Limit` both implement `BufMut::advance_mut`, and each is
/// built by an associated function the text receiver rule does not know.
const BUF: &str = "pub trait BufMut {\n    fn advance_mut(&mut self, cnt: usize);\n}\n\
    pub struct BytesMut { len: usize, cap: usize }\n\
    pub struct Limit { left: usize }\n\
    impl BytesMut {\n\
    pub fn with_capacity(capacity: usize) -> BytesMut { BytesMut { len: 0, cap: capacity } }\n\
    pub fn try_with(capacity: usize) -> Option<BytesMut> { Some(BytesMut { len: 0, cap: capacity }) }\n\
    }\n\
    impl Limit {\n    pub fn of(left: usize) -> Limit { Limit { left } }\n}\n\
    impl BufMut for BytesMut {\n    fn advance_mut(&mut self, cnt: usize) { if cnt > self.cap - self.len { panic!() } self.len += cnt; }\n}\n\
    impl BufMut for Limit {\n    fn advance_mut(&mut self, cnt: usize) { self.left -= cnt; }\n}\n";

const BYTES_MUT_ADVANCE: &str = "impl BufMut for BytesMut::advance_mut";

/// A call on a `BytesMut` built by `with_capacity`.
const TYPED_CALL: &str = "let mut b = BytesMut::with_capacity(8); b.advance_mut(1);";

/// A parser-backed index of `production` followed by one test whose body
/// is `test_body`, so containers and symbol ids are the pipeline's own.
fn parsed_index(production: &str, test_body: &str) -> Result<RustIndex, String> {
    parsed_source(&format!(
        "{production}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{ {test_body} }}\n}}\n"
    ))
}

/// An index over one `src/lib.rs` holding `source` as written.
fn parsed_source(source: &str) -> Result<RustIndex, String> {
    let path = Path::new("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(path, source)?;
    let mut index = RustIndex::default();
    index.extend_tests(facts.tests.iter().cloned());
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(PathBuf::from(path), facts);
    Ok(index)
}

/// An index over several files of the root package, whose library is
/// named `krate`: the shape an integration test under `tests/` sees.
fn parsed_package(files: &[(&str, &str)], krate: &str) -> Result<RustIndex, String> {
    let mut index = RustIndex::default();
    for (path, source) in files {
        let path = Path::new(path);
        let facts = RaRustSyntaxAdapter.summarize_file(path, source)?;
        index.extend_tests(facts.tests.iter().cloned());
        index.extend_functions(facts.functions.iter().cloned());
        index.insert_file_only(PathBuf::from(path), facts);
    }
    index.package_names.insert(krate.to_string());
    index.root_library_name = Some(krate.to_string());
    Ok(index)
}

/// Whether `ripr check`'s owner-call relation credits the one test as a
/// direct call of the one function whose symbol id ends in `owner_suffix`.
fn direct(production: &str, owner_suffix: &str, test_body: &str) -> Result<bool, String> {
    direct_in(&parsed_index(production, test_body)?, owner_suffix)
}

/// [`direct`] over an index whose one test module is written by the caller.
fn direct_in(index: &RustIndex, owner_suffix: &str) -> Result<bool, String> {
    let functions = index.functions();
    let mut owners = functions
        .iter()
        .filter(|function| function.id.0.ends_with(owner_suffix));
    let (Some(owner), None) = (owners.next(), owners.next()) else {
        return Err(format!("exactly one owner ends in `{owner_suffix}`"));
    };
    let tests = index.tests();
    let (Some(test), None) = (tests.iter().next(), tests.iter().nth(1)) else {
        return Err("exactly one test is indexed".to_string());
    };
    if !test.body.contains(owner.name.as_str()) {
        return Err(format!("the test body names `{}`", owner.name));
    }
    Ok(owner_call_is_direct(test, owner, index))
}

/// A receiver built by an indexed associated function that returns the
/// impl's own type runs that type's trait impl.
#[test]
fn a_receiver_built_by_an_indexed_constructor_reaches_the_trait_impl() -> Result<(), String> {
    for body in [
        TYPED_CALL,
        "BytesMut::with_capacity(8).advance_mut(1);",
        "let mut b = BytesMut::with_capacity(8); { b.advance_mut(1); }",
        "let mut b = BytesMut::with_capacity(8); (&mut b).advance_mut(1);",
        // #20447: the declared `Option<BytesMut>` types the unwrapped binding.
        "let mut b = BytesMut::try_with(8).unwrap(); b.advance_mut(1);",
    ] {
        assert!(direct(BUF, BYTES_MUT_ADVANCE, body)?, "{body}");
    }
    Ok(())
}

/// The same calls do not reach the sibling impl on `Limit`, and a `Limit`
/// receiver does not reach `BytesMut`'s.
#[test]
fn a_typed_receiver_reaches_only_its_own_types_impl() -> Result<(), String> {
    assert!(!direct(
        BUF,
        "impl BufMut for Limit::advance_mut",
        TYPED_CALL
    )?);
    let limit = "let mut l = Limit::of(8); l.advance_mut(1);";
    assert!(!direct(BUF, BYTES_MUT_ADVANCE, limit)?);
    assert!(direct(BUF, "impl BufMut for Limit::advance_mut", limit)?);
    Ok(())
}

/// A receiver whose type the index does not establish keeps the name-only
/// relation: an unknown function, a return still wrapped, a later rebinding to
/// another type, and a binding from an expired block.
#[test]
fn a_receiver_the_index_cannot_type_stays_name_only() -> Result<(), String> {
    for body in [
        "let mut b = make(); b.advance_mut(1);",
        "let mut b = BytesMut::try_with(8); b.advance_mut(1);",
        "let mut b = BytesMut::with_capacity(8); let mut b = Limit::of(8); b.advance_mut(1);",
        "{ let mut b = BytesMut::with_capacity(8); } b.advance_mut(1);",
        "let mut b = BytesMut::missing(8); b.advance_mut(1);",
    ] {
        assert!(!direct(BUF, BYTES_MUT_ADVANCE, body)?, "{body}");
    }
    Ok(())
}

/// With a receiver of the impl's type, method-call syntax still runs another
/// method when the type has one of that name, or when an impl the index does
/// not list could define one. Each addition to `BUF` withholds the relation
/// that `BUF` alone grants.
#[test]
fn another_method_of_the_name_on_the_type_withholds_the_relation() -> Result<(), String> {
    assert!(direct(BUF, BYTES_MUT_ADVANCE, TYPED_CALL)?);
    for (rival, addition) in [
        (
            "an inherent method taken at the by-value step",
            "impl BytesMut {\n    pub fn advance_mut(self, _cnt: usize) {}\n}\n",
        ),
        (
            "another trait's method on the type",
            "pub trait Other {\n    fn advance_mut(&mut self, cnt: usize);\n}\n\
             impl Other for BytesMut {\n    fn advance_mut(&mut self, _cnt: usize) {}\n}\n",
        ),
        (
            "another trait's default body",
            "pub trait Other {\n    fn advance_mut(&mut self, _cnt: usize) {}\n}\n\
             impl Other for BytesMut {}\n",
        ),
        (
            "a blanket impl",
            "pub trait Wide {\n    fn advance_mut(&mut self, cnt: usize);\n}\n\
             impl<T> Wide for T {\n    fn advance_mut(&mut self, _cnt: usize) {}\n}\n",
        ),
        (
            "a macro that writes an impl for the type",
            "pub trait Other {\n    fn advance_mut(&mut self, cnt: usize);\n}\n\
             macro_rules! forward {\n    ($t:ty) => {\n        impl Other for $t {\n            fn advance_mut(&mut self, _cnt: usize) {}\n        }\n    };\n}\n\
             forward!(BytesMut);\n",
        ),
        (
            "an inherent method on an alias of the type",
            "pub type Buffer = BytesMut;\nimpl Buffer {\n    pub fn advance_mut(self, _cnt: usize) {}\n}\n",
        ),
        (
            "an inherent method on a renamed import of the type",
            "pub mod view {\n    use super::BytesMut as Buffer;\n    impl Buffer {\n        pub fn advance_mut(self, _cnt: usize) {}\n    }\n}\n",
        ),
        (
            "a default body of a second trait that shares the owner trait's name",
            "pub mod other {\n    pub trait BufMut: Sized {\n        fn advance_mut(self, _cnt: usize) {}\n    }\n    impl BufMut for super::BytesMut {}\n}\n",
        ),
        (
            "a macro call in the type's impl that writes the method",
            "macro_rules! by_value {\n    () => {\n        pub fn advance_mut(self, _cnt: usize) {}\n    };\n}\n\
             impl BytesMut {\n    by_value!();\n}\n",
        ),
        (
            "an alias written across lines, with a comment",
            "pub type /* same type */\nBuffer = BytesMut;\nimpl Buffer {\n    pub fn advance_mut(self, _cnt: usize) {}\n}\n",
        ),
        (
            "an alias whose name another module declares as a struct",
            "pub type Buffer = BytesMut;\nimpl Buffer {\n    pub fn advance_mut(self, _cnt: usize) {}\n}\n\
             mod unrelated {\n    pub struct Buffer;\n}\n",
        ),
        (
            "a renamed import whose name another module declares as a struct",
            "pub mod view {\n    use super::BytesMut as Buffer;\n    impl Buffer {\n        pub fn advance_mut(self, _cnt: usize) {}\n    }\n}\n\
             mod unrelated {\n    pub struct Buffer;\n}\n",
        ),
        (
            "an alias local to a function, whose name another module declares as a struct",
            "fn local_items() {\n    type Buffer = BytesMut;\n    impl Buffer {\n        pub fn advance_mut(self, _cnt: usize) {}\n    }\n}\n\
             mod unrelated {\n    pub struct Buffer;\n}\n",
        ),
        (
            "a renamed import local to a function, whose name another module declares as a struct",
            "fn local_items() {\n    use crate::BytesMut as Buffer;\n    impl Buffer {\n        pub fn advance_mut(self, _cnt: usize) {}\n    }\n}\n\
             mod unrelated {\n    pub struct Buffer;\n}\n",
        ),
        (
            "a macro call in an impl on an alias another module declares as a struct",
            "macro_rules! by_value {\n    () => {\n        pub fn advance_mut(self, _cnt: usize) {}\n    };\n}\n\
             pub type Buffer = BytesMut;\nimpl Buffer {\n    by_value!();\n}\n\
             mod unrelated {\n    pub struct Buffer;\n}\n",
        ),
        (
            "a macro call in an impl on an alias of the type",
            "macro_rules! by_value {\n    () => {\n        pub fn advance_mut(self, _cnt: usize) {}\n    };\n}\n\
             pub type Buffer = BytesMut;\nimpl Buffer {\n    by_value!();\n}\n",
        ),
        (
            "a macro call in a trait body that writes a provided method",
            "macro_rules! provided {\n    () => {\n        fn advance_mut(self, _cnt: usize) {}\n    };\n}\n\
             pub trait Other: Sized {\n    provided!();\n}\nimpl Other for BytesMut {}\n",
        ),
        (
            "a second type of the same name",
            "pub mod other {\n    pub struct BytesMut;\n}\n",
        ),
    ] {
        let production = format!("{BUF}{addition}");
        assert!(
            !direct(&production, BYTES_MUT_ADVANCE, TYPED_CALL)?,
            "{rival}"
        );
    }
    Ok(())
}

/// An impl for a reference to the type, or one of two impls that share a
/// generic type's name, is not selected by a value the constructor returns.
#[test]
fn an_impl_the_type_name_does_not_select_stays_name_only() -> Result<(), String> {
    let by_reference = "pub trait BufMut {\n    fn advance_mut(&mut self, cnt: usize);\n}\n\
        pub struct BytesMut { len: usize }\npub struct Limit { left: usize }\n\
        impl BytesMut {\n    pub fn with_capacity(_capacity: usize) -> BytesMut { BytesMut { len: 0 } }\n}\n\
        impl BufMut for &BytesMut {\n    fn advance_mut(&mut self, _cnt: usize) {}\n}\n\
        impl BufMut for Limit {\n    fn advance_mut(&mut self, cnt: usize) { self.left -= cnt; }\n}\n";
    assert!(!direct(
        by_reference,
        "impl BufMut for &BytesMut::advance_mut",
        TYPED_CALL
    )?);
    let instantiations = "pub trait BufMut {\n    fn advance_mut(&mut self, cnt: usize);\n}\n\
        pub struct Wrap<T>(pub T);\n\
        impl<T> Wrap<T> {\n    pub fn of(value: T) -> Wrap<T> { Wrap(value) }\n}\n\
        impl BufMut for Wrap<u8> {\n    fn advance_mut(&mut self, cnt: usize) { self.0 += cnt as u8; }\n}\n\
        impl BufMut for Wrap<u16> {\n    fn advance_mut(&mut self, cnt: usize) { self.0 += cnt as u16; }\n}\n";
    assert!(!direct(
        instantiations,
        "impl BufMut for Wrap<u8>::advance_mut",
        "let mut w = Wrap::of(1u8); w.advance_mut(1);"
    )?);
    Ok(())
}

/// A generic type with one impl of the trait is selected by its name, and an
/// overridden default of the owner's own trait does not compete with it.
#[test]
fn a_generic_type_with_one_impl_reaches_it() -> Result<(), String> {
    let chain = "pub trait BufMut {\n    fn advance_mut(&mut self, _cnt: usize) {}\n}\n\
        pub struct Limit { left: usize }\n\
        impl Limit {\n    pub fn of(left: usize) -> Limit { Limit { left } }\n}\n\
        impl BufMut for Limit {\n    fn advance_mut(&mut self, cnt: usize) { self.left -= cnt; }\n}\n\
        pub struct Chain<T, U> { a: T, b: U }\n\
        impl<T, U> Chain<T, U> {\n    pub fn pair(a: T, b: U) -> Chain<T, U> { Chain { a, b } }\n}\n\
        impl<T, U> BufMut for Chain<T, U> {\n    fn advance_mut(&mut self, cnt: usize) { let _ = (cnt, &self.a, &self.b); }\n}\n";
    let owner = "impl BufMut for Chain<T, U>::advance_mut";
    assert!(direct(
        chain,
        owner,
        "let mut c = Chain::pair(Limit::of(1), Limit::of(2)); c.advance_mut(1);"
    )?);
    assert!(!direct(
        chain,
        owner,
        "let mut l = Limit::of(1); l.advance_mut(1);"
    )?);
    Ok(())
}

/// A workspace macro that names the type but cannot write a method of the
/// owner's name leaves the relation: its definition, the arguments of each
/// invocation and the macros it invokes are all readable and none holds the
/// name. A blanket impl of the owner's own trait written by such a macro
/// leaves it too.
#[test]
fn a_macro_that_cannot_write_the_method_leaves_the_relation() -> Result<(), String> {
    for (case, addition) in [
        (
            "an impl of another trait with other methods",
            "pub trait Named {\n    fn name(&self) -> u32;\n}\n\
             macro_rules! named {\n    ($t:ty) => {\n        impl Named for $t {\n            fn name(&self) -> u32 { assert!(true); 1 }\n        }\n    };\n}\n\
             named!(BytesMut);\n",
        ),
        (
            "a macro that forwards to a readable macro",
            "pub trait Named {\n    fn name(&self) -> u32;\n}\n\
             macro_rules! named {\n    ($t:ty) => {\n        impl Named for $t {\n            fn name(&self) -> u32 { 1 }\n        }\n    };\n}\n\
             macro_rules! each {\n    ($($t:ty),*) => { $(named!($t);)* };\n}\n\
             each!(BytesMut, Limit);\n",
        ),
        (
            "a macro-written blanket impl of the owner's trait",
            "macro_rules! forward {\n    () => {\n        fn advance_mut(&mut self, cnt: usize) { (**self).advance_mut(cnt) }\n    };\n}\n\
             impl<T: BufMut> BufMut for &mut T {\n    forward!();\n}\n",
        ),
        (
            "a macro-written blanket impl of another trait with other methods",
            "pub trait Named {\n    fn name(&self) -> u32;\n}\n\
             macro_rules! forward {\n    () => {\n        fn name(&self) -> u32 { 1 }\n    };\n}\n\
             impl<T: BufMut> Named for T {\n    forward!();\n}\n",
        ),
    ] {
        let production = format!("{BUF}{addition}");
        assert!(
            direct(&production, BYTES_MUT_ADVANCE, TYPED_CALL)?,
            "{case}"
        );
    }
    Ok(())
}

/// A macro that names the type withholds the relation whenever its
/// expansion could hold the method's name: from an invocation's arguments,
/// through a metavariable function name, through a macro it invokes, or
/// because its definition is not in the workspace. A macro-written blanket
/// impl of another trait withholds it the same way.
#[test]
fn a_macro_that_may_write_the_method_withholds_the_relation() -> Result<(), String> {
    const OTHER: &str = "pub trait Other {\n    fn advance_mut(&mut self, cnt: usize);\n}\n";
    for (case, addition) in [
        (
            "the method arrives in the invocation's arguments",
            "macro_rules! with_items {\n    ($t:ty, $($body:tt)*) => {\n        impl Other for $t { $($body)* }\n    };\n}\n\
             with_items!(BytesMut, fn advance_mut(&mut self, _cnt: usize) {});\n",
        ),
        (
            "the function is named by a metavariable",
            "macro_rules! method {\n    ($t:ty, $name:ident) => {\n        impl Other for $t {\n            fn $name(&mut self, _cnt: usize) {}\n        }\n    };\n}\n\
             method!(BytesMut, advance);\n",
        ),
        (
            "a macro it invokes writes the method",
            "macro_rules! inner {\n    ($t:ty) => {\n        impl Other for $t {\n            fn advance_mut(&mut self, _cnt: usize) {}\n        }\n    };\n}\n\
             macro_rules! outer {\n    ($t:ty) => { inner!($t); };\n}\n\
             outer!(BytesMut);\n",
        ),
        (
            "a macro it invokes is not defined in the workspace",
            "macro_rules! pasted {\n    ($t:ty) => { paste::paste! { impl Other for $t {} } };\n}\n\
             pasted!(BytesMut);\n",
        ),
        (
            "the macro is not defined in the workspace",
            "foreign::implement!(Other for BytesMut);\n",
        ),
        (
            "a trait-body macro of a namesake trait",
            "pub mod other {\n    pub trait BufMut {\n        forward!();\n    }\n}\n\
             macro_rules! forward {\n    () => {\n        fn advance_mut(self, _cnt: usize) {}\n    };\n}\n",
        ),
        (
            "a macro-written blanket impl of another trait",
            "macro_rules! forward {\n    () => {\n        fn advance_mut(&mut self, _cnt: usize) {}\n    };\n}\n\
             impl<T: BufMut> Other for T {\n    forward!();\n}\n",
        ),
    ] {
        let production = format!("{BUF}{OTHER}{addition}");
        assert!(
            !direct(&production, BYTES_MUT_ADVANCE, TYPED_CALL)?,
            "{case}"
        );
    }
    Ok(())
}

/// A raw-identifier declaration (`pub trait r#BufMut`) and a nested plain
/// namesake (`other::BufMut`) are two traits of one name, so the namesake's
/// trait-body macro that may write `advance_mut` withholds the relation, with
/// no other rival in the workspace (#16338). The raw declaration alone keeps
/// it.
#[test]
fn a_raw_trait_declaration_counts_with_its_plain_namesake() -> Result<(), String> {
    let raw = BUF.replacen("pub trait BufMut", "pub trait r#BufMut", 1);
    assert_ne!(raw, BUF, "the fixture must declare the raw trait");
    // `forward!` is defined before its use and writes a default that
    // compiles in a trait body, so the namesake could really supply one.
    let namesake = "macro_rules! forward {\n    () => {\n        fn advance_mut(&mut self, _cnt: usize) {}\n    };\n}\n\
        pub mod other {\n    pub trait BufMut {\n        forward!();\n    }\n}\n";
    assert!(direct(&raw, BYTES_MUT_ADVANCE, TYPED_CALL)?);
    for root in [BUF, raw.as_str()] {
        assert!(
            !direct(&format!("{root}{namesake}"), BYTES_MUT_ADVANCE, TYPED_CALL)?,
            "{root}"
        );
    }
    Ok(())
}

/// A standard trait's provided method is written nowhere in the workspace,
/// and `Iterator::count(self)` takes an owned `Shelf` before a workspace
/// `fn count(&self)` does. The name alone withholds the relation, also for
/// an owner whose trait shares a standard trait's name; the same impl under
/// another name keeps it.
#[test]
fn a_standard_trait_method_of_the_name_withholds_the_relation() -> Result<(), String> {
    let shelf = |method: &str| {
        format!(
            "pub struct Shelf {{ left: usize }}\n\
             impl Shelf {{\n    pub fn stocked(left: usize) -> Shelf {{ Shelf {{ left }} }}\n}}\n\
             impl Iterator for Shelf {{\n    type Item = usize;\n    fn next(&mut self) -> Option<usize> {{ if self.left > 0 {{ self.left -= 1; Some(self.left) }} else {{ None }} }}\n}}\n\
             pub trait Stock {{\n    fn {method}(&self) -> usize;\n}}\n\
             impl Stock for Shelf {{\n    fn {method}(&self) -> usize {{ if self.left > 3 {{ 1 }} else {{ 0 }} }}\n}}\n"
        )
    };
    for method in [
        "count",
        "into_iter",
        "into",
        "to_string",
        "last",
        "contains",
        "read_exact_at",
        "seek_read",
    ] {
        let body = format!("let _ = Shelf::stocked(5).{method}();");
        assert!(
            !direct(
                &shelf(method),
                &format!("impl Stock for Shelf::{method}"),
                &body
            )?,
            "{method}"
        );
    }
    assert!(direct(
        &shelf("on_hand"),
        "impl Stock for Shelf::on_hand",
        "let _ = Shelf::stocked(5).on_hand();"
    )?);
    let local_into = "pub struct Shelf { left: usize }\n\
        impl Shelf {\n    pub fn stocked(left: usize) -> Shelf { Shelf { left } }\n}\n\
        pub trait Into {\n    fn into(&self) -> usize;\n}\n\
        impl Into for Shelf {\n    fn into(&self) -> usize { self.left }\n}\n";
    assert!(!direct(
        local_into,
        "impl Into for Shelf::into",
        "use std::convert::Into as StdInto; let _: Shelf = Shelf::stocked(5).into();"
    )?);
    Ok(())
}

/// A rival under another type's name, and a macro call in the type's impl
/// that cannot write the method, leave the relation.
#[test]
fn a_rival_on_another_type_and_an_unrelated_impl_macro_leave_the_relation() -> Result<(), String> {
    for addition in [
        "pub struct Other;\nimpl Other {\n    pub fn advance_mut(self, _cnt: usize) {}\n}\n",
        "macro_rules! getter {\n    () => {\n        pub fn len(&self) -> usize { self.len }\n    };\n}\n\
         impl BytesMut {\n    getter!();\n}\n",
    ] {
        let production = format!("{BUF}{addition}");
        assert!(
            direct(&production, BYTES_MUT_ADVANCE, TYPED_CALL)?,
            "{addition}"
        );
    }
    Ok(())
}

/// A generic trait can be implemented for the type again under other
/// arguments (`impl Measure<u16> for Square {}` inherits the default), and
/// the call's argument types pick the impl, so the relation is withheld,
/// also when a defaulted parameter (`trait Measure<T = u8>`) lets the owner's
/// impl name the trait bare. The same impl of a trait without parameters
/// keeps it.
#[test]
fn a_generic_trait_withholds_the_typed_receiver() -> Result<(), String> {
    let plain = "pub trait Measure {\n    fn area(&self, x: u8) -> u32 { 0 }\n}\n\
        pub struct Square(pub u32);\n\
        impl Square {\n    pub fn with_side(side: u32) -> Square { Square(side) }\n}\n\
        impl Measure for Square {\n    fn area(&self, _x: u8) -> u32 { 9 }\n}\n";
    let generic = "pub trait Measure<T> {\n    fn area(&self, x: T) -> u32 { 0 }\n}\n\
        pub struct Square(pub u32);\n\
        impl Square {\n    pub fn with_side(side: u32) -> Square { Square(side) }\n}\n\
        impl Measure<u8> for Square {\n    fn area(&self, _x: u8) -> u32 { 9 }\n}\n\
        impl Measure<u16> for Square {}\n";
    let defaulted = "pub trait Measure<T = u8> {\n    fn area(&self, x: T) -> u32 { 0 }\n}\n\
        pub struct Square(pub u32);\n\
        impl Square {\n    pub fn with_side(side: u32) -> Square { Square(side) }\n}\n\
        impl Measure for Square {\n    fn area(&self, _x: u8) -> u32 { 9 }\n}\n\
        impl Measure<u16> for Square {}\n";
    let body = "let _ = Square::with_side(3).area(0);";
    assert!(direct(plain, "for Square::area", body)?);
    assert!(!direct(generic, "for Square::area", body)?);
    assert!(!direct(
        defaulted,
        "for Square::area",
        "let _ = Square::with_side(3).area(0u16);"
    )?);
    // A raw identifier declares the same trait the plain impl names.
    assert!(!direct(
        &defaulted.replacen("pub trait Measure", "pub trait r#Measure", 1),
        "for Square::area",
        "let _ = Square::with_side(3).area(0u16);"
    )?);
    Ok(())
}

/// An impl of the owner's trait under an alias may be for another
/// instantiation of the receiver's type, which the name-typed receiver cannot
/// tell apart, so the relation is withheld. The same impl under another
/// declared type's name leaves it.
#[test]
fn a_same_trait_impl_under_an_alias_withholds_the_relation() -> Result<(), String> {
    let other = "pub struct Other;\n\
        impl BufMut for Other {\n    fn advance_mut(&mut self, _cnt: usize) {}\n}\n";
    let aliased = "pub struct Other;\npub type Tail = Other;\n\
        impl BufMut for Tail {\n    fn advance_mut(&mut self, _cnt: usize) {}\n}\n";
    assert!(direct(
        &format!("{BUF}{other}"),
        BYTES_MUT_ADVANCE,
        TYPED_CALL
    )?);
    assert!(!direct(
        &format!("{BUF}{aliased}"),
        BYTES_MUT_ADVANCE,
        TYPED_CALL
    )?);
    Ok(())
}

/// A specialization of a generic type (`impl Shape for Square<u32>`) beside
/// a sibling impl that lists no method inherits the trait's default for
/// `Square<u8>`, which the name-typed receiver cannot tell apart, so the
/// relation is withheld. Without a default, every sibling impl lists the
/// method and the one specialization keeps it.
#[test]
fn a_specialization_beside_an_inheriting_sibling_is_withheld() -> Result<(), String> {
    let square = |declaration: &str, sibling: &str| {
        format!(
            "pub trait Shape {{\n    {declaration}\n}}\n\
             pub struct Square<T>(pub T);\n\
             impl<T> Square<T> {{\n    pub fn with_side(side: T) -> Square<T> {{ Square(side) }}\n}}\n\
             impl Shape for Square<u32> {{\n    fn area(&self) -> u32 {{ self.0 * self.0 }}\n}}\n\
             {sibling}"
        )
    };
    let owner = "impl Shape for Square<u32>::area";
    let body = "let _ = Square::with_side(3u32).area();";
    assert!(!direct(
        &square(
            "fn area(&self) -> u32 { 0 }",
            "impl Shape for Square<u8> {}\n"
        ),
        owner,
        body
    )?);
    assert!(direct(&square("fn area(&self) -> u32;", ""), owner, body)?);
    Ok(())
}

/// A type that dereferences to another type can run the target's method of
/// the name when the test does not have the owner's trait in scope, which
/// this does not read, so the relation is withheld.
#[test]
fn a_type_that_dereferences_withholds_the_relation() -> Result<(), String> {
    let production = format!(
        "{BUF}static EMPTY: Limit = Limit {{ left: 0 }};\n\
         impl std::ops::Deref for BytesMut {{\n    type Target = Limit;\n    fn deref(&self) -> &Limit {{ &EMPTY }}\n}}\n"
    );
    assert!(!direct(&production, BYTES_MUT_ADVANCE, TYPED_CALL)?);
    let through_an_alias = format!(
        "{BUF}static EMPTY: Limit = Limit {{ left: 0 }};\n\
         pub type View = BytesMut;\n\
         impl std::ops::Deref for View {{\n    type Target = Limit;\n    fn deref(&self) -> &Limit {{ &EMPTY }}\n}}\n"
    );
    assert!(!direct(&through_an_alias, BYTES_MUT_ADVANCE, TYPED_CALL)?);
    assert!(direct(BUF, BYTES_MUT_ADVANCE, TYPED_CALL)?);
    Ok(())
}

/// An owner taking `self` by value called on a receiver written as a borrow
/// starts probing at the borrow, where an impl for `&mut T` would take the
/// call first, so the relation is withheld, whatever whitespace or comment
/// sits between the tokens; the owned call keeps it.
#[test]
fn a_borrowed_receiver_of_a_by_value_owner_is_withheld() -> Result<(), String> {
    let production = "pub trait Shape {\n    fn area(self) -> u32;\n}\n\
        pub struct Square(pub u32);\n\
        impl Square {\n    pub fn with_side(side: u32) -> Square { Square(side) }\n}\n\
        impl Shape for Square {\n    fn area(self) -> u32 { self.0 * self.0 }\n}\n";
    let owner = "impl Shape for Square::area";
    assert!(!direct(
        production,
        owner,
        "let _ = (&mut Square::with_side(3)).area();"
    )?);
    assert!(!direct(
        production,
        owner,
        "let _ = (&mut Square::with_side(3))\n        . area ();"
    )?);
    assert!(!direct(
        production,
        owner,
        "let _ = (&mut Square::with_side(3)) /* the borrow */ .area();"
    )?);
    assert!(!direct(
        production,
        owner,
        "let _ = (&mut Square::with_side(3)). // the borrow\n        area();"
    )?);
    assert!(!direct(
        production,
        owner,
        "let _ = (( &mut Square::with_side(3) )).area();"
    )?);
    assert!(direct(
        production,
        owner,
        "let _ = Square::with_side(3).area();"
    )?);
    Ok(())
}

/// An impl covers every specialization of a generic type only when its
/// header lists distinct, unbounded parameters. `impl<T> BufMut for
/// Chain<T, T>` leaves `Chain<u8, u16>` to an impl that may list no method
/// and inherit the default, and a bound or `where` clause narrows the same
/// way, so each withholds the relation the unbounded header keeps.
#[test]
fn only_distinct_unbounded_parameters_cover_the_type() -> Result<(), String> {
    let chain = |header: &str| {
        format!(
            "pub trait BufMut {{\n    fn advance_mut(&mut self, _cnt: usize) {{}}\n}}\n\
             pub struct Chain<T, U> {{ a: T, b: U }}\n\
             impl<T, U> Chain<T, U> {{\n    pub fn pair(a: T, b: U) -> Chain<T, U> {{ Chain {{ a, b }} }}\n}}\n\
             {header} {{\n    fn advance_mut(&mut self, cnt: usize) {{ let _ = (cnt, &self.a, &self.b); }}\n}}\n"
        )
    };
    let body = "let mut c = Chain::pair(1u8, 2u16); c.advance_mut(1);";
    for (header, owner) in [
        (
            "impl<T> BufMut for Chain<T, T>",
            "impl BufMut for Chain<T, T>::advance_mut",
        ),
        (
            "impl<T: Copy, U> BufMut for Chain<T, U>",
            "impl BufMut for Chain<T, U>::advance_mut",
        ),
        (
            "impl<T, U> BufMut for Chain<T, U> where T: Copy",
            "impl BufMut for Chain<T, U>::advance_mut",
        ),
    ] {
        assert!(!direct(&chain(header), owner, body)?, "{header}");
    }
    assert!(direct(
        &chain("impl<T, U> BufMut for Chain<T, U>"),
        "impl BufMut for Chain<T, U>::advance_mut",
        body
    )?);
    // A bounded owner impl followed on the same line by an unbounded impl of
    // another trait: only the owner's own header is read.
    let same_line = "pub trait BufMut {\n    fn advance_mut(&mut self, _cnt: usize) {}\n}\n\
        pub trait Marker {}\n\
        pub struct Chain<T, U> { a: T, b: U }\n\
        impl<T, U> Chain<T, U> {\n    pub fn pair(a: T, b: U) -> Chain<T, U> { Chain { a, b } }\n}\n\
        impl<T: Copy, U> BufMut for Chain<T, U> { fn advance_mut(&mut self, cnt: usize) { let _ = (cnt, &self.a, &self.b); } } impl<T, U> Marker for Chain<T, U> {}\n";
    assert!(!direct(
        same_line,
        "impl BufMut for Chain<T, U>::advance_mut",
        body
    )?);
    Ok(())
}

/// A capitalised path segment on the impl's type counts as a variant
/// constructor for the typed trait receiver only when an `enum` of that name
/// declares the variant at variant position. `Tile::Make(3)` names no
/// variant of `Tile`, so it may be an associated function returning another
/// type, and the typed route withholds; a name used only as a field type
/// declares nothing. The guard is read directly: the older text receiver
/// route reads every capitalised segment as a variant on its own (#16040).
#[test]
fn a_variant_shaped_call_needs_a_declared_variant() -> Result<(), String> {
    let production = "pub trait Measure {\n    fn area(&self) -> u32;\n}\n\
        pub struct Make(pub u32);\n\
        pub enum Tile { Square(u32), Round(Make) }\n\
        impl Measure for Tile {\n    fn area(&self) -> u32 { match self { Tile::Square(s) => s * s, Tile::Round(m) => m.0 } }\n}\n";
    let provided = format!(
        "{production}pub struct Other(pub u32);\n\
         impl Measure for Other {{\n    fn area(&self) -> u32 {{ self.0 }}\n}}\n\
         pub trait Build {{\n    fn Make(n: u32) -> Other {{ Other(n) }}\n}}\n\
         impl Build for Tile {{}}\n"
    );
    let withheld = |production: &str, body: &str| -> Result<bool, String> {
        let index = parsed_index(production, body)?;
        let tests = index.tests();
        let Some(test) = tests.iter().next() else {
            return Err("the test is indexed".to_string());
        };
        Ok(super::a_variant_shaped_path_names_no_declared_variant(
            test, "Tile", &index,
        ))
    };
    assert!(!withheld(production, "let _ = Tile::Square(3).area();")?);
    assert!(!withheld(
        production,
        "let _ = Tile::Round(Make(3)).area();"
    )?);
    assert!(withheld(production, "let _ = Tile::Make(3).area();")?);
    assert!(withheld(&provided, "let _ = Tile::Make(3).area();")?);
    assert!(withheld(
        production,
        "let _ = Tile::Square(3).area(); let _ = Tile::Make(3).area();"
    )?);
    Ok(())
}

/// A changed-files index can leave out the module that declares a rival
/// method of the name, so the typed trait receiver reading credits a call
/// only over a complete index. The same index read as partial keeps the
/// name-only relation.
#[test]
fn a_partial_index_withholds_the_typed_trait_receiver() -> Result<(), String> {
    let index = parsed_index(BUF, TYPED_CALL)?;
    let functions = index.functions();
    let Some(owner) = functions
        .iter()
        .find(|function| function.id.0.ends_with(BYTES_MUT_ADVANCE))
    else {
        return Err("the owner is indexed".to_string());
    };
    let Some(test) = index.tests().iter().next() else {
        return Err("the test is indexed".to_string());
    };
    let same_name_ids: Vec<&str> = functions
        .iter()
        .filter(|function| function.name == owner.name)
        .map(|function| function.id.0.as_str())
        .collect();
    let source = index
        .files()
        .get(&test.file)
        .map(|facts| facts.data().source.clone());
    let relation = |workspace_complete| {
        super::super::owner_call_relation_reason_gated(
            test,
            Some(owner),
            &owner.name,
            &same_name_ids,
            source.as_deref(),
            &index,
            false,
            false,
            workspace_complete,
        )
    };
    assert_eq!(
        relation(true),
        super::super::RelationReason::DirectOwnerCall
    );
    assert_eq!(
        relation(false),
        super::super::RelationReason::WeakTokenSubstring
    );
    Ok(())
}

/// A macro whose expansion writes `impl Tile { .. }` for `type Tile =
/// BytesMut;` adds a method to `BytesMut` without naming it. When that
/// expansion can hold the owner's name, the relation is withheld; a macro
/// writing only another name leaves it.
#[test]
fn a_macro_writing_through_an_alias_withholds_the_relation() -> Result<(), String> {
    let production = |method: &str| {
        format!(
            "{BUF}pub type Tile = BytesMut;\n\
             macro_rules! add_method {{\n    () => {{\n        impl Tile {{\n            pub fn {method}(&mut self, _cnt: usize) {{}}\n        }}\n    }};\n}}\n\
             add_method!();\n"
        )
    };
    assert!(!direct(
        &production("advance_mut"),
        BYTES_MUT_ADVANCE,
        TYPED_CALL
    )?);
    assert!(direct(
        &production("reserve"),
        BYTES_MUT_ADVANCE,
        TYPED_CALL
    )?);
    Ok(())
}

/// `Shout` is implemented for the primitive `str` and for a named type, so the
/// method name alone relates a test to neither impl (#17944).
const SHOUT: &str = "pub trait Shout {\n    fn shout(&self) -> String;\n}\n\
    pub struct Name(pub String);\n\
    impl Shout for str {\n    fn shout(&self) -> String { self.to_uppercase() }\n}\n\
    impl Shout for Name {\n    fn shout(&self) -> String { self.0.to_uppercase() }\n}\n";

const STR_SHOUT: &str = "impl Shout for str::shout";

/// A string literal is a `str` by its spelling, so it reaches the `str` impl
/// and only that one.
#[test]
fn a_string_literal_receiver_reaches_the_str_impl() -> Result<(), String> {
    for body in ["\"ab\".shout();", "r\"ab\".shout();", "(\"ab\").shout();"] {
        assert!(direct(SHOUT, STR_SHOUT, body)?, "{body}");
    }
    let literal = "\"ab\".shout();";
    assert!(!direct(SHOUT, "impl Shout for Name::shout", literal)?);
    // A byte string is an array, not a `str`.
    assert!(!direct(SHOUT, STR_SHOUT, "b\"ab\".shout();")?);
    Ok(())
}

/// A workspace type or import named `str` makes `impl Shout for str` that
/// type, which a string literal is not.
#[test]
fn a_rebound_primitive_name_withholds_the_literal_receiver() -> Result<(), String> {
    let literal = "\"ab\".shout();";
    let declared = format!("{SHOUT}#[allow(non_camel_case_types)]\npub struct str;\n");
    assert!(!direct(&declared, STR_SHOUT, literal)?);
    let imported = format!("use self::Name as str;\n{SHOUT}");
    assert!(!direct(&imported, STR_SHOUT, literal)?);
    Ok(())
}

/// `Avg` is implemented for two integer types. A suffixed literal names one;
/// an unsuffixed literal could be either, so it relates to neither.
#[test]
fn a_suffixed_numeric_literal_picks_its_own_integer_impl() -> Result<(), String> {
    let avg = "pub trait Avg {\n    fn avg(&self, o: i32) -> i32;\n}\n\
        impl Avg for i32 {\n    fn avg(&self, o: i32) -> i32 { (*self | o) - ((*self ^ o) >> 1) }\n}\n\
        impl Avg for i64 {\n    fn avg(&self, o: i32) -> i32 { (*self as i32 + o) / 2 }\n}\n";
    let i32_avg = "impl Avg for i32::avg";
    assert!(direct(avg, i32_avg, "14i32.avg(16);")?);
    assert!(!direct(avg, "impl Avg for i64::avg", "14i32.avg(16);")?);
    assert!(!direct(avg, i32_avg, "14.avg(16);")?);
    assert!(!direct(avg, i32_avg, "14i64.avg(16);")?);
    Ok(())
}

/// An inherent method of the primitive takes the call before any trait
/// method of the name, so a literal receiver does not reach the trait impl
/// (#17944 review).
#[test]
fn a_primitive_inherent_method_of_the_name_withholds_the_literal_receiver() -> Result<(), String> {
    let loud = "pub trait Loud {\n    fn to_uppercase(&self) -> String;\n}\n\
        impl Loud for str {\n    fn to_uppercase(&self) -> String { String::new() }\n}\n";
    assert!(!direct(
        loud,
        "impl Loud for str::to_uppercase",
        "\"ab\".to_uppercase();"
    )?);
    let magnitude = "pub trait Magnitude {\n    fn abs(&self) -> i32;\n}\n\
        impl Magnitude for i32 {\n    fn abs(&self) -> i32 { 0 }\n}\n";
    assert!(!direct(
        magnitude,
        "impl Magnitude for i32::abs",
        "7i32.abs();"
    )?);
    Ok(())
}

/// The bytes-shaped adapter: `BufMut::writer` returns `Writer<Self>`, and
/// `std::io::Write` is implemented for every `Writer<B>` whose `B` is a
/// `BufMut`. The trait impl of `BufMut` is what proves the receiver type
/// implements the factory method's trait.
const WRITER: &str = "pub trait BufMut {\n\
    fn advance_mut(&mut self, cnt: usize);\n\
    fn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n\
}\n\
pub struct BytesMut { len: usize, cap: usize }\n\
pub struct Limit { left: usize }\n\
impl BytesMut {\n\
    pub fn new() -> BytesMut { BytesMut { len: 0, cap: 8 } }\n\
}\n\
impl BufMut for BytesMut {\n\
    fn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n\
}\n\
impl BufMut for Limit {\n\
    fn advance_mut(&mut self, cnt: usize) { self.left -= cnt; }\n\
}\n\
impl<T: BufMut + ?Sized> BufMut for &mut T {\n\
    fn advance_mut(&mut self, cnt: usize) { (**self).advance_mut(cnt); }\n\
}\n\
pub struct Writer<B> { buf: B }\n\
pub struct Sink;\n\
pub trait WriteAll {\n    fn write_all(&mut self, src: &[u8]);\n}\n\
impl WriteAll for Sink {\n    fn write_all(&mut self, src: &[u8]) { let _ = src; }\n}\n\
impl<B: BufMut + Sized> std::io::Write for Writer<B> {\n\
    fn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }\n\
    fn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }\n\
}\n";

const WRITER_WRITE_ALL: &str = "impl std::io::Write for Writer<B>::write_all";
const CONCRETE_STORE_OWNER: &str = "impl StoreAll for Writer<BytesMut>::store_all";

/// The writer fixture with a local `StoreAll` implementation for exactly
/// `Writer<BytesMut>`, so substitute-`Self` mistakes cannot hide behind the
/// fixture's generic writer impl.
fn concrete_store_all_fixture() -> String {
    let local_required_impl = WRITER.replacen(
        "impl<B: BufMut + Sized> std::io::Write for Writer<B> {\nfn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }\nfn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }\n}\n",
        "impl<B: BufMut + Sized> WriteAll for Writer<B> {\nfn write_all(&mut self, src: &[u8]) { let _ = src; }\n}\n",
        1,
    );
    assert_ne!(local_required_impl, WRITER);
    let generic_store = local_required_impl
        .replace("WriteAll", "StoreAll")
        .replace("write_all", "store_all");
    let concrete_store = generic_store.replacen(
        "impl<B: BufMut + Sized> StoreAll for Writer<B>",
        "impl StoreAll for Writer<BytesMut>",
        1,
    );
    assert_ne!(concrete_store, generic_store);
    concrete_store
}

/// A receiver bound to the return of an indexed method reaches the trait
/// impl on that return type: both the issue's local-receiver shape and the
/// inline-constructor shape bytes tests use.
#[test]
fn a_receiver_typed_by_a_method_return_reaches_the_trait_impl() -> Result<(), String> {
    for body in [
        "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.write_all(b\"hi\");",
        "let mut w = BytesMut::new().writer(); w.write_all(b\"hi\");",
        "BytesMut::new().writer().write_all(b\"hi\");",
    ] {
        assert!(direct(WRITER, WRITER_WRITE_ALL, body)?, "{body}");
    }
    Ok(())
}

/// The real crate writes the impl as `io::Write` beneath a `std::io`
/// import. Fully qualified and bare-`Write` import spellings use the same
/// standard-trait exception; an unimported `io::Write` does not.
#[test]
fn the_standard_write_exception_needs_the_impls_own_import_shape() -> Result<(), String> {
    let inline = "let mut w = BytesMut::new().writer(); w.write_all(b\"hi\");";
    let io_impl = WRITER.replacen(
        "impl<B: BufMut + Sized> std::io::Write",
        "impl<B: BufMut + Sized> io::Write",
        1,
    );
    let grouped_io = format!("use std::{{cmp, io}};\n{io_impl}");
    assert!(direct(
        &grouped_io,
        "impl io::Write for Writer<B>::write_all",
        inline
    )?);
    let bare_impl = WRITER.replacen(
        "impl<B: BufMut + Sized> std::io::Write",
        "impl<B: BufMut + Sized> Write",
        1,
    );
    let bare_import = format!("use std::io::{{self, Write}};\n{bare_impl}");
    assert!(direct(
        &bare_import,
        "impl Write for Writer<B>::write_all",
        inline
    )?);
    assert!(!direct(
        &io_impl,
        "impl io::Write for Writer<B>::write_all",
        inline
    )?);
    let shadowed_std = format!(
        "pub mod std {{\n\
            pub mod io {{\n\
                pub type Result<T> = core::result::Result<T, ()>;\n\
                pub trait Write {{\n\
                    fn write(&mut self, src: &[u8]) -> Result<usize>;\n\
                    fn write_all(&mut self, src: &[u8]) -> Result<()>;\n\
                }}\n\
            }}\n\
        }}\n\
        {WRITER}"
    );
    assert!(!direct(&shadowed_std, WRITER_WRITE_ALL, inline)?);
    Ok(())
}

/// Coverage evidence must satisfy the generic impl's own bounds, and an
/// impl override or a second applicable trait method decides/ambiguously
/// blocks the factory method before its return is trusted.
#[test]
fn method_return_coverage_and_factory_selection_fail_closed() -> Result<(), String> {
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.write_all(b\"hi\");";
    let unsatisfied_bound = WRITER.replacen(
        "impl<B: BufMut + Sized>",
        "impl<B: BufMut + Clone + Sized>",
        1,
    );
    assert_ne!(unsatisfied_bound, WRITER);
    assert!(!direct(&unsatisfied_bound, WRITER_WRITE_ALL, body)?);

    let local_required_impl = WRITER.replacen(
        "impl<B: BufMut + Sized> std::io::Write for Writer<B> {\nfn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }\nfn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }\n}\n",
        "impl<B: BufMut + Sized> WriteAll for Writer<B> {\nfn write_all(&mut self, src: &[u8]) { let _ = src; }\n}\n",
        1,
    );
    assert_ne!(local_required_impl, WRITER);
    let local_required = local_required_impl
        .replace("WriteAll", "StoreAll")
        .replace("write_all", "store_all");
    let local_body = body.replace("write_all", "store_all");
    assert!(direct(
        &local_required,
        "impl StoreAll for Writer<B>::store_all",
        &local_body
    )?);
    let unsatisfied_required = local_required.replacen(
        "impl<B: BufMut + Sized> StoreAll",
        "impl<B: BufMut + Clone + Sized> StoreAll",
        1,
    );
    assert_ne!(unsatisfied_required, local_required);
    assert!(!direct(
        &unsatisfied_required,
        "impl StoreAll for Writer<B>::store_all",
        &local_body
    )?);

    let concrete_required = local_required.replacen(
        "impl<B: BufMut + Sized> StoreAll for Writer<B>",
        "impl StoreAll for Writer<BytesMut>",
        1,
    );
    assert_ne!(concrete_required, local_required);
    assert!(direct(
        &concrete_required,
        "impl StoreAll for Writer<BytesMut>::store_all",
        &local_body
    )?);
    let without_blanket = concrete_required.replacen(
        "impl<T: BufMut + ?Sized> BufMut for &mut T {\nfn advance_mut(&mut self, cnt: usize) { (**self).advance_mut(cnt); }\n}\n",
        "",
        1,
    );
    assert_ne!(without_blanket, concrete_required);
    let autoref_factory = without_blanket.replacen(
        "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n",
        "impl BufMut for &mut BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n",
        1,
    );
    assert_ne!(autoref_factory, without_blanket);
    assert!(!direct(
        &autoref_factory,
        "impl StoreAll for Writer<BytesMut>::store_all",
        &local_body
    )?);

    let override_writer = WRITER.replacen(
        "impl BufMut for BytesMut {\nfn advance_mut",
        "impl BufMut for BytesMut {\nfn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\nfn advance_mut",
        1,
    );
    assert_ne!(override_writer, WRITER);
    assert!(direct(&override_writer, WRITER_WRITE_ALL, body)?);
    let overriding_wrong_return = override_writer.replacen(
        "impl BufMut for BytesMut {\nfn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }",
        "impl BufMut for BytesMut {\nfn writer(self) -> Limit where Self: Sized { Limit { left: 0 } }",
        1,
    );
    assert_ne!(overriding_wrong_return, override_writer);
    assert!(!direct(&overriding_wrong_return, WRITER_WRITE_ALL, body)?);

    let ambiguous_trait = format!(
        "{WRITER}pub trait AlsoWriter {{\n\
            fn mark(&self);\n\
            fn writer(self) -> Writer<Self> where Self: Sized {{ Writer {{ buf: self }} }}\n\
        }}\n\
        impl AlsoWriter for BytesMut {{\n    fn mark(&self) {{}}\n}}\n"
    );
    assert!(!direct(&ambiguous_trait, WRITER_WRITE_ALL, body)?);

    let without_actual_impl = WRITER.replacen(
        "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n",
        "",
        1,
    );
    assert_ne!(without_actual_impl, WRITER);
    let namesake_only = format!(
        "{without_actual_impl}pub mod other {{\n    pub trait BufMut {{\n        fn mark(&self);\n    }}\n}}\n\
        impl other::BufMut for BytesMut {{\n    fn mark(&self) {{}}\n}}\n"
    );
    assert!(!direct(&namesake_only, WRITER_WRITE_ALL, body)?);
    Ok(())
}

/// Factory receiver typing is fixed at the factory call: a later rebinding
/// of the receiver name cannot change the type the factory ran on.
#[test]
fn a_later_rebinding_does_not_change_the_factory_receiver_type() -> Result<(), String> {
    let concrete_store = concrete_store_all_fixture();
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.store_all(b\"hi\");";
    assert!(direct(&concrete_store, CONCRETE_STORE_OWNER, body)?);

    let raw_buf = format!(
        "{concrete_store}pub struct RawBuf {{ len: usize }}\n\
        impl RawBuf {{\n    pub fn new() -> RawBuf {{ RawBuf {{ len: 0 }} }}\n}}\n\
        impl BufMut for RawBuf {{\n    fn advance_mut(&mut self, cnt: usize) {{ self.len += cnt; }}\n}}\n"
    );
    let rebind_after_factory = "let mut buf = RawBuf::new(); let mut w = buf.writer(); let buf = BytesMut::new(); w.store_all(b\"hi\");";
    assert!(!direct(
        &raw_buf,
        CONCRETE_STORE_OWNER,
        rebind_after_factory
    )?);
    Ok(())
}

/// An explicit borrow may instantiate the factory at the reference type; it
/// is not the owned value substituted for `Self` by this slice.
#[test]
fn a_borrowed_factory_receiver_is_not_the_owned_value() -> Result<(), String> {
    let concrete_store = concrete_store_all_fixture();
    let borrowed_factory =
        "let mut buf = BytesMut::new(); let mut w = (&mut buf).writer(); w.store_all(b\"hi\");";
    assert!(!direct(
        &concrete_store,
        CONCRETE_STORE_OWNER,
        borrowed_factory
    )?);
    Ok(())
}

/// Rust probes a by-value receiver before an autorefd one. An inherent
/// `&self` factory therefore does not displace a `self` trait factory, while
/// a same-priority inherent factory still wins.
#[test]
fn method_return_factory_resolution_respects_receiver_priority() -> Result<(), String> {
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.write_all(b\"hi\");";
    let autoref_inherent = format!(
        "{WRITER}impl BytesMut {{\n    pub fn writer(&self) -> Limit {{ Limit {{ left: 0 }} }}\n}}\n"
    );
    assert!(direct(&autoref_inherent, WRITER_WRITE_ALL, body)?);

    let by_value_inherent = format!(
        "{WRITER}impl BytesMut {{\n    pub fn writer(self) -> Limit {{ Limit {{ left: 0 }} }}\n}}\n"
    );
    assert!(!direct(&by_value_inherent, WRITER_WRITE_ALL, body)?);
    Ok(())
}

/// A feature-gated impl may or may not supply the trait's by-value default
/// factory. When that default returns another type than the inherent autoref
/// factory it would outrank, the receiver type is uncertain even though the
/// disabled build would select the inherent factory.
#[test]
fn an_unknown_gated_factory_impl_keeps_the_receiver_untyped() -> Result<(), String> {
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.store_all(b\"hi\");";
    let inverted = concrete_store_all_fixture().replacen(
        "fn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }",
        "fn writer(self) -> Limit where Self: Sized { Limit::of(0) }",
        1,
    );
    assert_ne!(inverted, concrete_store_all_fixture());
    let fixture = format!(
        "{inverted}impl BytesMut {{\n    pub fn writer(&self) -> Writer<BytesMut> {{ Writer {{ buf: BytesMut::new() }} }}\n}}\n\
        impl StoreAll for Limit {{\n    fn store_all(&mut self, src: &[u8]) {{ let _ = src; }}\n}}\n"
    );
    let bufmut_impl = "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n";

    // Compiled, the by-value default wins and produces `Limit`, not the
    // writer type the test names.
    assert!(!direct(&fixture, CONCRETE_STORE_OWNER, body)?);
    // Definitely absent, it does not compete: the inherent autoref factory
    // produces the writer type.
    let unavailable = fixture.replacen(bufmut_impl, &format!("#[cfg(any())]\n{bufmut_impl}"), 1);
    assert_ne!(unavailable, fixture);
    assert!(direct(&unavailable, CONCRETE_STORE_OWNER, body)?);
    // Feature-gated, either lookup can be the real one. The direct relation
    // must be withheld rather than assuming the disabled build.
    let unknown = fixture.replacen(
        bufmut_impl,
        &format!("#[cfg(feature = \"buf\")]\n{bufmut_impl}"),
        1,
    );
    assert_ne!(unknown, fixture);
    assert!(!direct(&unknown, CONCRETE_STORE_OWNER, body)?);
    Ok(())
}

/// Inherent methods win over trait methods inside one receiver-priority
/// step. An in-scope blanket factory taking the same reference receiver is
/// not a rival to an inherent factory, while a blanket factory probed one
/// step earlier still is.
#[test]
fn a_same_priority_blanket_factory_does_not_beat_an_inherent_factory() -> Result<(), String> {
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.store_all(b\"hi\");";
    let without_trait_factory = concrete_store_all_fixture().replacen(
        "fn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n",
        "",
        1,
    );
    assert_ne!(without_trait_factory, concrete_store_all_fixture());
    let inherent = "impl BytesMut {\n    pub fn writer(&self) -> Writer<BytesMut> { Writer { buf: BytesMut::new() } }\n}\n";
    let same_step_blanket = format!(
        "{without_trait_factory}pub trait Wide {{\n    fn writer(&self) -> Sink;\n}}\n\
        impl<T> Wide for T {{\n    fn writer(&self) -> Sink {{ Sink }}\n}}\n{inherent}"
    );
    assert!(direct(&same_step_blanket, CONCRETE_STORE_OWNER, body)?);

    let earlier_step_blanket = same_step_blanket
        .replace("fn writer(&self) -> Sink;", "fn writer(self) -> Sink;")
        .replace("fn writer(&self) -> Sink {", "fn writer(self) -> Sink {");
    assert_ne!(earlier_step_blanket, same_step_blanket);
    assert!(!direct(&earlier_step_blanket, CONCRETE_STORE_OWNER, body)?);
    Ok(())
}

/// Review probes on #19557 (threads 4905667473 and 4905667545), checked there
/// against `cargo test`: `BytesMut` has an inherent `writer(&self) -> Limit`
/// beside the trait's by-value `writer(self) -> Writer<Self>`. With the
/// trait's impl removed in every build, or the trait not in scope at the
/// call, rustc runs the inherent factory and `Limit::store_all`; the test
/// never calls `Writer<BytesMut>::store_all`. Each withheld row has a twin
/// that differs only in the fact the resolver must read, and stays credited.
#[test]
fn a_trait_factory_needs_its_impl_compiled_and_its_trait_in_scope() -> Result<(), String> {
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.store_all(b\"hi\");";
    let inherent = "impl BytesMut {\n    pub fn writer(&self) -> Limit { Limit { left: 0 } }\n}\n\
        impl StoreAll for Limit {\n    fn store_all(&mut self, src: &[u8]) { let _ = src; }\n}\n";
    let root = format!("{}{inherent}", concrete_store_all_fixture());
    assert!(direct(&root, CONCRETE_STORE_OWNER, body)?);

    let bufmut_impl = "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n";
    for gate in ["#[cfg(any())]\n", "#[cfg(feature = \"buf\")]\n"] {
        let gated = root.replacen(bufmut_impl, &format!("{gate}{bufmut_impl}"), 1);
        assert_ne!(gated, root);
        assert!(!direct(&gated, CONCRETE_STORE_OWNER, body)?, "{gate}");
    }

    // The trait and its impl live in a module; the root names the trait only
    // by path, so `use super::*` in the test module does not bring it in.
    let trait_decl = "pub trait BufMut {\nfn advance_mut(&mut self, cnt: usize);\nfn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n}\n";
    let moved = root
        .replacen(trait_decl, "", 1)
        .replacen(bufmut_impl, "", 1);
    assert_eq!(
        moved.len() + trait_decl.len() + bufmut_impl.len(),
        root.len()
    );
    let by_path = moved.replace("BufMut", "extension::BufMut");
    let out_of_scope = format!(
        "pub mod extension {{\nuse super::{{BytesMut, Writer}};\n{trait_decl}{bufmut_impl}}}\n{by_path}"
    );
    assert!(!direct(&out_of_scope, CONCRETE_STORE_OWNER, body)?);
    let imported = format!("use extension::BufMut;\n{out_of_scope}");
    assert!(direct(&imported, CONCRETE_STORE_OWNER, body)?);

    // Third review hold (probes h1, h7). A `use` among the test's own
    // top-level statements establishes the trait...
    let own_import = format!("use super::extension::BufMut; {body}");
    assert!(direct(&out_of_scope, CONCRETE_STORE_OWNER, &own_import)?);
    // ...one in a sibling block does not reach the asserted call...
    let sibling_block =
        format!("{{ use super::extension::BufMut; let _ = BytesMut::new().writer(); }} {body}");
    assert!(!direct(
        &out_of_scope,
        CONCRETE_STORE_OWNER,
        &sibling_block
    )?);
    // ...and a path whose last segment spells the trait's name but names
    // another item brings no trait method into scope.
    let same_named_struct = format!("{out_of_scope}pub mod other {{\n    pub struct BufMut;\n}}\n");
    let other_import = format!("use super::other::BufMut; {body}");
    assert!(!direct(
        &same_named_struct,
        CONCRETE_STORE_OWNER,
        &other_import
    )?);
    assert!(direct(
        &same_named_struct,
        CONCRETE_STORE_OWNER,
        &own_import
    )?);

    // Fourth review hold (probes h9, h9b, h12, h13). A `cfg` on the `use`,
    // on a module in its path or on the trait declaration leaves the trait
    // unestablished...
    let gated_own = format!("#[cfg(any())] use super::extension::BufMut; {body}");
    assert!(!direct(&out_of_scope, CONCRETE_STORE_OWNER, &gated_own)?);
    for gate in ["#[cfg(any())]\n", "#[cfg_attr(test, cfg(any()))]\n"] {
        let gated_use = format!("{gate}{imported}");
        assert!(!direct(&gated_use, CONCRETE_STORE_OWNER, body)?, "{gate}");
        let gated_module = imported.replacen(
            "pub mod extension {",
            &format!("{gate}pub mod extension {{"),
            1,
        );
        assert_ne!(gated_module, imported);
        assert!(
            !direct(&gated_module, CONCRETE_STORE_OWNER, body)?,
            "{gate}"
        );
        let gated_trait = imported.replacen(trait_decl, &format!("{gate}{trait_decl}"), 1);
        assert_ne!(gated_trait, imported);
        assert!(!direct(&gated_trait, CONCRETE_STORE_OWNER, body)?, "{gate}");
        let gated_root_trait = root.replacen(trait_decl, &format!("{gate}{trait_decl}"), 1);
        assert_ne!(gated_root_trait, root);
        assert!(
            !direct(&gated_root_trait, CONCRETE_STORE_OWNER, body)?,
            "{gate}"
        );
    }
    // ...and so does any other binding of the trait's name in a scope that
    // is read: a declared item, or a `use` that binds the name to an item
    // that is not the trait. The reading is refused, not resolved.
    for other_binding in [
        "struct BufMut;",
        "use super::Limit as BufMut;",
        "use super::{BytesMut as BufMut};",
    ] {
        let shadowed = format!("{other_binding} {body}");
        assert!(
            !direct(&root, CONCRETE_STORE_OWNER, &shadowed)?,
            "{other_binding}"
        );
    }
    // A rename of the trait itself, in a nested list, still establishes it.
    let renamed = format!("use super::extension::{{BufMut as B}}; {body}");
    assert!(direct(&out_of_scope, CONCRETE_STORE_OWNER, &renamed)?);

    // Fifth review row (probe h15b). A second glob in the scope that passes
    // the parent's names through may bind the name to another item; the
    // trait is then not established through `use super::*;`, in either
    // order of the two globs.
    for globs in [
        "use super::other::*;\n    use super::*;",
        "use super::*;\n    use super::other::*;",
        "use super::{other::*, *};",
    ] {
        let two_globs = parsed_source(&format!(
            "{root}pub mod other {{\n    pub struct BufMut;\n}}\n\
             #[cfg(test)]\nmod tests {{\n    {globs}\n    #[test]\n    fn t() {{ {body} }}\n}}\n"
        ))?;
        assert!(!direct_in(&two_globs, CONCRETE_STORE_OWNER)?, "{globs}");
    }
    Ok(())
}

/// Second review hold on #19557: the autoref rival is a blanket impl, whose
/// row names a type parameter and is never ranked against the receiver.
/// With the by-value trait factory's impl removed in every build, rustc runs
/// `Alt::writer(&self)`. A blanket by-value rival beside an inherent `&self`
/// factory is withheld too: the blanket method is probed first.
#[test]
fn a_blanket_impl_rival_does_not_leave_a_factory_credited() -> Result<(), String> {
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.store_all(b\"hi\");";
    let limit_store =
        "impl StoreAll for Limit {\n    fn store_all(&mut self, src: &[u8]) { let _ = src; }\n}\n";
    let alt = "pub trait Alt {\n    fn writer(&self) -> Limit;\n}\n\
        impl<T> Alt for T {\n    fn writer(&self) -> Limit { Limit { left: 0 } }\n}\n";
    let root = format!("{}{limit_store}{alt}", concrete_store_all_fixture());
    // Compiled and in scope, the by-value trait factory is probed before the
    // blanket autoref one.
    assert!(direct(&root, CONCRETE_STORE_OWNER, body)?);
    let bufmut_impl = "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n";
    let disabled = root.replacen(bufmut_impl, &format!("#[cfg(any())]\n{bufmut_impl}"), 1);
    assert_ne!(disabled, root);
    assert!(!direct(&disabled, CONCRETE_STORE_OWNER, body)?);

    // An inherent `&self` factory returning the writer, beside a blanket
    // by-value `writer` returning `Limit`.
    let inherent_writer = disabled.replacen(
        "pub fn new() -> BytesMut { BytesMut { len: 0, cap: 8 } }\n",
        "pub fn new() -> BytesMut { BytesMut { len: 0, cap: 8 } }\n\
         pub fn writer(&self) -> Writer<BytesMut> { Writer { buf: BytesMut::new() } }\n",
        1,
    );
    assert_ne!(inherent_writer, disabled);
    let without_rival = inherent_writer.replacen(alt, "", 1);
    assert_ne!(without_rival, inherent_writer);
    assert!(direct(&without_rival, CONCRETE_STORE_OWNER, body)?);
    let by_value_rival = inherent_writer.replacen(
        "fn writer(&self) -> Limit { Limit { left: 0 } }",
        "fn writer(self) -> Limit { Limit { left: 0 } }",
        1,
    );
    assert_ne!(by_value_rival, inherent_writer);
    assert!(!direct(&by_value_rival, CONCRETE_STORE_OWNER, body)?);
    Ok(())
}

/// A shared-reference blanket factory is probed before a mutable-reference
/// inherent factory, so its return is the type the test receiver actually has.
#[test]
fn a_blanket_shared_factory_beats_the_mutable_inherent_one() -> Result<(), String> {
    let production = "pub struct Writer;\n\
        impl std::io::Write for Writer {\n    fn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }\n    fn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }\n    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }\n}\n\
        impl Writer {\n    pub fn new() -> Writer { Writer }\n    pub fn writer(&mut self) -> Writer { Writer }\n}\n\
        pub struct Limit;\n\
        impl std::io::Write for Limit {\n    fn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }\n    fn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }\n    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }\n}\n\
        pub trait Factory {\n    fn writer(&self) -> Limit;\n}\n\
        impl<T> Factory for T {\n    fn writer(&self) -> Limit { Limit }\n}\n";
    assert!(!direct(
        production,
        "impl std::io::Write for Writer::write_all",
        "let mut w = Writer::new().writer(); w.write_all(b\"hi\");"
    )?);
    Ok(())
}

/// Rust probes a shared-reference blanket factory before a mutable-reference
/// trait default. A compiled blanket trait that the test did not import is no
/// rival, while the same trait in scope is the method that actually runs.
#[test]
fn a_blanket_factory_rival_respects_trait_scope() -> Result<(), String> {
    let production = r#"pub struct Writer;
impl std::io::Write for Writer {
    fn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }
    fn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
pub struct Limit;
impl std::io::Write for Limit {
    fn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }
    fn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
pub struct BytesMut;
impl BytesMut {
    pub fn new() -> BytesMut { BytesMut }
}
pub trait BufMut {
    fn advance_mut(&mut self);
    fn writer(&mut self) -> Writer { Writer }
}
impl BufMut for BytesMut {
    fn advance_mut(&mut self) {}
}
pub trait Alt {
    fn writer(&self) -> Limit;
}
impl<T> Alt for T {
    fn writer(&self) -> Limit { Limit }
}
"#;
    let test = |imports: &str| {
        format!(
            "#![cfg(feature = \"std\")]\nuse std::io::Write;\nuse bytes::{{{imports}}};\n\n#[test]\nfn write_all() {{\n    let mut buf = BytesMut::new();\n    let mut w = buf.writer();\n    w.write_all(b\"hi\").unwrap();\n    assert!(true);\n}}\n"
        )
    };
    let without_alt = parsed_package(
        &[
            ("src/lib.rs", production),
            ("tests/test_writer.rs", &test("BufMut, BytesMut")),
        ],
        "bytes",
    )?;
    assert!(direct_in(
        &without_alt,
        "impl std::io::Write for Writer::write_all"
    )?);
    let with_alt = parsed_package(
        &[
            ("src/lib.rs", production),
            ("tests/test_writer.rs", &test("Alt, BufMut, BytesMut")),
        ],
        "bytes",
    )?;
    assert!(!direct_in(
        &with_alt,
        "impl std::io::Write for Writer::write_all"
    )?);

    // In a unit-test module, `Alt` may be declared beside the production
    // items without being in the test module's scope. Its declaration text is
    // not an import, so the control still credits the `BufMut` factory until
    // the test explicitly imports `Alt`.
    let unit = |imports: &str| {
        format!(
            "{production}\n#[cfg(test)]\nmod tests {{\n    use std::io::Write;\n    use super::{{{imports}}};\n\n    #[test]\n    fn write_all() {{\n        let mut buf = BytesMut::new();\n        let mut w = buf.writer();\n        w.write_all(b\"hi\").unwrap();\n        assert!(true);\n    }}\n}}\n"
        )
    };
    let unit_without_alt = parsed_source(&unit("BufMut, BytesMut"))?;
    assert!(direct_in(
        &unit_without_alt,
        "impl std::io::Write for Writer::write_all"
    )?);
    let unit_crate_without_alt = parsed_source(&unit("BufMut, BytesMut").replace(
        "use super::{BufMut, BytesMut}",
        "use crate::{BufMut, BytesMut}",
    ))?;
    assert!(direct_in(
        &unit_crate_without_alt,
        "impl std::io::Write for Writer::write_all"
    )?);
    let unit_with_alt = parsed_source(&unit("Alt, BufMut, BytesMut"))?;
    assert!(!direct_in(
        &unit_with_alt,
        "impl std::io::Write for Writer::write_all"
    )?);

    // A renamed re-export brings the same blanket trait into scope without
    // spelling its name in the test module. The bounded absence proof cannot
    // rule that rival out merely because `Alt` is absent from the module text.
    let unit_renamed = unit("BufMut, BytesMut, Hidden").replacen(
        "#[cfg(test)]",
        "pub use crate::Alt as Hidden;\n#[cfg(test)]",
        1,
    );
    assert_ne!(unit_renamed, unit("BufMut, BytesMut, Hidden"));
    let unit_renamed = parsed_source(&unit_renamed)?;
    assert!(!direct_in(
        &unit_renamed,
        "impl std::io::Write for Writer::write_all"
    )?);

    // A terminal `self` import names its parent path segment, so these spellings
    // are the same renamed blanket trait even though the literal leaf is `self`.
    for reexport in [
        "pub use crate::Alt::{self as Hidden};",
        "pub use crate::Alt::self as Hidden;",
        "pub use crate::{Alt::{self as Hidden}};",
        "pub use crate::Alt::{\n    self as Hidden,\n};",
    ] {
        let unit_self_renamed = unit("BufMut, BytesMut, Hidden").replacen(
            "#[cfg(test)]",
            &format!("{reexport}\n#[cfg(test)]"),
            1,
        );
        assert_ne!(unit_self_renamed, unit("BufMut, BytesMut, Hidden"));
        let unit_self_renamed = parsed_source(&unit_self_renamed)?;
        assert!(!direct_in(
            &unit_self_renamed,
            "impl std::io::Write for Writer::write_all"
        )?);
    }

    // A macro in the library root can generate the renamed re-export. Its
    // literal body names only `$path`/`$alias`; the invocation carries
    // `Alt`, so a package-local lexical read cannot prove the rival absent.
    let macro_reexport = format!(
        "macro_rules! reexport_trait {{\n    ($path:path, $alias:ident) => {{\n        pub use $path as $alias;\n    }};\n}}\n\
        reexport_trait!(crate::Alt, Hidden);\n{production}"
    );
    let macro_hidden = parsed_package(
        &[
            ("src/lib.rs", &macro_reexport),
            ("tests/test_writer.rs", &test("BufMut, BytesMut, Hidden")),
        ],
        "bytes",
    )?;
    assert!(!direct_in(
        &macro_hidden,
        "impl std::io::Write for Writer::write_all"
    )?);

    // An `include!` in the package can splice the same re-export from text
    // this bounded index does not read as part of the including file.
    let include_reexport = format!("include!(\"reexport.rs\");\n{production}");
    let include_hidden = parsed_package(
        &[
            ("src/lib.rs", &include_reexport),
            ("tests/test_writer.rs", &test("BufMut, BytesMut, Hidden")),
        ],
        "bytes",
    )?;
    assert!(!direct_in(
        &include_hidden,
        "impl std::io::Write for Writer::write_all"
    )?);

    // An item-position macro can splice the import into the test module. The
    // resolver need not expand the macro, but it must leave scope unknown.
    let unit_macro = unit("BufMut, BytesMut")
        .replacen(
            "#[cfg(test)]",
            "#[macro_export]\nmacro_rules! bring {\n    () => { use super::Alt; };\n}\n#[cfg(test)]",
            1,
        )
        .replacen(
            "\n    #[test]\n    fn write_all()",
            "\n    crate::bring!();\n\n    #[test]\n    fn write_all()",
            1,
        );
    assert!(unit_macro.contains("crate::bring!();"));
    let unit_macro_index = parsed_source(&unit_macro)?;
    assert!(!direct_in(
        &unit_macro_index,
        "impl std::io::Write for Writer::write_all"
    )?);

    // The same import can be spliced by a statement-position macro inside
    // the test body. Trusted standard assertions remain readable, but an
    // unknown statement macro leaves trait scope unknown.
    let unit_statement_macro = unit_macro.replacen(
        "fn write_all() {\n        let mut buf",
        "fn write_all() {\n        crate::bring!();\n        let mut buf",
        1,
    );
    assert_ne!(unit_statement_macro, unit_macro);
    let unit_statement_macro = parsed_source(&unit_statement_macro)?;
    assert!(!direct_in(
        &unit_statement_macro,
        "impl std::io::Write for Writer::write_all"
    )?);
    Ok(())
}

/// The final method owner's callback type is not evidence for the factory
/// receiver. Here the callback really receives `Writer`; only the hidden
/// macro-written factory on that type runs, so the indexed `BytesMut` factory
/// must not type `buf` or credit `Writer`'s `write_all`.
#[test]
fn a_callback_parameter_types_only_the_factory_receiver_it_declares() -> Result<(), String> {
    let production = r#"pub struct Writer;
impl std::io::Write for Writer {
    fn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }
    fn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
pub struct Limit;
impl std::io::Write for Limit {
    fn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }
    fn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
pub struct BytesMut;
impl BytesMut {
    pub fn new() -> BytesMut { BytesMut }
    pub fn writer(self) -> Writer { Writer }
}
macro_rules! hidden_writer {
    () => {
        impl Writer {
            pub fn writer(self) -> Limit { Limit }
        }
    };
}
hidden_writer!();
pub struct Runner;
impl Runner {
    pub fn new() -> Runner { Runner }
    pub fn run<F: Fn(Writer)>(&self, f: F) { f(Writer) }
}
"#;
    assert!(!direct(
        production,
        "impl std::io::Write for Writer::write_all",
        "use std::io::Write; Runner::new().run(|buf| { let mut w = buf.writer(); w.write_all(b\"hi\").unwrap(); });"
    )?);
    Ok(())
}

/// A disabled override does not remove its impl: when the trait supplies
/// defaults, the impl still supplies the default factory in a build where the
/// impl itself is compiled.
#[test]
fn a_disabled_override_keeps_the_impls_default_factory() -> Result<(), String> {
    let defaulted = WRITER.replacen(
        "fn advance_mut(&mut self, cnt: usize);",
        "fn advance_mut(&mut self, cnt: usize) { let _ = cnt; }",
        1,
    );
    assert_ne!(defaulted, WRITER);
    let gated_override = defaulted.replacen(
        "impl BufMut for BytesMut {\nfn advance_mut",
        "impl BufMut for BytesMut {\n#[cfg(any())]\nfn advance_mut",
        1,
    );
    assert_ne!(gated_override, defaulted);
    assert!(direct(
        &gated_override,
        WRITER_WRITE_ALL,
        "let mut w = BytesMut::new().writer(); w.write_all(b\"hi\");"
    )?);
    Ok(())
}

/// An unrelated implementor behind an unresolved feature gate is simply not
/// positive coverage. It cannot block credit already established for the
/// receiver's own unconditional impl.
#[test]
fn an_unknown_gate_on_another_implementor_does_not_block_the_receiver() -> Result<(), String> {
    let gated_limit = WRITER.replacen(
        "impl BufMut for Limit {",
        "#[cfg(feature = \"latent\")]\nimpl BufMut for Limit {",
        1,
    );
    assert_ne!(gated_limit, WRITER);
    assert!(direct(
        &gated_limit,
        WRITER_WRITE_ALL,
        "let mut w = BytesMut::new().writer(); w.write_all(b\"hi\");"
    )?);
    Ok(())
}

/// Configuration-gated rows never supply evidence the bounded resolver has
/// not established: a row removed in every build cannot compete, while an
/// unresolved feature gate withholds the factory reading.
#[test]
fn method_return_factory_resolution_respects_cfg_availability() -> Result<(), String> {
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.write_all(b\"hi\");";
    let disabled_inherent = format!(
        "{WRITER}#[cfg(any())]\n\
        impl BytesMut {{\n    pub fn writer(self) -> Limit {{ Limit {{ left: 0 }} }}\n}}\n"
    );
    assert!(direct(&disabled_inherent, WRITER_WRITE_ALL, body)?);

    let conditional_inherent = format!(
        "{WRITER}#[cfg(feature = \"writer\")]\n\
        impl BytesMut {{\n    pub fn writer(self) -> Writer<Self> where Self: Sized {{ Writer {{ buf: self }} }}\n}}\n"
    );
    assert!(!direct(&conditional_inherent, WRITER_WRITE_ALL, body)?);
    Ok(())
}

/// A reference impl is evidence for the reference type, not for the owned
/// type substituted into a factory return's generic coverage proof.
#[test]
fn a_reference_impl_does_not_prove_the_owned_factory_coverage_bound() -> Result<(), String> {
    let local_required_impl = WRITER.replacen(
        "impl<B: BufMut + Sized> std::io::Write for Writer<B> {\nfn write(&mut self, src: &[u8]) -> std::io::Result<usize> { let _ = src; Ok(0) }\nfn write_all(&mut self, src: &[u8]) -> std::io::Result<()> { let _ = src; Ok(()) }\n}\n",
        "impl<B: BufMut + Sized> WriteAll for Writer<B> {\nfn write_all(&mut self, src: &[u8]) { let _ = src; }\n}\n",
        1,
    );
    assert_ne!(local_required_impl, WRITER);
    let generic_store = local_required_impl
        .replace("WriteAll", "StoreAll")
        .replace("write_all", "store_all");
    let owner = "impl StoreAll for Writer<B>::store_all";
    let body = "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.store_all(b\"hi\");";
    let bounded_store = generic_store.replacen(
        "impl<B: BufMut + Sized> StoreAll",
        "impl<B: BufMut + Marker + Sized> StoreAll",
        1,
    );
    assert_ne!(bounded_store, generic_store);
    let marked = format!(
        "{bounded_store}pub trait Marker {{\n    fn mark(&self);\n}}\n\
        impl Marker for &mut BytesMut {{\n    fn mark(&self) {{}}\n}}\n"
    );
    assert!(!direct(&marked, owner, body)?);

    let concrete_marker =
        format!("{marked}impl Marker for BytesMut {{\n    fn mark(&self) {{}}\n}}\n");
    assert!(direct(&concrete_marker, owner, body)?);
    Ok(())
}

/// The method-return reading fails closed when the factory method or its
/// return is not established, and when a same-named inherent method can take
/// the call instead of the trait default.
#[test]
fn a_method_return_receiver_needs_the_one_indexed_method_and_its_return() -> Result<(), String> {
    for body in [
        "let mut buf = BytesMut::new(); let mut w = buf.missing(); w.write_all(b\"hi\");",
        "let mut buf = BytesMut::new(); let mut w = buf.writer().unwrap(); w.write_all(b\"hi\");",
    ] {
        assert!(!direct(WRITER, WRITER_WRITE_ALL, body)?, "{body}");
    }
    let wrong_return = WRITER.replacen(
        "fn writer(self) -> Writer<Self>",
        "fn writer(self) -> Limit",
        1,
    );
    assert!(!direct(
        &wrong_return,
        WRITER_WRITE_ALL,
        "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.write_all(b\"hi\");"
    )?);
    let inherent_rival = format!(
        "{WRITER}pub struct Rival;\n\
         impl Rival {{\n    pub fn writer(self) -> Rival {{ Rival }}\n}}\n\
         impl BufMut for Rival {{\n    fn advance_mut(&mut self, _cnt: usize) {{}}\n}}\n"
    );
    assert!(!direct(
        &inherent_rival,
        WRITER_WRITE_ALL,
        "let mut buf = Rival; let mut w = buf.writer(); w.write_all(b\"hi\");"
    )?);
    let macro_rival = format!(
        "{WRITER}macro_rules! inherent_writer {{\n\
            () => {{\n\
                impl BytesMut {{\n\
                    pub fn writer(self) -> Writer<Self> where Self: Sized {{ Writer {{ buf: self }} }}\n\
                }}\n\
            }};\n\
        }}\n\
        inherent_writer!();\n"
    );
    assert!(!direct(
        &macro_rival,
        WRITER_WRITE_ALL,
        "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.write_all(b\"hi\");"
    )?);
    Ok(())
}

#[test]
fn the_primitive_inherent_method_list_is_sorted() {
    assert!(
        super::PRIMITIVE_INHERENT_METHODS
            .windows(2)
            .all(|pair| pair[0] < pair[1])
    );
    for name in [
        "abs",
        "to_uppercase",
        "trim",
        "pow",
        "is_alphabetic",
        "then",
    ] {
        assert!(
            super::a_primitive_inherent_method_names_the_method(name),
            "{name}"
        );
    }
    assert!(!super::a_primitive_inherent_method_names_the_method(
        "shout"
    ));
}

/// The body every integration-shaped row below runs.
const STORE_BODY: &str =
    "let mut buf = BytesMut::new(); let mut w = buf.writer(); w.store_all(b\"hi\");";

/// `tests/test_writer.rs` of the package: `header` then one test.
fn integration_test(header: &str) -> String {
    format!("{header}\n#[test]\nfn t() {{ {STORE_BODY} }}\n")
}

/// Repair-required review on #19557 (real `bytes` replay): the acceptance
/// test is an integration test that imports the factory's trait through
/// the library's own crate name, `use bytes::{BufMut, BytesMut};`. The
/// import is read from the library root: the trait declared there, in a
/// module, or re-exported by a plain `pub use`, across module files. Each
/// credited row has a withheld twin.
#[test]
fn an_integration_test_imports_the_factory_trait_through_its_own_crate() -> Result<(), String> {
    let lib = concrete_store_all_fixture();
    let credited = |files: &[(&str, &str)]| -> Result<bool, String> {
        direct_in(&parsed_package(files, "bytes")?, CONCRETE_STORE_OWNER)
    };
    let imported = integration_test("use bytes::{BufMut, BytesMut, StoreAll};");
    assert!(credited(&[
        ("src/lib.rs", &lib),
        ("tests/test_writer.rs", &imported)
    ])?);
    // No import, another crate's namesake, and a module child of the test
    // crate (whose paths this read does not follow) stay withheld.
    for header in [
        "use bytes::{BytesMut, StoreAll};",
        "use other::BufMut;\nuse bytes::{BytesMut, StoreAll};",
    ] {
        assert!(
            !credited(&[
                ("src/lib.rs", &lib),
                ("tests/test_writer.rs", &integration_test(header))
            ])?,
            "{header}"
        );
    }
    assert!(!credited(&[
        ("src/lib.rs", &lib),
        ("tests/suite/writer.rs", &imported)
    ])?);
    // The library is not named `bytes` here, so the path names another crate.
    assert!(!direct_in(
        &parsed_package(
            &[("src/lib.rs", &lib), ("tests/test_writer.rs", &imported)],
            "octets"
        )?,
        CONCRETE_STORE_OWNER
    )?);

    // The trait and its impl in an out-of-line module, re-exported at the
    // root as the real crate does.
    let trait_decl = "pub trait BufMut {\nfn advance_mut(&mut self, cnt: usize);\nfn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n}\n";
    let bufmut_impl = "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n";
    let moved = lib.replacen(trait_decl, "", 1).replacen(bufmut_impl, "", 1);
    assert_eq!(
        moved.len() + trait_decl.len() + bufmut_impl.len(),
        lib.len()
    );
    let by_path = moved.replace("BufMut", "buf::BufMut");
    let module = format!("use super::{{BytesMut, Writer}};\n{trait_decl}{bufmut_impl}");
    let through_module =
        integration_test("use bytes::buf::BufMut;\nuse bytes::{BytesMut, StoreAll};");
    for (reexport, by_root_name, by_module_path) in [
        ("pub use crate::buf::BufMut;", true, true),
        ("pub use self::buf::BufMut;", true, true),
        ("pub use buf::BufMut;", true, true),
        ("", false, true),
        // Not a plain public re-export of the name, or not unconditional.
        ("pub(crate) use crate::buf::BufMut;", false, true),
        ("use crate::buf::BufMut;", false, true),
        (
            "#[cfg(feature = \"buf\")]\npub use crate::buf::BufMut;",
            false,
            true,
        ),
        ("pub use crate::buf::*;", false, true),
        ("pub use crate::buf::BufMut as Other;", false, true),
        (
            "pub use crate::buf::BufMut;\npub struct BufMut;",
            false,
            true,
        ),
    ] {
        let root = format!("pub mod buf;\n{reexport}\n{by_path}");
        for module_file in ["src/buf.rs", "src/buf/mod.rs"] {
            let files = [
                ("src/lib.rs", root.as_str()),
                (module_file, module.as_str()),
            ];
            let with = |test: &str| {
                let mut all = files.to_vec();
                all.push(("tests/test_writer.rs", test));
                credited(&all)
            };
            assert_eq!(with(&imported)?, by_root_name, "{reexport} {module_file}");
            assert_eq!(
                with(&through_module)?,
                by_module_path,
                "{reexport} {module_file}"
            );
        }
    }
    // A module the library gates, remaps or does not hold is not followed,
    // and neither is a same-named item that is not the trait.
    for declaration in [
        "#[cfg(feature = \"buf\")]\npub mod buf;",
        "#[path = \"buf.rs\"]\npub mod buf;",
    ] {
        let root = format!("{declaration}\npub use crate::buf::BufMut;\n{by_path}");
        for test in [&imported, &through_module] {
            assert!(
                !credited(&[
                    ("src/lib.rs", &root),
                    ("src/buf.rs", &module),
                    ("tests/test_writer.rs", test)
                ])?,
                "{declaration}"
            );
        }
    }
    let root = format!("pub mod buf;\npub use crate::buf::BufMut;\n{by_path}");
    assert!(!credited(&[
        ("src/lib.rs", &root),
        ("tests/test_writer.rs", &imported)
    ])?);
    let namesake = format!("{lib}pub mod other {{\n    pub struct BufMut;\n}}\n");
    assert!(!credited(&[
        ("src/lib.rs", &namesake),
        (
            "tests/test_writer.rs",
            &integration_test("use bytes::other::BufMut;\nuse bytes::{BytesMut, StoreAll};")
        )
    ])?);
    Ok(())
}

/// A module file named `main.rs` or `lib.rs` is a crate root only at the
/// crate root. As a nested module its out-of-line children live beneath its
/// stem, exactly as for any other `name.rs` module file.
#[test]
fn nested_main_and_lib_module_files_use_their_stem_directories() -> Result<(), String> {
    let lib = concrete_store_all_fixture();
    let trait_decl = "pub trait BufMut {\nfn advance_mut(&mut self, cnt: usize);\nfn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n}\n";
    let bufmut_impl = "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n";
    let moved = lib.replacen(trait_decl, "", 1).replacen(bufmut_impl, "", 1);
    assert_eq!(
        moved.len() + trait_decl.len() + bufmut_impl.len(),
        lib.len()
    );
    let module = format!("use crate::{{BytesMut, Writer}};\n{trait_decl}{bufmut_impl}");
    for module_name in ["main", "lib"] {
        let trait_path = format!("outer::{module_name}::buf::BufMut");
        let by_path = moved.replace("BufMut", &trait_path);
        let root = format!("pub mod outer;\n{by_path}");
        let outer = format!("pub mod {module_name};\n");
        let nested_mod = format!("src/outer/{module_name}.rs");
        let correct_child = format!("src/outer/{module_name}/buf.rs");
        let test = integration_test(&format!(
            "use bytes::{trait_path};\nuse bytes::{{BytesMut, StoreAll}};"
        ));
        let files = [
            ("src/lib.rs", root.as_str()),
            ("src/outer.rs", outer.as_str()),
            (nested_mod.as_str(), "pub mod buf;\n"),
            (correct_child.as_str(), module.as_str()),
            ("tests/test_writer.rs", test.as_str()),
        ];
        assert!(
            direct_in(&parsed_package(&files, "bytes")?, CONCRETE_STORE_OWNER)?,
            "{module_name}"
        );

        // The same child beside the nested module file is not the file Rust
        // reads, so it cannot establish the import.
        let wrong_files = [
            ("src/lib.rs", root.as_str()),
            ("src/outer.rs", outer.as_str()),
            (nested_mod.as_str(), "pub mod buf;\n"),
            ("src/outer/buf.rs", module.as_str()),
            ("tests/test_writer.rs", test.as_str()),
        ];
        assert!(
            !direct_in(
                &parsed_package(&wrong_files, "bytes")?,
                CONCRETE_STORE_OWNER
            )?,
            "{module_name}"
        );
    }
    Ok(())
}

/// A brace-only grouped import has no path segment of its own. When it does
/// not bind the trait's name, it must not block a plain trait re-export.
#[test]
fn an_unrelated_brace_only_import_does_not_block_a_trait_reexport() -> Result<(), String> {
    let lib = concrete_store_all_fixture();
    let trait_decl = "pub trait BufMut {\nfn advance_mut(&mut self, cnt: usize);\nfn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n}\n";
    let bufmut_impl = "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n";
    let moved = lib.replacen(trait_decl, "", 1).replacen(bufmut_impl, "", 1);
    assert_eq!(
        moved.len() + trait_decl.len() + bufmut_impl.len(),
        lib.len()
    );
    let by_path = moved.replace("BufMut", "buf::BufMut");
    let module = format!("use super::{{BytesMut, Writer}};\n{trait_decl}{bufmut_impl}");
    let root = format!("use {{std::fmt}};\npub mod buf;\npub use crate::buf::BufMut;\n{by_path}");
    let test = integration_test("use bytes::{BufMut, BytesMut, StoreAll};");
    assert!(direct_in(
        &parsed_package(
            &[
                ("src/lib.rs", &root),
                ("src/buf.rs", &module),
                ("tests/test_writer.rs", &test),
            ],
            "bytes",
        )?,
        CONCRETE_STORE_OWNER,
    )?);
    Ok(())
}

/// Documentation may mention the word `path`; only the actual `path`
/// attribute remaps an out-of-line module.
#[test]
fn module_documentation_does_not_remap_an_out_of_line_module() -> Result<(), String> {
    let lib = concrete_store_all_fixture();
    let trait_decl = "pub trait BufMut {\nfn advance_mut(&mut self, cnt: usize);\nfn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n}\n";
    let bufmut_impl = "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n";
    let moved = lib.replacen(trait_decl, "", 1).replacen(bufmut_impl, "", 1);
    assert_eq!(
        moved.len() + trait_decl.len() + bufmut_impl.len(),
        lib.len()
    );
    let by_path = moved.replace("BufMut", "buf::BufMut");
    let module = format!("use super::{{BytesMut, Writer}};\n{trait_decl}{bufmut_impl}");
    let root =
        format!("#[doc = \"A buffer path\"]\npub mod buf;\npub use crate::buf::BufMut;\n{by_path}");
    let test = integration_test("use bytes::{BufMut, BytesMut, StoreAll};");
    assert!(direct_in(
        &parsed_package(
            &[
                ("src/lib.rs", &root),
                ("src/buf.rs", &module),
                ("tests/test_writer.rs", &test),
            ],
            "bytes",
        )?,
        CONCRETE_STORE_OWNER,
    )?);
    Ok(())
}

/// Repair-required review on #19557: the real factory is
/// `#[cfg(feature = "std")] fn writer` and its test file is
/// `#![cfg(feature = "std")]`. A test that states the same single feature
/// runs only in builds that compile the factory. Any other pairing keeps
/// the feature unknown and the reading withheld.
#[test]
fn a_feature_gated_factory_is_read_by_a_test_under_the_same_feature() -> Result<(), String> {
    let lib = concrete_store_all_fixture();
    let factory = "fn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }";
    let gated = |gate: &str| {
        let gated = lib.replacen(factory, &format!("{gate}\n{factory}"), 1);
        assert_ne!(gated, lib);
        gated
    };
    let credited = |lib: &str, header: &str| -> Result<bool, String> {
        direct_in(
            &parsed_package(
                &[
                    ("src/lib.rs", lib),
                    (
                        "tests/test_writer.rs",
                        &integration_test(&format!(
                            "{header}\nuse bytes::{{BufMut, BytesMut, StoreAll}};"
                        )),
                    ),
                ],
                "bytes",
            )?,
            CONCRETE_STORE_OWNER,
        )
    };
    let std_gate = "#[cfg(feature = \"std\")]";
    let doc_gate = "#[cfg(feature = \"std\")]\n#[cfg_attr(docsrs, doc(cfg(feature = \"std\")))]";
    for gate in [std_gate, doc_gate] {
        assert!(
            credited(&gated(gate), "#![cfg(feature = \"std\")]")?,
            "{gate}"
        );
        // The test states no feature, or another one.
        assert!(!credited(&gated(gate), "")?, "{gate}");
        assert!(
            !credited(&gated(gate), "#![cfg(feature = \"alloc\")]")?,
            "{gate}"
        );
        assert!(
            !credited(&gated(gate), "#![cfg(not(feature = \"std\"))]")?,
            "{gate}"
        );
    }
    // Only a single positive feature pairs; identical text of any other
    // predicate does not, and a `cfg_attr` that can apply a `cfg` never does.
    for (gate, header) in [
        (
            "#[cfg(not(feature = \"std\"))]",
            "#![cfg(not(feature = \"std\"))]",
        ),
        (
            "#[cfg(all(feature = \"std\", unix))]",
            "#![cfg(all(feature = \"std\", unix))]",
        ),
        ("#[cfg(any())]", "#![cfg(feature = \"std\")]"),
        (
            "#[cfg(feature = \"std\")]\n#[cfg_attr(docsrs, cfg(any()))]",
            "#![cfg(feature = \"std\")]",
        ),
        (
            "#[cfg_attr(feature = \"std\", cfg(feature = \"std\"))]",
            "#![cfg(feature = \"std\")]",
        ),
    ] {
        assert!(!credited(&gated(gate), header)?, "{gate}");
    }
    // Ungated, the header changes nothing.
    assert!(credited(&lib, "#![cfg(feature = \"std\")]")?);
    assert!(credited(&lib, "")?);
    Ok(())
}

/// Rust skips an inherent method the call site cannot access and runs a
/// trait's method of the same name. A private `writer(&self) -> Writer` beside
/// an imported blanket `writer(&self) -> Limit` therefore gives an integration
/// test a `Limit`, while a test inside the declaring module still gets the
/// writer. Checked with `cargo test`: the integration row stays green when
/// `impl StoreAll for Writer<BytesMut>` is broken, and its `pub` twin fails.
#[test]
fn an_inherent_factory_wins_its_step_only_where_the_test_can_call_it() -> Result<(), String> {
    let lib = concrete_store_all_fixture().replacen(
        "fn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n",
        "",
        1,
    );
    assert_ne!(lib, concrete_store_all_fixture());
    let with = |visibility: &str| {
        format!(
            "{lib}pub trait Alt {{\n    fn writer(&self) -> Limit;\n}}\n\
            impl<T> Alt for T {{\n    fn writer(&self) -> Limit {{ Limit {{ left: 0 }} }}\n}}\n\
            impl BytesMut {{\n    {visibility}fn writer(&self) -> Writer<BytesMut> {{ Writer {{ buf: BytesMut::new() }} }}\n}}\n\
            impl StoreAll for Limit {{\n    fn store_all(&mut self, src: &[u8]) {{ let _ = src; }}\n}}\n"
        )
    };
    let test = integration_test("use bytes::{Alt, BytesMut, StoreAll};");
    for (visibility, across_crates) in [
        ("pub ", true),
        ("", false),
        ("pub(crate) ", false),
        ("pub(super) ", false),
        ("pub(in crate) ", false),
    ] {
        let production = with(visibility);
        let integration = parsed_package(
            &[("src/lib.rs", &production), ("tests/test_writer.rs", &test)],
            "bytes",
        )?;
        assert_eq!(
            direct_in(&integration, CONCRETE_STORE_OWNER)?,
            across_crates,
            "integration test, `{visibility}fn writer`"
        );
        assert!(
            direct(&production, CONCRETE_STORE_OWNER, STORE_BODY)?,
            "unit test, `{visibility}fn writer`"
        );
    }

    // Beside the module that holds a private factory, not inside it: the
    // test cannot call it either. `pub(crate)` covers the whole file.
    for (visibility, credited) in [("", false), ("pub(crate) ", true)] {
        let production = with("").replacen(
            "impl BytesMut {\n    fn writer(&self) -> Writer<BytesMut> { Writer { buf: BytesMut::new() } }\n}\n",
            &format!(
                "mod inner {{\n    use super::{{BytesMut, Writer}};\n    impl BytesMut {{\n        {visibility}fn writer(&self) -> Writer<BytesMut> {{ Writer {{ buf: BytesMut::new() }} }}\n    }}\n}}\n"
            ),
            1,
        );
        assert_ne!(production, with(""));
        assert_eq!(
            direct(&production, CONCRETE_STORE_OWNER, STORE_BODY)?,
            credited,
            "sibling module, `{visibility}fn writer`"
        );
    }
    Ok(())
}

/// A leading `::` starts at the extern prelude, on the path or on the group
/// around it. `pub use ::{std::io::Write};` re-exports the standard trait,
/// never the namesake a local `std::io` module declares.
#[test]
fn an_absolute_grouped_reexport_never_names_a_local_module() -> Result<(), String> {
    let lib = concrete_store_all_fixture();
    let trait_decl = "pub trait BufMut {\nfn advance_mut(&mut self, cnt: usize);\nfn writer(self) -> Writer<Self> where Self: Sized { Writer { buf: self } }\n}\n";
    let bufmut_impl = "impl BufMut for BytesMut {\nfn advance_mut(&mut self, cnt: usize) { self.len += cnt; }\n}\n";
    let moved = lib.replacen(trait_decl, "", 1).replacen(bufmut_impl, "", 1);
    assert_eq!(
        moved.len() + trait_decl.len() + bufmut_impl.len(),
        lib.len()
    );
    let by_path = moved.replace("BufMut", "exports::buf::BufMut");
    let test = integration_test("use bytes::exports::BufMut;\nuse bytes::{BytesMut, StoreAll};");
    for (reexport, credited) in [
        ("pub use self::{buf::BufMut};", true),
        ("pub use {self::buf::BufMut};", true),
        ("pub use ::{buf::BufMut};", false),
        ("pub use ::buf::BufMut;", false),
        ("pub use ::{{buf::BufMut}};", false),
    ] {
        let root = format!(
            "pub mod exports {{\n{reexport}\npub mod buf {{\nuse super::super::{{BytesMut, Writer}};\n{trait_decl}{bufmut_impl}}}\n}}\n{by_path}"
        );
        assert_eq!(
            direct_in(
                &parsed_package(
                    &[("src/lib.rs", &root), ("tests/test_writer.rs", &test)],
                    "bytes",
                )?,
                CONCRETE_STORE_OWNER,
            )?,
            credited,
            "{reexport}"
        );
    }
    Ok(())
}
