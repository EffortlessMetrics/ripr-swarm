use super::declared_type_names;

#[test]
fn module_level_items_are_counted() {
    assert_eq!(
        declared_type_names(
            "pub struct Buffer { bytes: [u8; 4] }\nenum Kind { A }\nunion Raw { a: u8 }\npub type Alias = Buffer;\nmod inner { pub(crate) type Nested = u8; }\n"
        ),
        ["Buffer", "Kind", "Raw", "Alias", "Nested"]
    );
}

#[test]
fn associated_types_of_traits_and_impls_are_left_out() {
    assert_eq!(
        declared_type_names(
            "pub struct Buffer;\npub trait Sealed: Copy {\n    type Buffer: 'static;\n    fn write(self);\n}\nimpl Sealed for u64 {\n    type Buffer = [u8; 20];\n    fn write(self) {}\n}\n#[cfg(feature = \"x\")]\npub(crate) unsafe impl<T> Sealed for Vec<[T; 2]> where T: Copy {\n    type Buffer = T;\n    fn write(self) {}\n}\n"
        ),
        ["Buffer"]
    );
}

#[test]
fn associated_types_in_a_macro_rules_body_are_left_out() {
    // itoa's `impl_Integer!` shape.
    assert_eq!(
        declared_type_names(
            "macro_rules! impl_Integer {\n    ($t:ty) => {\n        impl Sealed for $t {\n            type Buffer = [u8; 20];\n            fn write(self) {}\n        }\n    };\n}\n"
        ),
        Vec::<&str>::new()
    );
}

#[test]
fn a_type_alias_a_macro_arm_emits_is_counted() {
    // The arm's matcher spells `impl`; the alias it emits is a real item.
    assert_eq!(
        declared_type_names(
            "macro_rules! alias {\n    (impl $t:ty) => {\n        type Buffer = $t;\n    };\n}\n"
        ),
        ["Buffer"]
    );
}

#[test]
fn a_type_inside_another_macros_call_is_counted() {
    // A call's tokens may be emitted anywhere, whatever they look like.
    assert_eq!(
        declared_type_names("define! {\n    impl Shape {\n        type Buffer = u8;\n    }\n}\n"),
        ["Buffer"]
    );
    assert_eq!(
        declared_type_names(
            "impl Shape {\n    emit! { type Buffer = u8; }\n}\ntrait_alias! { type Other = u8; }\n"
        ),
        ["Buffer", "Other"]
    );
    // A multi-byte whitespace character between `!` and the name.
    assert_eq!(
        declared_type_names(
            "define!\u{2028}shape {\n    impl Shape {\n        type Buffer = u8;\n    }\n}\n"
        ),
        ["Buffer"]
    );
}

#[test]
fn a_type_alias_local_to_a_method_body_is_counted() {
    assert_eq!(
        declared_type_names(
            "impl Shape {\n    fn area(&self) -> u8 {\n        type Buffer = u8;\n        struct Local;\n        0\n    }\n}\nfn free() -> impl Sized {\n    type Inner = u8;\n}\nextern \"C\" {\n    type Opaque;\n}\n"
        ),
        ["Buffer", "Local", "Inner", "Opaque"]
    );
}

#[test]
fn unpaired_delimiters_keep_every_later_type() {
    assert_eq!(
        declared_type_names("fn broken() { ) }\nimpl Shape {\n    type Buffer = u8;\n}\n"),
        ["Buffer"]
    );
}

#[test]
fn an_unclosed_group_keeps_every_type() {
    // The mismatch comes after the impl: its type is counted after all.
    assert_eq!(
        declared_type_names("impl Shape {\n    type Buffer = u8;\n}\nfn broken() { (\n"),
        ["Buffer"]
    );
    assert_eq!(
        declared_type_names("impl Shape {\n    type Buffer = u8;\n}\nfn broken() { ) }\n"),
        ["Buffer"]
    );
}

#[test]
fn a_block_inside_an_impl_or_trait_header_is_not_the_body() {
    assert_eq!(
        declared_type_names(
            "struct W<const N: usize>;\nimpl W<{ type Buffer = u8; 3 }> {}\ntrait Q<const N: usize = { type Other = u8; 1 }> {}\nimpl Shape where W<{ type Third = u8; 2 }>: Sized {}\n"
        ),
        ["W", "Buffer", "Other", "Third"]
    );
    // A where clause may end in a comma, a `+` or an empty bound.
    assert_eq!(
        declared_type_names(
            "impl<T> Tr for S<T>\nwhere\n    T: Copy,\n{\n    type Buffer = u8;\n}\ntrait U<T>\nwhere\n    T: Fn(u8) -> u8 +,\n{\n    type Other;\n}\nimpl Q<u8, { type Kept = u8; 3 }> for u8 {}\n"
        ),
        ["Kept"]
    );
    // A `>` inside parentheses or brackets closes no generic bracket.
    assert_eq!(
        declared_type_names(
            "impl W<ty!(>), { type Buffer = u8; 0 }> {}\nimpl W<[u8; (2 > 1) as usize], { type Other = u8; 0 }> {}\nimpl Tr for [u8; 3] {\n    type Out = u8;\n}\nimpl<F: Fn(u8) -> u8> Tr for (F, u8) {\n    type Out = u8;\n}\n"
        ),
        ["Buffer", "Other"]
    );
}
