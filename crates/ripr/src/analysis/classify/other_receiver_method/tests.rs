#![cfg(not(ripr_lib_test_skip = "analysis::classify::other_receiver_method"))]

use super::assertion_reads_other_receiver_method;
use crate::analysis::classify::owner_pin::{OwnerPinSyntax, OwnerScope};
use crate::analysis::facts::FunctionContainer;
use crate::analysis::facts::compose_fixture_source_roles;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary, summarize_file};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn fixture_index(files: &[(&str, &str)]) -> RustIndex {
    let mut index = RustIndex::default();
    index.package_names.insert("p".to_string());
    for (path, text) in files {
        let facts = summarize_file(PathBuf::from(path), (*text).to_string());
        index.extend_functions(facts.functions.iter().cloned());
        index.extend_tests(facts.tests.iter().cloned());
        index.insert_file_only(PathBuf::from(path), facts);
    }
    compose_fixture_source_roles(&mut index, Path::new(""));
    index
}

fn meta_flag_library() -> &'static str {
    "pub struct Meta { kind: u32 }\n\
impl Meta {\n\
    pub fn discount(&self, price: u32) -> u32 {\n\
        if price >= 100 { price - 10 + self.kind } else { price }\n\
    }\n\
}\n\
pub struct Flag { kind: u32 }\n\
impl Flag {\n\
    pub fn discount(&self, price: u32) -> u32 {\n\
        if price > 100 { price - 10 + self.kind } else { price }\n\
    }\n\
}\n"
}

fn owner_named<'a>(index: &'a RustIndex, type_name: &str) -> &'a FunctionSummary {
    let owners: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == "discount"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty } if self_ty == type_name
                )
        })
        .collect();
    assert_eq!(
        owners.len(),
        1,
        "expected one discount owner for {type_name}"
    );
    owners[0]
}

fn test_named<'a>(index: &'a RustIndex, name: &str) -> &'a TestSummary {
    let tests: Vec<_> = index
        .tests()
        .iter()
        .filter(|test| test.name == name)
        .collect();
    assert_eq!(tests.len(), 1, "expected one test named {name}");
    tests[0]
}

fn sole_assertion<'a>(test: &'a TestSummary) -> &'a crate::analysis::facts::OracleFact {
    assert_eq!(
        test.assertions.len(),
        1,
        "expected one assertion in {}",
        test.name
    );
    &test.assertions[0]
}

#[test]
fn unit_struct_receiver_on_changed_owner_stays_actionable() {
    let library = "pub struct Unit;\nimpl Unit {\n\
        pub fn provide(&self, x: i32) -> i32 { if x > 0 { x + 1 } else { 0 } }\n}\n";
    let test = "#[test]\nfn unit_value() { assert_eq!(Unit.provide(1), 2); }\n";
    let index = fixture_index(&[("src/lib.rs", library), ("tests/unit.rs", test)]);
    let owners: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| function.name == "provide")
        .collect();
    assert_eq!(owners.len(), 1);
    let owner = owners[0];
    let test = test_named(&index, "unit_value");
    let assertion = sole_assertion(test);
    let syntax = OwnerPinSyntax::default();
    assert!(
        !assertion_reads_other_receiver_method(
            &index,
            test,
            owner,
            assertion,
            &assertion.text,
            &|_| false,
            &syntax,
        ),
        "a unit struct value call on the owner must not withdraw credit"
    );
}

#[test]
fn shadowed_type_name_keeps_owner_credit() {
    let library = meta_flag_library();
    let test = "#[test]\nfn shadowed() {\n    struct Flag { v: u32 }\n    \
        impl Flag { fn discount(&self, _: u32) -> u32 { self.v } }\n    \
        let f = Flag { v: 9 };\n    assert_eq!(f.discount(100), 9);\n}\n";
    let index = fixture_index(&[("src/lib.rs", library), ("tests/shadow.rs", test)]);
    let owner = owner_named(&index, "Meta");
    let test = test_named(&index, "shadowed");
    let assertion = sole_assertion(test);
    let syntax = OwnerPinSyntax::default();
    assert!(
        !assertion_reads_other_receiver_method(
            &index,
            test,
            owner,
            assertion,
            &assertion.text,
            &|_| false,
            &syntax,
        ),
        "a test-local shadow of another type's name must not withdraw the owner's credit"
    );
}

#[test]
fn another_workspace_type_with_the_same_method_name_withdraws_credit() {
    let library = meta_flag_library();
    let test = "use p::{Flag, Meta};\n#[test]\nfn other_type() {\n    \
        let _ = Meta::new(1);\n    assert_eq!(Flag::new(1).discount(100), 100);\n}\n";
    let library = format!(
        "{library}impl Meta {{ pub fn new(kind: u32) -> Self {{ Meta {{ kind }} }} }}\n\
         impl Flag {{ pub fn new(kind: u32) -> Self {{ Flag {{ kind }} }} }}\n"
    );
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/other.rs", test)]);
    let owner = owner_named(&index, "Meta");
    let test = test_named(&index, "other_type");
    let assertion = sole_assertion(test);
    let syntax = OwnerPinSyntax::default();
    assert!(
        assertion_reads_other_receiver_method(
            &index,
            test,
            owner,
            assertion,
            &assertion.text,
            &|_| false,
            &syntax,
        ),
        "a call on another type's same-named method must withdraw credit from the owner"
    );
}

fn scaling_library(count: usize, change_line: bool) -> String {
    let op = if change_line { ">=" } else { ">" };
    (0..count)
        .map(|index| {
            format!(
                "pub struct S{index};\nimpl S{index} {{\n    pub fn run(&self, x: i32) -> i32 {{\n        if x {op} 3 {{ x }} else {{ 0 }}\n    }}\n}}\n"
            )
        })
        .collect()
}

fn scaling_tests(count: usize) -> String {
    (0..count)
        .map(|index| {
            format!(
                "#[test]\nfn t{index}() {{ assert_eq!(p::S{}.run(1), 1); }}\n",
                index % count
            )
        })
        .collect()
}

#[test]
fn constructor_call_receiver_withdraws_credit_from_owner() {
    let library = meta_flag_library();
    let library = format!(
        "{library}impl Meta {{ pub fn new(kind: u32) -> Self {{ Meta {{ kind }} }} }}\n\
         impl Flag {{ pub fn new(kind: u32) -> Self {{ Flag {{ kind }} }} }}\n"
    );
    let test = "#[test]\nfn ctor() { assert_eq!(Flag::new(1).discount(100), 100); }\n";
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/ctor.rs", test)]);
    let owner = owner_named(&index, "Meta");
    let test = test_named(&index, "ctor");
    let assertion = sole_assertion(test);
    let syntax = OwnerPinSyntax::default();
    assert!(
        assertion_reads_other_receiver_method(
            &index,
            test,
            owner,
            assertion,
            &assertion.text,
            &|_| false,
            &syntax,
        ),
        "Flag::new(1).discount must withdraw credit from Meta::discount"
    );
}

const READ_OWNER: &str = "\
pub struct T;
impl T {
    pub fn new() -> Self { T }
    pub fn read(&self, a: u64) -> u64 { if a > 1 { 3 } else { 4 } }
}
";
const OTHER_READ: &str = "\
pub struct S;
impl S {
    pub fn new() -> Self { S }
    pub fn read(&self, a: u64) -> u64 { a + 3 }
}
";

fn reads_other(index: &RustIndex, test: &TestSummary, syntax: &OwnerPinSyntax) -> bool {
    let owners: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == "read"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty } if self_ty == "T"
                )
        })
        .collect();
    assert_eq!(owners.len(), 1);
    // `unwrap` can contribute a separate assertion of its own.
    let assertions: Vec<_> = test
        .assertions
        .iter()
        .filter(|a| a.text.starts_with("assert_eq!("))
        .collect();
    assert_eq!(assertions.len(), 1);
    let assertion = assertions[0];
    assertion_reads_other_receiver_method(
        index,
        test,
        owners[0],
        assertion,
        &assertion.text,
        &|_| false,
        syntax,
    )
}

#[test]
fn a_qualified_constant_is_not_a_same_named_record_constructor() {
    let test = "use p::T;\n#[test]\nfn probe() {\n    let t = T::new();\n    let _ = t.read(1);\n    assert_eq!(p::FLAG.read(1), 4);\n}\n";
    let read = "impl FLAG { pub fn read(&self, a: u64) -> u64 { a + 3 } }";
    let record = format!("pub struct FLAG {{ pub n: u64 }}\n{read}");
    let value = "pub const FLAG: T = T;";
    for (items, other) in [
        (format!("pub struct FLAG;\n{read}"), true),
        (format!("{value}\npub mod other {{\n{record}\n}}"), false),
        (format!("{value}\n{record}"), false),
        (
            format!("{value}\npub mod other {{ pub struct FLAG; {read} }}"),
            false,
        ),
    ] {
        let library = format!("{READ_OWNER}{items}\n");
        let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", test)]);
        assert_eq!(
            reads_other(
                &index,
                test_named(&index, "probe"),
                &OwnerPinSyntax::default()
            ),
            other,
            "{items}"
        );
    }
}

#[test]
fn a_qualified_local_unit_can_be_private() {
    let read = "impl FLAG { pub fn read(&self, a: u64) -> u64 { a + 3 } }";
    for (root, nested) in [
        ("crate", false),
        ("self", false),
        ("crate", true),
        ("super", true),
    ] {
        for (items, other) in [
            (format!("struct FLAG;\n{read}"), true),
            (format!("pub(crate) struct FLAG;\n{read}"), true),
            (
                format!("const FLAG: T = T;\nmod other {{ pub struct FLAG; {read} }}"),
                false,
            ),
        ] {
            let parent = if nested { "super::" } else { "" };
            let mut test = format!(
                "#[test]\nfn probe() {{\n    let t = {parent}T::new();\n    let _ = t.read(1);\n    assert_eq!({root}::FLAG.read(1), 4);\n}}\n"
            );
            if nested {
                test = format!("#[cfg(test)]\nmod tests {{\n{test}}}\n");
            }
            let library = format!("{READ_OWNER}{items}\n{test}");
            let index = fixture_index(&[("src/lib.rs", &library)]);
            assert_eq!(index.tests().len(), 1);
            assert_eq!(
                reads_other(&index, &index.tests()[0], &OwnerPinSyntax::default()),
                other,
                "{library}"
            );
        }
    }
}

#[test]
fn a_method_on_a_qualified_unit_can_return_the_owner() {
    let library = format!(
        "{READ_OWNER}pub struct FLAG;\nimpl FLAG {{\n    pub fn read(&self, a: u64) -> u64 {{ a + 3 }}\n    pub fn unwrap(self) -> T {{ T }}\n}}\n"
    );
    let test =
        "#[test]\nfn probe() {\n    let v = p::FLAG.unwrap();\n    assert_eq!(v.read(1), 4);\n}\n";
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", test)]);
    assert!(!reads_other(
        &index,
        test_named(&index, "probe"),
        &OwnerPinSyntax::default()
    ));
}

#[test]
fn a_local_module_can_shadow_the_library_of_a_unit_struct() {
    let library = format!(
        "{READ_OWNER}pub struct FLAG;\nimpl FLAG {{ pub fn read(&self, a: u64) -> u64 {{ a + 3 }} }}\n"
    );
    let test = "mod p { pub const FLAG: ::p::T = ::p::T; }\n\
        #[test]\nfn local() { assert_eq!(p::FLAG.read(1), 4); }\n\
        #[test]\nfn absolute() { assert_eq!(::p::FLAG.read(1), 4); }\n";
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", test)]);
    let syntax = OwnerPinSyntax::default();
    assert!(!reads_other(&index, test_named(&index, "local"), &syntax));
    assert!(reads_other(&index, test_named(&index, "absolute"), &syntax));
}

fn check_unit_path(items: &str, local: &str, value: &str, other: bool) {
    let library = format!(
        "{READ_OWNER}pub struct FLAG;\nimpl FLAG {{ pub fn read(&self, a: u64) -> u64 {{ a + 3 }} }}\n"
    );
    let test = format!(
        "use p::T;\n{items}\n#[test]\nfn probe() {{\n    {local}\n    let t = T::new();\n    let _ = t.read(1);\n    assert_eq!({value}, 4);\n}}\n"
    );
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", &test)]);
    assert_eq!(
        reads_other(
            &index,
            test_named(&index, "probe"),
            &OwnerPinSyntax::default()
        ),
        other,
        "{test}"
    );
}

#[test]
fn a_body_local_type_can_own_the_constant_instead_of_the_library() {
    for (item, ty) in [
        ("struct p;", "p"),
        ("struct r#p;", "p"),
        ("enum p {}", "p"),
        ("union p { n: u64 }", "p"),
        ("struct A; type p = A;", "A"),
    ] {
        let local = format!("{item} impl {ty} {{ const FLAG: ::p::T = ::p::T; }}");
        check_unit_path("", &local, "p::FLAG.read(1)", false);
        check_unit_path("", &local, "::p::FLAG.read(1)", true);
    }
    check_unit_path("", "struct unrelated;", "p::FLAG.read(1)", true);
    check_unit_path("", "{ struct p; }", "p::FLAG.read(1)", true);
    let raw = "struct r#p; impl p { const FLAG: ::p::T = ::p::T; }";
    check_unit_path("", raw, "r#p :: r#FLAG.read(1)", false);
    check_unit_path("", raw, ":: r#p :: r#FLAG.read(1)", true);
}

#[test]
fn a_binding_inside_the_assertion_can_shadow_a_library_unit() {
    for item in [
        "struct p; impl p { const FLAG: ::p::T = ::p::T; }",
        "mod p { pub const FLAG: ::p::T = ::p::T; }",
    ] {
        for (path, other) in [("p::FLAG", false), ("::p::FLAG", true)] {
            check_unit_path("", "", &format!("{{ {item} {path}.read(1) }}"), other);
        }
    }
    check_unit_path("", "", "{ struct unrelated; p::FLAG.read(1) }", true);
    check_unit_path("", "", "{ { struct p; } p::FLAG.read(1) }", true);
    check_unit_path(
        "",
        "let _ = stringify!({ struct p; });",
        "p::FLAG.read(1)",
        true,
    );
}

#[test]
fn a_qualified_receiver_never_loses_its_outer_module() {
    let outer = "mod outer { pub mod p { pub const FLAG: ::p::T = ::p::T; } }";
    for path in [
        "outer::p::FLAG",
        "outer ::p::FLAG",
        "outer:: p::FLAG",
        "outer/*gap*/::p::FLAG",
        "outer::r#p::FLAG",
    ] {
        check_unit_path(outer, "", &format!("{path}.read(1)"), false);
    }
}

#[test]
fn a_library_unit_keeps_its_path_across_trivia_and_raw_identifiers() {
    for path in [
        "p ::FLAG",
        "p:: FLAG",
        "p/*gap*/::FLAG",
        "r#p::FLAG",
        "p::r#FLAG",
        "r#p :: r#FLAG",
    ] {
        for root in ["", "::"] {
            check_unit_path("", "", &format!("{root}{path}.read(1)"), true);
        }
    }
}

#[test]
fn a_sibling_block_cannot_bind_an_assertion_receiver() {
    let local = "struct p; impl p { const FLAG: ::p::T = ::p::T; }";
    check_unit_path("", &format!("{local} let v = p::FLAG;"), "v.read(1)", false);
    check_unit_path("", "let v = p::FLAG;", "v.read(1)", true);
    for sibling in [
        "{ struct p; impl p { const OTHER: u64 = 1; } let _ = p::OTHER; }",
        "let _ = stringify!({ struct p; p::OTHER });",
        "{ struct p; impl p { const FLAG: u64 = 1; } let _ = p::FLAG; }",
        "{ struct p; impl p { const FLAG: ::p::T = ::p::T; } let _ = p::FLAG; }",
        "{ struct p; impl p { const FLAG: ::p::T = ::p::T; } let _ = p::FLAG.read(1); }",
        "let _ = stringify!({ struct p; p::FLAG.read(1) });",
        "{ struct p; impl p { const FLAG: ::p::T = ::p::T; } let _unused = p::FLAG; }",
        "{ struct p; impl p { const FLAG: ::p::T = ::p::T; } let _ = &p::FLAG; }",
    ] {
        check_unit_path("", sibling, "p::FLAG.read(1)", true);
    }
    let lib = format!(
        "{READ_OWNER}pub struct FLAG; impl FLAG {{ pub fn read(&self, a: u64) -> u64 {{ a + 3 }} }}"
    );
    for (opening, closing, other) in [("}", "", true), ("", "}", false)] {
        let test = format!(
            "#[test] fn probe() {{ {{ {local} let _unused = p::FLAG; {opening} assert_eq!(p::FLAG.read(1), 4); {closing} }}"
        );
        let index = fixture_index(&[("src/lib.rs", &lib), ("tests/a.rs", &test)]);
        assert_eq!(
            reads_other(
                &index,
                test_named(&index, "probe"),
                &OwnerPinSyntax::default()
            ),
            other,
            "{test}"
        );
    }
}

#[test]
fn an_absolute_receiver_can_follow_an_expression_boundary() {
    let outer = "mod r#if { pub mod p { pub const FLAG: ::p::T = ::p::T; } }";
    check_unit_path(outer, "", "r#if ::p::FLAG.read(1)", false);
    for path in ["<T as Trait>::p::FLAG", "Outer::<T>::p::FLAG"] {
        assert_eq!(
            super::receiver_expression(&format!("{path}.read(1)"), path.len()),
            None
        );
    }
    for boundary in ["5 > ", "true => ", "if ", "if 1 < 2 && 5 > "] {
        let path = format!("{boundary}::p::FLAG");
        assert_eq!(
            super::receiver_expression(&format!("{path}.read(1)"), path.len()).as_deref(),
            Some("::p::FLAG")
        );
    }
    for root in ["", "::"] {
        let read = format!("{root}p::FLAG.read(1)");
        for expr in [
            format!("if 5 > {read} {{ 4 }} else {{ 0 }}"),
            format!("if 1 < 2 && 5 > {read} {{ 4 }} else {{ 0 }}"),
            format!("match true {{ true => {read}, false => 0 }}"),
            format!("if {read} == 4 {{ 4 }} else {{ 0 }}"),
        ] {
            check_unit_path("", "", &expr, true);
        }
    }
}

#[test]
fn a_multiline_sibling_can_share_a_boundary_line_with_an_assertion() {
    let lib = format!(
        "{READ_OWNER}pub struct FLAG;\nimpl FLAG {{ pub fn read(&self, a: u64) -> u64 {{ a + 3 }} }}\n"
    );
    let block =
        "{\n    struct p; impl p { const FLAG: ::p::T = ::p::T; }\n    let _unused = p::FLAG;\n}";
    let assertion = "assert_eq!(p::FLAG.read(1), 4);";
    for body in [
        format!("{block} {assertion}"),
        format!("{assertion} {block};"),
    ] {
        let test = format!(
            "use p::T;\n#[test]\nfn probe() {{\n    let t = T::new();\n    let _ = t.read(1);\n    {body}\n}}\n"
        );
        let index = fixture_index(&[("src/lib.rs", &lib), ("tests/a.rs", &test)]);
        assert!(
            reads_other(
                &index,
                test_named(&index, "probe"),
                &OwnerPinSyntax::default()
            ),
            "{test}"
        );
    }
}

#[test]
fn a_generic_operand_can_precede_an_absolute_receiver() {
    for root in ["", "::"] {
        let value = format!(
            "if std::convert::identity::<u64>(5) > {root}p::FLAG.read(1) {{ 4 }} else {{ 0 }}"
        );
        check_unit_path("", "", &value, true);
    }
}

#[test]
fn same_line_tests_with_identical_assertions_keep_their_own_receivers() {
    let library = format!("{READ_OWNER}{OTHER_READ}");
    let tests = "use p::{S, T};\n#[test] fn owner() { let t = T::new(); assert_eq!(t.read(1), 4); } #[test] fn rival() { let t = S::new(); assert_eq!(t.read(1), 4); }\n";
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", tests)]);
    let owner = test_named(&index, "owner");
    let rival = test_named(&index, "rival");
    assert_eq!(owner.start_line, rival.start_line);
    assert_eq!(sole_assertion(owner).text, sole_assertion(rival).text);
    for order in [
        [(owner, false), (rival, true)],
        [(rival, true), (owner, false)],
    ] {
        let syntax = OwnerPinSyntax::default();
        for (test, other) in order {
            assert_eq!(reads_other(&index, test, &syntax), other, "{}", test.name);
        }
    }
}

#[test]
fn a_borrowed_receiver_counts_each_same_named_method_once() {
    let mut library = READ_OWNER.to_owned();
    for n in 0..24 {
        library.push_str(&format!(
            "pub struct R{n};\nimpl R{n} {{ pub fn read(&self, a: u64) -> u64 {{ a + 3 }} }}\n"
        ));
    }
    let test = "use p::T;\n#[test]\nfn probe() {\n    let t = T::new();\n    assert_eq!((&t).read(1), 4);\n}\n";
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", test)]);
    let syntax = OwnerPinSyntax::default();
    super::METHOD_TYPE_VISITS.with(|visits| visits.set(0));
    assert!(!reads_other(&index, test_named(&index, "probe"), &syntax));
    // This spelling requires trying the rivals. The one owner and all
    // 24 rivals contribute to the uniqueness check exactly once.
    assert_eq!(syntax.inherent_owner_calls_resolve.borrow().len(), 24);
    assert_eq!(super::METHOD_TYPE_VISITS.with(|visits| visits.get()), 25);
}

#[test]
fn a_trait_method_on_the_rival_still_makes_dispatch_ambiguous() {
    let test = "use p::S;\n#[test]\nfn probe() {\n    let t = S::new();\n    assert_eq!(t.read(1), 4);\n}\n";
    for (extra, other) in [
        ("", true),
        (
            "pub trait Read { fn read(&self, a: u64) -> u64; }\nimpl Read for S { fn read(&self, a: u64) -> u64 { a } }\n",
            false,
        ),
    ] {
        let library = format!("{READ_OWNER}{OTHER_READ}{extra}");
        let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", test)]);
        assert_eq!(
            reads_other(
                &index,
                test_named(&index, "probe"),
                &OwnerPinSyntax::default()
            ),
            other,
            "{extra}"
        );
    }
}

#[test]
fn same_line_assertions_do_not_share_bind_other_memo() {
    let library = scaling_library(4, true);
    let test = "#[test]\nfn both() { assert_eq!(p::S2.run(1), 1); assert_eq!(p::S0.run(1), 1); }\n";
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/both.rs", test)]);
    let owners: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == "run"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty } if self_ty == "S0"
                )
        })
        .collect();
    assert_eq!(owners.len(), 1);
    let owner = owners[0];
    let test = test_named(&index, "both");
    assert_eq!(
        test.assertions.len(),
        2,
        "expected two assertions on one line"
    );
    let syntax = OwnerPinSyntax::default();
    for assertion in &test.assertions {
        let _ = assertion_reads_other_receiver_method(
            &index,
            test,
            owner,
            assertion,
            &assertion.text,
            &|_| false,
            &syntax,
        );
    }
    assert_eq!(
        syntax.other_receiver_bind_other.borrow().len(),
        2,
        "each assertion on the line needs its own bind-other memo entry"
    );
}

#[test]
fn enum_variant_path_is_not_typed_as_colliding_struct_name() {
    let library = "pub enum Mode { Flag }\npub struct Flag;\n\
impl Mode { pub fn discount(&self, price: u32) -> u32 { price } }\n\
impl Flag { pub fn discount(&self, price: u32) -> u32 { price + 1 } }\n";
    let test = "#[test]\nfn variant() { assert_eq!(p::Mode::Flag.discount(1), 1); }\n";
    let index = fixture_index(&[("src/lib.rs", library), ("tests/variant.rs", test)]);
    let owners: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == "discount"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty } if self_ty == "Mode"
                )
        })
        .collect();
    assert_eq!(owners.len(), 1);
    let owner = owners[0];
    let test = test_named(&index, "variant");
    let assertion = sole_assertion(test);
    let syntax = OwnerPinSyntax::default();
    assert!(
        !assertion_reads_other_receiver_method(
            &index,
            test,
            owner,
            assertion,
            &assertion.text,
            &|_| false,
            &syntax,
        ),
        "Mode::Flag.discount must not withdraw credit as if it were struct Flag"
    );
}

#[test]
fn bind_other_withdraws_for_qualified_other_type_call() {
    const COUNT: usize = 8;
    let library = scaling_library(COUNT, true);
    let tests = scaling_tests(COUNT);
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", &tests)]);
    let owners: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == "run"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty } if self_ty == "S0"
                )
        })
        .collect();
    assert_eq!(owners.len(), 1);
    let owner = owners[0];
    let test = test_named(&index, "t5");
    let assertion = sole_assertion(test);
    let syntax = OwnerPinSyntax::default();
    assert!(
        assertion_reads_other_receiver_method(
            &index,
            test,
            owner,
            assertion,
            &assertion.text,
            &|_| false,
            &syntax,
        ),
        "p::S5.run must withdraw credit from S0::run"
    );
    assert_eq!(
        syntax.inherent_owner_calls_resolve.borrow().len(),
        1,
        "bind-other should need one inherent resolve for a single other-type call"
    );
}

#[test]
fn scaling_qualified_receiver_resolves() {
    const COUNT: usize = 8;
    let library = scaling_library(COUNT, true);
    let tests = scaling_tests(COUNT);
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", &tests)]);
    let owners: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == "run"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty } if self_ty == "S0"
                )
        })
        .collect();
    assert_eq!(owners.len(), 1);
    let owner = owners[0];
    let test = test_named(&index, "t5");
    let syntax = OwnerPinSyntax::default();
    let scope = OwnerScope::new(&owner.name, owner.start_line, &owner.file);
    let resolved = crate::analysis::classify::owner_pin::test_receiver_named_type(
        test, "p::S5", scope, &index, &syntax,
    );
    assert_eq!(resolved.as_deref(), Some("S5"));
}

#[test]
fn two_hundred_fifty_same_named_methods_finish_within_budget() {
    const COUNT: usize = 250;
    const BUDGET: Duration = Duration::from_secs(8);
    let library = scaling_library(COUNT, true);
    let tests = scaling_tests(COUNT);
    let index = fixture_index(&[("src/lib.rs", &library), ("tests/a.rs", &tests)]);
    let owners: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == "run"
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty } if self_ty == "S0"
                )
        })
        .collect();
    assert_eq!(owners.len(), 1);
    let owner = owners[0];
    assert_eq!(index.tests().len(), COUNT);
    let assertion_total: usize = index
        .tests()
        .iter()
        .map(|test| test.assertions.len())
        .sum();
    assert_eq!(
        assertion_total, COUNT,
        "scaling fixture must exercise one assertion per test"
    );
    let syntax = OwnerPinSyntax::default();
    let started = Instant::now();
    for test in index.tests().iter() {
        for assertion in &test.assertions {
            let _ = assertion_reads_other_receiver_method(
                &index,
                test,
                owner,
                assertion,
                &assertion.text,
                &|_| false,
                &syntax,
            );
        }
    }
    let elapsed = started.elapsed();
    let bind_memo = syntax.other_receiver_bind_other.borrow().len();
    let inherent_memo = syntax.inherent_owner_calls_resolve.borrow().len();
    assert_eq!(
        bind_memo, COUNT,
        "bind-other memo should retain one verdict per scaling assertion, got {bind_memo}"
    );
    assert!(
        inherent_memo > 0,
        "inherent resolve memo should reflect nonempty traversal, got {inherent_memo}"
    );
    assert!(
        inherent_memo <= COUNT,
        "expected at most one inherent resolve per assertion, got {inherent_memo}"
    );
    assert!(
        elapsed < BUDGET,
        "{COUNT} types and {COUNT} tests took {elapsed:?} (bind memo {bind_memo}, inherent memo {inherent_memo}), budget {BUDGET:?}"
    );
}
