#![cfg(not(ripr_lib_test_skip = "analysis::classify::implicit_call"))]
use super::*;

/// A combining mark continues a Rust identifier and is no word character
/// here, so the invoked name starts after the whole character.
#[test]
fn a_macro_name_after_a_multibyte_character_is_read_without_slicing_it() {
    let definition = MacroDefinition::read("() => { cafe\u{301}!(); \u{d7}inner!(); }");
    assert_eq!(definition.invokes, ["cafe\u{301}", "inner"]);
    assert!(!MacroDefinition::read("() => { \u{d7}inner!(); }").opaque);
}

#[test]
fn operator_syntax_is_read_per_trait() {
    assert!(uses_syntax_of("Add", "Money(2) + Money(3)"));
    assert!(!uses_syntax_of("Add", "Money(2) - Money(3)"));
    assert!(uses_syntax_of("Neg", "let _ = -Money(1);"));
    assert!(!uses_syntax_of("Neg", "let f = |m| -> u32 { 1 };"));
    assert!(!uses_syntax_of("Neg", "x -= 1;"));
    assert!(uses_syntax_of("Not", "!flag"));
    assert!(!uses_syntax_of("Not", "assert_eq!(a, b); assert!(a != b);"));
    assert!(uses_syntax_of("Index", "table[2]"));
    assert!(uses_syntax_of("Drop", "fn t() { { let _g = Guard; } }"));
    assert!(!uses_syntax_of(
        "Drop",
        "fn t() { assert_eq!(Guard.id(), 1); }"
    ));
    assert!(uses_syntax_of("BitAnd", "a & b"));
    assert!(!uses_syntax_of("BitAnd", "let r = &flags; a && b"));
    assert!(uses_syntax_of("BitOr", "a | b"));
    assert!(!uses_syntax_of("BitOr", "v.iter().map(|x| x)"));
    assert!(!uses_syntax_of("Index", "let v = vec![1, 2];"));
    assert!(uses_syntax_of("Index", "table[2]"));
    assert!(!uses_syntax_of("Mul", "*r"));
}

#[test]
fn operator_positions_find_operators_not_lookalikes() {
    let binary = |code: &str, op: &str| operator_positions(code, op, true).len();
    let unary = |code: &str, op: &str| operator_positions(code, op, false).len();
    assert_eq!(binary("Money(2) + Money(3)", "+"), 1);
    assert_eq!(binary("x += 1", "+"), 0);
    assert_eq!(binary("a && b", "&"), 0);
    assert_eq!(binary("&x", "&"), 0);
    assert_eq!(binary("fn f() -> u32 { 1 }", "-"), 0);
    assert_eq!(binary("a - b", "-"), 1);
    assert_eq!(unary("let n = -Money(1);", "-"), 1);
    assert_eq!(unary("a != b", "!"), 0);
    assert_eq!(unary("assert!(x)", "!"), 0);
    assert_eq!(unary("let f = !flag;", "!"), 1);
    // A closure's pipes are not a bitwise or, and offsets survive blanking.
    let code = "let f = |x| x; a | b";
    let sites = operator_positions(code, "|", true);
    assert_eq!(sites.len(), 1);
    assert_eq!(&code[sites[0].at..sites[0].at + 1], "|");
}

#[test]
fn a_receiver_is_a_plain_name_only() {
    assert_eq!(ident_before("tile.area()", 4), Some("tile"));
    assert_eq!(ident_before("self.tile.area()", 9), None);
    assert_eq!(ident_before("shapes[0].area()", 9), None);
    // A multi-byte character before the name is a boundary, not a panic.
    let code = "x→tile.area()";
    assert_eq!(
        ident_before(code, code.find('.').unwrap_or(0)),
        Some("tile")
    );
}

#[test]
fn operands_are_bound_other_or_unknown() {
    let before = |code: &str| operand_before(code, code.find(" +").unwrap_or(0), "Money");
    assert!(before("Money(2) + 1") == Operand::Bound);
    // The unary operand of `-Money(1).0` is the field, not the `Money`.
    let after = |code: &str| operand_after(code, 1, "Money");
    assert!(after("-Money(1)") == Operand::Bound);
    assert!(after("-Money(1).0") == Operand::Unknown);
    assert!(after("-Money { v: 1 }.v") == Operand::Unknown);
    assert!(after("-Money(1)?") == Operand::Unknown);
    assert!(before("1 + 2") == Operand::Other);
    assert!(before("2.5 + 1.0") == Operand::Other);
    assert!(before("let t = Tile(1); t + t") == Operand::Other);
    assert!(before("let m = Money(1); m + m") == Operand::Bound);
    // A helper's return value, a constant, a field and a name with no
    // `let` are not typed, so none can rule the impl out.
    assert!(before("let m = money(1); m + m") == Operand::Unknown);
    assert!(before("Money::ZERO + 1") == Operand::Unknown);
    assert!(before("m.0 + 1") == Operand::Unknown);
    assert!(before("total + 1") == Operand::Unknown);
    // A constructor-named call says nothing about the type it returns.
    assert!(before("let v = Factory::new(); v + v") == Operand::Unknown);
    assert!(before("let v: Tile = make(); v + v") == Operand::Other);
    // A name bound twice may be the outer value at the use.
    assert!(before("let m = Money(1); { let m = Tile(1); } m + m") == Operand::Unknown);
    assert!(before("let t = Tile(1); for t in ts { t + t }") == Operand::Unknown);
    // A tighter operator before the token takes the operand first.
    assert!(before("let a = Tile(1); Money(2) * 3 + a") == Operand::Unknown);
    assert!(before("let t = Tile(1); x * t + 1") == Operand::Unknown);
    assert!(before("assert_eq!(1 + 2, 3)") == Operand::Other);
    // A postfix `[` or `?` on a bare name takes the operand first.
    assert!(after("-t[0]") == Operand::Unknown);
    assert!(after("!t?") == Operand::Unknown);
    // A literal can be the primitive `Self` of `impl Mul<Money> for f64`.
    assert!(operand_before("2.0 * x", 3, "f64") == Operand::Unknown);
    assert!(operand_after("-2.0", 1, "f64") == Operand::Unknown);
    // A match arm that destructures the name rebinds it.
    assert!(before("let t = Tile(1); match p { Foo { a: t } => t + t }") == Operand::Unknown);
    assert!(
        before("let t = Tile(1); match p { Some(t) if c => t + t, _ => 0 }") == Operand::Unknown
    );
}

#[test]
fn iteration_is_any_method_call_or_loop() {
    assert!(iterates("for n in Countdown(3) {}"));
    assert!(iterates("Countdown(3).any(|n| n == 3)"));
    assert!(iterates("it.next_back()"));
    assert!(iterates("it.len()"));
    assert!(iterates("Vec::from_iter(c)"));
    assert!(iterates("Iterator::next(&mut c)"));
    assert!(!iterates("assert_eq!(Countdown(3).0, 3);"));
    assert!(!iterates("let v = 1.5; assert_eq!(v, 1.5);"));
}

#[test]
fn assignment_operators_mutate_their_operand() {
    let code = "let mut acc = Money(0); let _ = acc += Money(1); assert_eq!(acc, Money(1));";
    assert!(binds_impl_value(code, "AddAssign", "Money"));
    let code = "let mut acc = Money(0); let _ = acc + Money(1); assert_eq!(1, 1);";
    assert!(!binds_impl_value(code, "Add", "Money"));
}

#[test]
fn a_result_is_used_unless_discarded() {
    let used = |code: &str| result_is_used(code, code.find(" +").unwrap_or(0));
    assert!(used("assert_eq!(a + b, c);"));
    assert!(used("let t = a + b; assert_eq!(t, c);"));
    assert!(used("acc = acc + b; assert_eq!(acc, c);"));
    assert!(used("let (x, y) = (a + b, 1);"));
    assert!(used("let t = P { v: 1 } + P { v: 2 }; assert_eq!(t, c);"));
    assert!(used("let Money(v) = a + b; assert_eq!(v, 5);"));
    assert!(used("let P { x } = p + q; assert_eq!(x, 5);"));
    assert!(!used("let _ = a + b; assert_eq!(1, 1);"));
    assert!(!used("let _unused = a + b; assert_eq!(1, 1);"));
    assert!(!used("let _ = P { v: 1 } + P { v: 2 };"));
}

#[test]
fn method_calls_need_a_dot_receiver_and_a_whole_name() {
    assert!(calls_method_named("shapes[0].area()", "area"));
    assert!(calls_method_named("s\n    .area ()", "area"));
    assert!(calls_method_named("s.area::<u32>()", "area"));
    assert!(!calls_method_named("area(&s)", "area"));
    assert!(!calls_method_named("s.areas()", "area"));
    assert!(!calls_method_named("s.total_area()", "area"));
    assert!(!calls_method_named("s.area", "area"));
}

#[test]
fn type_path_calls_need_the_owner_type_and_a_whole_name() {
    let path_owner = |sole_method| TypePathOwner {
        self_type: "Money".into(),
        trait_name: "Add".into(),
        sole_method,
        trait_unique: true,
        trait_args: None,
    };
    assert!(calls_by_type_path(
        "Money::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(calls_by_type_path(
        "Money::add::<u8>(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(calls_by_type_path(
        "<Money as Add>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    // A module-qualified path may name another module's `Money`; stay
    // conservative and leave the test syntax-only.
    assert!(!calls_by_type_path(
        "crate::Money::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path(
        "Other::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path(
        "MyMoney::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path(
        "Money::address(a)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path("Money::add", "add", &path_owner(true)));
    assert!(!calls_by_type_path(
        "<Other as Add>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path("m.add(a)", "add", &path_owner(true)));
    // Another trait's method of the same name, an inherent method that
    // wins `Type::name`, and stringified tokens are not this call.
    assert!(!calls_by_type_path(
        "<Money as Audit>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path(
        "Money::add(a, b)",
        "add",
        &path_owner(false)
    ));
    assert!(calls_by_type_path(
        "<Money as std::ops::Add>::add(a, b)",
        "add",
        &path_owner(false)
    ));
    assert!(!calls_by_type_path(
        "stringify!(Money::add(1, 2))",
        "add",
        &path_owner(true)
    ));
    // Another module's trait of the same name, an import of that trait, and
    // a second impl of the same trait for the type are not this call.
    assert!(!calls_by_type_path(
        "<Money as other::Add>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path(
        "use other::Add; <Money as Add>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    let mut twice = path_owner(true);
    twice.trait_unique = false;
    assert!(!calls_by_type_path(
        "<Money as Add>::add(a, b)",
        "add",
        &twice
    ));
    assert!(calls_by_type_path(
        "<Money as core::ops::Add>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    // Spelled trait arguments must be the impl header's (#10625).
    assert!(calls_by_type_path(
        "<Money as Add<Money>>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path(
        "<Money as Add<i64>>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    assert!(!calls_by_type_path(
        "Wrapper<<Money as Add<Money>>::Output>::add(a, b)",
        "add",
        &path_owner(true)
    ));
    let mut declared = path_owner(true);
    declared.trait_args = Some("i64".into());
    assert!(calls_by_type_path(
        "<Money as core::ops::Add< i64 >>::add(a, 1)",
        "add",
        &declared
    ));
    assert!(!calls_by_type_path(
        "<Money as Add<Money>>::add(a, b)",
        "add",
        &declared
    ));
    assert!(calls_by_type_path(
        "let _ = stringify!(x); Money::add(1, 2)",
        "add",
        &path_owner(true)
    ));
}

/// #11613: whether a trait is declared more than once is asked for each
/// finding behind a trait method, so only a file that spells the trait's
/// name is masked and split into words.
#[test]
fn only_files_that_spell_the_trait_are_read_for_its_declarations() -> Result<(), String> {
    let shadowed = |rival: &str| -> Result<(bool, usize), String> {
        let mut files = vec![
            (
                "src/lib.rs".to_string(),
                "pub trait Area { fn area(&self) -> u32; }\npub struct Tile;\nimpl Area for Tile { fn area(&self) -> u32 { 4 } }\n".to_string(),
            ),
            ("src/rival.rs".to_string(), rival.to_string()),
        ];
        files.extend((0..12).map(|n| {
            (
                format!("src/other{n}.rs"),
                format!("pub trait Other{n} {{ fn other(&self) -> u32; }}\n"),
            )
        }));
        let mut functions = Vec::new();
        let mut by_file = std::collections::BTreeMap::new();
        for (path, source) in &files {
            let path = std::path::Path::new(path);
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(path, source)?;
            functions.extend(facts.functions.clone());
            by_file.insert(path.to_path_buf(), facts);
        }
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions,
            files: by_file,
            ..Default::default()
        });
        let owner = index
            .functions()
            .iter()
            .find(|function| {
                function.name == "area" && impl_self_type_name(&function.id.0).is_some()
            })
            .ok_or("the impl method is indexed")?;
        let before = TRAIT_DECLARATION_SCANS.with(std::cell::Cell::get);
        let answer = trait_is_shadowed(owner, "Tile", &index, ImplicitCall::Dispatch);
        let scans = TRAIT_DECLARATION_SCANS.with(std::cell::Cell::get) - before;
        Ok((answer, scans))
    };
    assert_eq!(shadowed("pub fn quiet() {}\n")?, (false, 1));
    assert_eq!(shadowed("// a trait Area is elsewhere\n")?, (false, 2));
    assert_eq!(shadowed("pub trait Area {}\n")?, (true, 2));
    // Naming the trait beside another declaration declares nothing.
    assert_eq!(
        shadowed("use crate::Area;\npub trait Wide: Area {}\n")?,
        (false, 1)
    );
    Ok(())
}

#[test]
fn a_file_that_may_declare_a_trait_is_never_ruled_out() {
    for source in [
        "trait Area {}",
        "pub unsafe trait\n    Area<T> {}",
        "trait /* wide */ Area {}",
        "trait // wide\nArea {}",
        "m!(trait \"x\" Area)",
        "m!(trait r#\"x\"# Area)",
        "m!(trait b'x' Area)",
        "m!($trait: Area)",
        "trait Wide {}\ntrait Area {}",
    ] {
        assert!(may_declare_trait(source, "Area"), "{source}");
    }
    for source in [
        "trait Areas {}\nimpl Area for Tile {}",
        "trait Wide: Area {}",
        "subtrait Area",
        "traits Area",
        "Area trait",
    ] {
        assert!(!may_declare_trait(source, "Area"), "{source}");
    }
    // A combining mark and a vowel sign belong to the name, as in the scan
    // behind this check.
    for name in [
        "Za\u{308}hler",
        "\u{938}\u{902}\u{916}\u{94D}\u{92F}\u{93E}",
    ] {
        assert!(may_declare_trait(&format!("trait {name} {{}}"), name));
        assert!(!may_declare_trait(&format!("trait {name}s {{}}"), name));
    }
}
