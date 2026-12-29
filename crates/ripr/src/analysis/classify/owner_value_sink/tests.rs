#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_value_sink"))]
use super::*;
use crate::analysis::syntax::ra::shadow_facts_for_body_text;

fn flow(body: &str, assertion: &str) -> OwnerValueFlow {
    kept_flow(body, assertion, None)
}

fn kept_flow(body: &str, assertion: &str, kept_field: Option<&str>) -> OwnerValueFlow {
    let (_, let_bindings) = shadow_facts_for_body_text(body);
    let test = TestSummary {
        name: "t".to_string(),
        body: body.to_string().into(),
        assertions: Vec::new(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: 1,
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::from_vec(let_bindings),
        generated: None,
    };
    let oracle = OracleFact {
        text: assertion.to_string(),
        line: 1,
        kind: crate::domain::OracleKind::ExactValue,
        strength: crate::domain::OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    owner_field_value_flow(&test, &oracle, "over", kept_field, None, &|_| false)
}

/// #14726: under the strict pairing reading, one reaching part does not
/// hide a sibling-field read beside it, and a local this reader cannot
/// follow to one `let` counts as masked.
#[test]
fn a_sibling_field_read_anywhere_masks_the_pairing_reading() {
    let masked = |body: &str, assertion: &str| {
        let (_, let_bindings) = shadow_facts_for_body_text(body);
        let test = TestSummary {
            name: "t".to_string(),
            body: body.to_string().into(),
            assertions: Vec::new(),
            file: "src/lib.rs".into(),
            start_line: 1,
            end_line: 1,
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::from_vec(let_bindings),
            generated: None,
        };
        owner_record_read_masked_anywhere(&test, assertion, "over", "big")
    };
    let boundary = "let b = over(10);\n";
    for assertion in [
        "assert_eq!((b.retries, over(9).big), (3, true));",
        "assert_eq!([b.retries == 3, over(9).big], [true, true]);",
        "assert_eq!(b.retries + u32::from(over(9).big), 4);",
        "assert!(b.retries.eq(&u32::from(over(9).big)));",
        "assert_eq!(over(10).retries, 3);",
        "assert!(b.summary().is_empty() || over(9).big);",
        "assert_eq!(over(9).big.then(|| b.retries), Some(3));",
        "assert_eq!(if over(9).big { b.retries } else { 0 }, 3);",
        "assert_eq!(match over(9).big { true => b.retries, false => 0 }, 3);",
    ] {
        let body = format!("{boundary}{assertion}");
        assert!(masked(&body, assertion), "{assertion}");
    }
    // A local bound twice may be the record.
    let twice =
        "let b = over(10);\nlet b = over(10);\nassert_eq!((b.retries, over(9).big), (3, true));";
    assert!(masked(
        twice,
        "assert_eq!((b.retries, over(9).big), (3, true));"
    ));
    // Every read through the kept field or the whole record stays clear,
    // and so does a local that does not hold the record.
    for assertion in [
        "assert!(b.big);",
        "assert_eq!(b.big, true);",
        "assert_eq!((b.big, over(9).big), (true, false));",
        "assert_eq!(over(10), want);",
        "assert_eq!(over(10).big, want);",
    ] {
        let body = format!("{boundary}let want = true;\n{assertion}");
        assert!(!masked(&body, assertion), "{assertion}");
    }
}

/// #14701: only a plain `assert!` whose whole condition is the kept field
/// read off the owner's record (optionally negated once) is a field pin.
#[test]
fn a_bare_assert_on_the_kept_field_is_a_field_pin() {
    let pins = |body: &str, assertion: &str| {
        let (_, let_bindings) = shadow_facts_for_body_text(body);
        let test = TestSummary {
            name: "t".to_string(),
            body: body.to_string().into(),
            assertions: Vec::new(),
            file: "src/lib.rs".into(),
            start_line: 1,
            end_line: 1,
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::from_vec(let_bindings),
            generated: None,
        };
        bool_field_assertion(&test, assertion, "over", "big")
    };
    for assertion in [
        "assert!(over(10).big);",
        "assert!(!over(9).big);",
        "assert!(over(10).big, \"big at ten\");",
        "assert!((over(10).big));",
        "assert!(!(over(9).big));",
        "assert!(over(10).clone().big);",
        "assert!(over(10).unwrap().big);",
    ] {
        assert!(pins(assertion, assertion), "{assertion}");
    }
    let body = "let o = over(10);\nassert!(o.big);";
    assert!(pins(body, "assert!(o.big);"));
    for assertion in [
        "assert!(over(10).retries);",
        "assert!(over(10).big && ok);",
        "assert!(over(10).big || true);",
        "assert!(!!over(10).big);",
        "assert!(over(10).big == true);",
        "assert!(over(10).inner.big);",
        "assert!(wrap(over(10)).big);",
        "assert!(other(10).big);",
        "assert!(over(10).big());",
        "debug_assert!(over(10).big);",
        "assert_eq!(over(10).big, true);",
        "assert!(matches!(over(10), Opts { big: true, .. }));",
        "my::assert!(over(10).big);",
        // A namesake path or a method of the same name may be another
        // function.
        "assert!(rival::over(10).big);",
        "assert!(crate::over(10).big);",
        "assert!(over::<u8>(10).big);",
        "assert!(cfg.over(10).big);",
    ] {
        assert!(!pins(assertion, assertion), "{assertion}");
    }
    // A nested `fn over` or a local `over` shadows the owner.
    for body in [
        "fn over(_: u32) -> Opts { Opts { big: true } }\nassert!(over(10).big);",
        "let over = |_: u32| Opts { big: true };\nassert!(over(10).big);",
    ] {
        assert!(!pins(body, "assert!(over(10).big);"), "{body}");
    }
    // A `mut` or `ref` local may be overwritten before the read.
    for body in [
        "let mut o = over(10);\no.big = true;\nassert!(o.big);",
        "let ref o = over(10);\nassert!(o.big);",
        // Another pattern binds the same name.
        "let o = over(10);\nif let Some(o) = other() {\n assert!(o.big);\n}",
        "let o = over(10);\nfor o in list {\n assert!(o.big);\n}",
        "let o = over(10);\nlet f = |o: Opts| assert!(o.big);",
        // A write-capable initializer or a write through the name.
        "let o = &mut over(10);\no.big = true;\nassert!(o.big);",
        "let o = over(10).as_mut();\nassert!(o.big);",
        "let o = & mut over(10);\nlet alias = &mut *o;\nalias.big = true;\nassert!(o.big);",
        "let o = &\tmut over(10);\nassert!(o.big);",
        "let o = over(10);\n*o = other();\nassert!(o.big);",
    ] {
        assert!(!pins(body, "assert!(o.big);"), "{body}");
    }
}

#[test]
fn a_use_that_may_bind_the_owner_name_elsewhere_refuses_the_pin() {
    let root = std::path::Path::new("src/lib.rs");
    let nested = std::path::Path::new("src/opts.rs");
    let deeper = std::path::Path::new("src/a/b.rs");
    for source in [
        "fn opts() {}\nmod tests {\n use super::*;\n fn t() {}\n}",
        "fn opts() {}\nmod tests {\n use super::opts;\n fn t() {}\n}",
        "use crate::opts;\nfn t() {}",
        "use demo::opts;\nfn t() {}",
        "use demo::{opts, Opts};\nfn t() {}",
        "use demo::*;\nfn t() {}",
        "use crate::rival::other;\nfn t() {}",
    ] {
        assert!(
            !source_may_rebind_owner(source, "opts", root, 1, root),
            "{source}"
        );
    }
    for source in [
        "use crate::rival::opts;\nfn t() {}",
        "use rival::nested::opts;\nfn t() {}",
        "use crate::rival::*;\nfn t() {}",
        "use crate::{rival::{opts}};\nfn t() {}",
        "use crate::make as opts;\nfn t() {}",
        "fn t() { use crate::rival::opts; }",
    ] {
        assert!(
            source_may_rebind_owner(source, "opts", root, 1, root),
            "{source}"
        );
    }
    assert!(source_may_rebind_owner(
        "use crate::opts;",
        "opts",
        nested,
        1,
        nested
    ));
    // A crate-root glob reaches a rival when the owner is not at the root.
    assert!(source_may_rebind_owner(
        "use crate::*;",
        "opts",
        nested,
        1,
        root
    ));
    assert!(source_may_rebind_owner(
        "use demo::*;",
        "opts",
        nested,
        1,
        root
    ));
    let inline = "fn opts() {}\nmod tests {\n use super::*;\n fn t() {}\n}";
    assert!(!source_may_rebind_owner(inline, "opts", nested, 1, nested));
    // The owner in an inline module: `super::*` reads the file-level
    // namesake instead.
    let rival = "fn opts() {}\nmod inner {\n pub fn opts() {}\n}\nmod tests {\n use super::*;\n}";
    assert!(source_may_rebind_owner(rival, "opts", nested, 3, nested));
    assert!(!source_may_rebind_owner(rival, "opts", nested, 1, nested));
    // `super` names a module this reader can place only in the owner's
    // own file, and only at the depth of the `use`: from a test file
    // elsewhere (`crate::a::b`) or from a nested inline module it names
    // a parent module that may define a rival of the same name.
    for (source, test_file) in [
        ("use super::*;\nfn t() {}", deeper),
        ("use super::opts;\nfn t() {}", deeper),
        ("mod tests {\n use super::*;\n fn t() {}\n}", deeper),
        ("mod tests {\n use super::opts;\n fn t() {}\n}", deeper),
        ("use super::*;\nfn t() {}", root),
        ("mod outer {\n mod tests {\n  use super::*;\n }\n}", root),
        ("mod outer {\n mod tests {\n  use super::opts;\n }\n}", root),
        ("mod tests {\n use self::opts;\n}", root),
        ("mod tests {\n use super::super::*;\n}", root),
        // A local module named like a crate.
        (
            "mod tests {\n use super::rival;\n use rival::opts;\n}",
            root,
        ),
        ("mod rival {}\nuse rival::opts;", root),
    ] {
        assert!(
            source_may_rebind_owner(source, "opts", root, 1, test_file),
            "{source} in {test_file:?}"
        );
    }
}

/// #16006: with tuple component `1` kept, only a whole-tuple or `.1` read
/// on the owner call reaches; a projection to another component masks.
#[test]
fn a_kept_tuple_component_refuses_other_field_reads() {
    let (_, let_bindings) = shadow_facts_for_body_text("");
    let test = TestSummary {
        name: "t".to_string(),
        body: String::new().into(),
        assertions: Vec::new(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: 1,
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::from_vec(let_bindings),
        generated: None,
    };
    let mask_helper = |_: &str| false;
    assert!(owner_tuple_component_read_masked_anywhere(
        &test,
        "assert_eq!(pair(0).0, 0);",
        "pair",
        1,
        &mask_helper,
    ));
    assert!(!owner_tuple_component_read_masked_anywhere(
        &test,
        "assert_eq!(pair(0), (0, true));",
        "pair",
        1,
        &mask_helper,
    ));
    assert!(!owner_tuple_component_read_masked_anywhere(
        &test,
        "assert_eq!(pair(0).1, true);",
        "pair",
        1,
        &mask_helper,
    ));
    assert!(owner_tuple_component_read_masked_anywhere(
        &test,
        "assert!(matches!(pair(0), (_, 3)));",
        "pair",
        0,
        &mask_helper,
    ));
    assert!(!owner_tuple_component_read_masked_anywhere(
        &test,
        "assert!(matches!(pair(0), (true, 3)));",
        "pair",
        0,
        &mask_helper,
    ));
    let body = "#[test] fn t() { let r = pair(0); assert!(matches!(r, (_, 3))); }";
    let (_, let_bindings) = shadow_facts_for_body_text(body);
    let test = TestSummary {
        name: "t".to_string(),
        body: body.into(),
        assertions: Vec::new(),
        file: "src/lib.rs".into(),
        start_line: 1,
        end_line: 1,
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::from_vec(let_bindings),
        generated: None,
    };
    assert!(owner_tuple_component_read_masked_anywhere(
        &test,
        "assert!(matches!(r, (_, 3)));",
        "pair",
        0,
        &mask_helper,
    ));
    assert!(owner_tuple_component_read_masked_anywhere(
        &test,
        "assert!(matches!(f(10, 3), (true | false, 3)));",
        "f",
        0,
        &mask_helper,
    ));
    assert!(owner_tuple_component_read_masked_anywhere(
        &test,
        "assert_eq!(snd(f(10, 3)), 3);",
        "f",
        0,
        &mask_helper,
    ));
    assert!(owner_tuple_component_read_masked_anywhere(
        &test,
        "assert_eq!(f(10, 3).snd(), 3);",
        "f",
        0,
        &mask_helper,
    ));
}

/// #14562: with the changed field `big` kept, the owner's record reaches
/// the compared operand whole or through `big` only.
#[test]
fn a_kept_field_is_read_only_whole_or_through_that_field() {
    for assertion in [
        "assert_eq!(over(10).big, true);",
        "assert!(over(10).big);",
        "assert!(!over(10).big);",
        "assert_eq!(over(10), Opts { retries: 3, big: true });",
        "assert_eq!(over(10).clone().big, true);",
        "assert_eq!(over(10).unwrap().big, true);",
        "assert_eq!(over(10).big.to_string(), \"true\");",
        "assert!(over(10).eq(&want));",
        "assert!(matches!(over(10), Opts { big: true, .. }));",
        "assert_eq!(over(10).borrow().big, true);",
        "assert_eq!(wrap(over(10)).inner.big, true);",
    ] {
        assert_eq!(
            kept_flow(assertion, assertion, Some("big")),
            OwnerValueFlow::Reaches,
            "{assertion}"
        );
    }
    for assertion in [
        "assert_eq!(over(10).retries, 3);",
        "assert_eq!(over(10).unwrap().retries, 3);",
        "assert_eq!(over(10).summary(), \"x\");",
        "assert_eq!(over(10).retries.big, 3);",
        "assert_eq!(Some(over(10).retries).unwrap(), 3);",
        "assert_eq!(assert_ok!(over(10)).retries, 3);",
        "assert_eq!(over(10).0, 3);",
        "assert_eq!(match over(10) { Opts { retries, .. } => retries }, 3);",
        "assert!(matches!(over(10), Opts { retries: 3, .. }));",
    ] {
        assert_eq!(
            kept_flow(assertion, assertion, Some("big")),
            OwnerValueFlow::Masked,
            "{assertion}"
        );
        // Without a kept field the same assertion reads the owner's value.
        assert_eq!(
            kept_flow(assertion, assertion, None),
            OwnerValueFlow::Reaches,
            "{assertion}"
        );
    }
    // A named zero is fail-open for the zero-literal gate (#17872).
    assert_eq!(
        flow(
            "let z = 0; assert_eq!(over(10) * z, 0);",
            "assert_eq!(over(10) * z, 0);"
        ),
        OwnerValueFlow::Reaches
    );
    let body = "let o = over(10);\nassert_eq!(o.retries, 3);";
    assert_eq!(
        kept_flow(body, "assert_eq!(o.retries, 3);", Some("big")),
        OwnerValueFlow::Masked
    );
    let body = "let o = over(10);\nassert_eq!(o.big, true);";
    assert_eq!(
        kept_flow(body, "assert_eq!(o.big, true);", Some("big")),
        OwnerValueFlow::Reaches
    );
}

fn one(assertion: &str) -> OwnerValueFlow {
    flow(assertion, assertion)
}

#[test]
fn value_reaching_shapes_read_reaches() {
    for assertion in [
        "assert_eq!(over(10), true);",
        "assert!(over(10));",
        "assert!(!over(9));",
        "assert!(over(10) == true);",
        "assert_eq!(over(10) as u8, 1);",
        "assert_eq!((over(10), over(9)), (true, false));",
        "assert_eq!(Some(over(10)), Some(true));",
        "assert_eq!(!over(10), false);",
        "assert_eq!(over(10).then_some(1), Some(1));",
        "assert_eq!(if over(10) { 1 } else { 2 }, 1);",
        "assert_eq!(match over(10) { true => 'y', false => 'n' }, 'y');",
        "assert_eq!((over(10), 1).0, true);",
        // #20189: the owner's own element, selected by its literal position.
        "assert_eq!([over(10), true][0], true);",
        "assert_eq!([true, over(10)][1], true);",
        "assert_eq!(Some(over(10)).unwrap(), true);",
        "assert_eq!(vec![over(10), over(9)], vec![true, false]);",
        "assert_eq!(format!(\"{}, {}\", 1, over(10)), \"1, true\");",
        "assert!(matches!(over(10), true));",
        "assert_eq!(u8::from(over(10)), 1);",
        "assert_eq!(cart.over(10), true);",
        "assert_eq!(Cart::over(&cart, 10), true);",
        "assert!(ready && over(10));",
        "assert!(true.eq(&over(10)));",
        "assert!(Some(over(10)).eq(&Some(true)));",
        "assert!(vec![over(10)].contains(&true));",
        "assert_eq!(Some(over(10)).unwrap_or(false), true);",
        "assert_eq!([over(10)].first(), Some(&true));",
        "assert_eq!(vec![over(10)].pop(), Some(true));",
        "assert_eq!(format!(\"a, b ({})\", over(10)), \"a, b (true)\");",
        "assert_eq!(match over(10) { true => ',', false => 'n' }, ',');",
        "assert_eq!(over(10), true, \"got {}\", Some(over(10)).is_some());",
        // #14276 review: a turbofish comma does not split the operand,
        // and a comparing method reads its argument past a masked receiver.
        "assert_eq!(over::<u8, u16>(10), true);",
        "assert!(Some(over(9)).is_some().eq(&over(10)));",
        // Multiplication by a nonzero literal still depends on the call.
        "assert_eq!(over(10) as u32 * 3, 3);",
        "assert_eq!(cart.over(10) as u32 * 3, 3);",
        // #17872 fail-open residuals: casts, negated/computed zeros, floats
        // and named zeros keep the existing reading.
        "assert_eq!(over(10) * 0u32 as u32, false);",
        "assert_eq!(over(10) * -0i32, false);",
        "assert_eq!(over(10) * (1u32 - 1), false);",
        "assert_eq!(over(10) * 0.0, false);",
        "assert_eq!(over(10) * Z, false);",
    ] {
        assert_eq!(one(assertion), OwnerValueFlow::Reaches, "{assertion}");
    }
}

#[test]
fn discarded_or_masked_owner_values_read_masked() {
    for assertion in [
        "assert_eq!(Some(over(10)).is_some(), true);",
        "assert_eq!(vec![over(10)].len(), 1);",
        "assert_eq!((over(10), 1).1, 1);",
        // #20189: an array element the owner call did not fill.
        "assert_eq!([over(10), true][1], true);",
        "assert_eq!(([true, over(10)])[0], true);",
        "assert_eq!({ over(10); true }, true);",
        "assert_eq!(first(true, over(10)), true);",
        "assert_eq!(Some(true).unwrap_or(over(10)), true);",
        "assert_eq!(Some(true).unwrap_or_else(|| over(10)), true);",
        "assert_eq!(r.unwrap_or_else(|_| over(10)), true);",
        "assert_eq!(false.then(|| over(10)), None);",
        "assert_eq!(o.map(|_| over(10)), None);",
        "assert_eq!(None::<u32>.map_or(true, |_| over(10)), true);",
        "assert_eq!(if true { true } else { over(10) }, true);",
        "assert_eq!(std::iter::repeat_with(|| over(10)).take(0).count(), 0);",
        "assert!(true || over(10));",
        "assert_eq!([over(10)].len(), 1);",
        "assert_eq!(Some(over(10)).iter().count(), 1);",
        "assert_eq!([over(10)].first().is_some(), true);",
        "assert_eq!(Some(over(10)).map(|_| 1), Some(1));",
        // #17872: a zero-scaled operand carries no owner value, whichever
        // side the zero is written on and for a method call on a receiver.
        "assert_eq!(over(10) * 0, false);",
        "assert_eq!(0 * over(10), false);",
        "assert_eq!(over(10) * 0u32, false);",
        "assert_eq!(over(10) * 0x0, false);",
        "assert_eq!(over(10) * 0_0u32, false);",
        "assert_eq!((over(10)) * (0), false);",
        "assert_eq!(cart.over(10) * 0, false);",
    ] {
        assert_eq!(one(assertion), OwnerValueFlow::Masked, "{assertion}");
    }
}

#[test]
fn an_assertion_without_an_owner_call_reads_absent() {
    for assertion in [
        "assert_eq!(label(10), \"big\");",
        "assert_eq!(true, true);",
        "assert_eq!(1, 1, \"over(10) was {}\", over(10));",
        "assert_eq!(recover(10), true);",
        "assert_that!(over(10)).is_true();",
        "assert_eq!(first(true, over), true);",
        "assert_eq!(first(config.over, 1), true);",
        "assert_eq!(first(\"over(10)\", 1), true);",
    ] {
        assert_eq!(one(assertion), OwnerValueFlow::Absent, "{assertion}");
    }
}

#[test]
fn a_single_let_binding_is_followed_to_its_initializer() {
    assert_eq!(
        flow(
            "let a = over(10); assert_eq!(a, true);",
            "assert_eq!(a, true);"
        ),
        OwnerValueFlow::Reaches
    );
    assert_eq!(
        flow(
            "let v = match Some(1) { Some(_) => true, None => over(10) }; assert_eq!(v, true);",
            "assert_eq!(v, true);"
        ),
        OwnerValueFlow::Masked
    );
    assert_eq!(
        flow(
            "let a = over(10); let b = Some(a); assert_eq!(b.is_some(), true);",
            "assert_eq!(b.is_some(), true);"
        ),
        OwnerValueFlow::Masked
    );
    // A `claims` extraction returns the payload it asserted on.
    assert_eq!(
        flow(
            "let v = assert_ok!(over(10)); assert_eq!(v, true);",
            "assert_eq!(v, true);"
        ),
        OwnerValueFlow::Reaches
    );
    assert_eq!(
        flow(
            "let v = assert_some!(Some(over(10))); assert_eq!(v, true);",
            "assert_eq!(v, true);"
        ),
        OwnerValueFlow::Reaches
    );
    // Control: a macro outside the list keeps the masked reading.
    assert_eq!(
        flow(
            "let v = assert_matches!(over(10), true); assert_eq!(v, ());",
            "assert_eq!(v, ());"
        ),
        OwnerValueFlow::Masked
    );
}

/// #19988: subtracting the same owner-derived value from itself agrees on
/// both versions; a different call, a changed input, a different string
/// argument or a merely similar name still reaches.
#[test]
fn a_subtraction_of_the_same_owner_value_reads_masked() {
    for (body, assertion) in [
        (
            "let a = over(10) as u32; assert_eq!(a - a, 0);",
            "assert_eq!(a - a, 0);",
        ),
        (
            "let a = over(10) as u32; let b = over(10) as u32; assert_eq!(a - b, 0);",
            "assert_eq!(a - b, 0);",
        ),
        (
            "let a = over(10) as u32; assert_eq!(a.wrapping_sub(a), 0);",
            "assert_eq!(a.wrapping_sub(a), 0);",
        ),
        (
            "let a = over(10) as u32; assert_eq!(a.saturating_sub(a), 0);",
            "assert_eq!(a.saturating_sub(a), 0);",
        ),
    ] {
        assert_eq!(flow(body, assertion), OwnerValueFlow::Masked, "{body}");
    }
    for (body, assertion) in [
        (
            "let a = over(10) as u32; let b = over(9) as u32; assert_eq!(a - b, 1);",
            "assert_eq!(a - b, 1);",
        ),
        (
            "let a = over(10) as u32; assert_eq!(a - 0, 1);",
            "assert_eq!(a - 0, 1);",
        ),
        (
            "let mut q = 10; let a = over(q) as u32; q = 9; assert_eq!(a - over(q) as u32, 1);",
            "assert_eq!(a - over(q) as u32, 1);",
        ),
        (
            "let a = over(\"1234567890\") as u32; let b = over(\"123456789\") as u32; assert_eq!(a - b, 1);",
            "assert_eq!(a - b, 1);",
        ),
        (
            "let a = over(\"a  b\") as u32; let b = over(\"a b\") as u32; assert_eq!(a - b, 1);",
            "assert_eq!(a - b, 1);",
        ),
        (
            "let a = 1; let aasu32 = 2; let v = over(a as u32) as u32; let w = over(aasu32) as u32; assert_eq!(v - w, 1);",
            "assert_eq!(v - w, 1);",
        ),
    ] {
        assert_eq!(flow(body, assertion), OwnerValueFlow::Reaches, "{body}");
    }
}

#[test]
fn a_name_bound_more_than_once_or_by_a_pattern_is_not_followed() {
    assert_eq!(
        flow(
            "let v = Some(over(10)).is_some();\nlet v = true;\nassert_eq!(v, true);",
            "assert_eq!(v, true);"
        ),
        OwnerValueFlow::Absent
    );
    assert_eq!(
        flow(
            "let (a, _b) = (over(10), 1); assert_eq!(a, true);",
            "assert_eq!(a, true);"
        ),
        OwnerValueFlow::Absent
    );
}

/// #17066: a helper the test file declares once, whose body never reads its
/// one parameter, ignores the owner value; any read, a second item of the
/// name, a method or an unparsed file keeps the forwarding reading.
#[test]
fn helper_ignores_its_argument_only_when_the_body_never_reads_it() {
    let file = |helpers: &str| format!("pub fn over(q: u32) -> bool {{ q > 1 }}\n{helpers}\n");
    for (helpers, name) in [
        ("fn ignore(v: bool) -> bool { let _ = v; true }", "ignore"),
        ("fn ignore(_: bool) -> bool { true }", "ignore"),
        ("fn ignore<T>(_v: T) -> bool { true }", "ignore"),
        ("fn ignore(v: bool) -> bool { v; true }", "ignore"),
        ("fn ignore(v: bool) -> bool { _ = v; true }", "ignore"),
        ("fn r#ignore(v: bool) -> bool { true }", "ignore"),
        // #17276: `use super::*` in an inline module reads this file.
        (
            "mod tests { use super::*; fn ignore(_: bool) -> bool { true } }",
            "ignore",
        ),
    ] {
        assert!(
            helper_ignores_its_argument(&file(helpers), name),
            "{helpers}"
        );
    }
    for (helpers, name) in [
        ("fn keep(v: bool) -> bool { v }", "keep"),
        ("fn keep(v: bool) -> bool { let _ = v; v }", "keep"),
        ("fn keep(v: bool) -> bool { !v }", "keep"),
        ("fn keep(v: bool) -> String { format!(\"{v}\") }", "keep"),
        ("fn keep(v: bool) -> bool { let w = v; true }", "keep"),
        // Two items of the name: the call cannot be resolved to one.
        (
            "fn twice(_: bool) -> bool { true } mod m { pub fn twice(v: bool) -> bool { v } }",
            "twice",
        ),
        // A method is not what a bare call names.
        (
            "struct S; impl S { fn ignore(_: bool) -> bool { true } }",
            "ignore",
        ),
        // Two parameters, or a destructuring pattern.
        ("fn ignore(_: bool, b: bool) -> bool { b }", "ignore"),
        ("fn ignore((a, _): (bool, bool)) -> bool { true }", "ignore"),
        // A `use` binds the name the test calls; the declared one is a decoy.
        (
            "mod decoy { pub fn ignore(_: bool) -> bool { true } } use crate::fwd::ignore;",
            "ignore",
        ),
        (
            "mod decoy { pub fn ignore(_: bool) -> bool { true } } use crate::fwd::keep as ignore;",
            "ignore",
        ),
        // #17276: a glob may bring a forwarding `ignore` from another file.
        (
            "mod decoy { pub fn ignore(_: bool) -> bool { true } } use crate::fwd::*;",
            "ignore",
        ),
        (
            "mod tests { use crate::fwd::*; fn ignore(_: bool) -> bool { true } }",
            "ignore",
        ),
        (
            "mod tests { use super::{*}; fn ignore(_: bool) -> bool { true } }",
            "ignore",
        ),
        // `super` of the file's top level is another file.
        (
            "use super::*; fn ignore(_: bool) -> bool { true }",
            "ignore",
        ),
        // Not declared at all.
        ("", "ignore"),
        // A file that does not parse cleanly.
        ("fn ignore(_: bool) -> bool { true", "ignore"),
    ] {
        assert!(
            !helper_ignores_its_argument(&file(helpers), name),
            "{helpers}"
        );
    }
}

/// #17711: a binding of the helper's name shadows the helper only where its
/// scope may hold the call. A `let`, deferred or not, counts everywhere; a
/// closure parameter, `match` arm, `if let` or `for` pattern counts only
/// when its scope calls the name; inside macro tokens any spelling that is
/// not a call or path segment counts.
#[test]
fn a_body_binding_shadows_the_helper_only_where_its_scope_may_hold_the_call() {
    let body = |statements: &str| format!("fn t() {{\n{statements}\n}}");
    for statements in [
        "let ignore = |v: bool| v; assert_eq!(ignore(over(10)), true);",
        "let ignore; ignore = |v: bool| v; assert_eq!(ignore(over(10)), true);",
        "{ let ignore = |v: bool| v; } assert_eq!(ignore(over(10)), true);",
        "let check = |ignore: fn(bool) -> bool| assert_eq!(ignore(over(10)), true);",
        "let check = |r#ignore: fn(bool) -> bool| assert_eq!(r#ignore(over(10)), true);",
        "match id { Some(ignore) => assert_eq!(ignore(over(10)), true), None => {} }",
        "if let Some(ignore) = id { assert_eq!(ignore(over(10)), true); }",
        "for ignore in ids { assert_eq!(ignore(over(10)), true); }",
        "fn inner(ignore: fn(bool) -> bool) { assert_eq!(ignore(over(10)), true); }",
        "let check = |ignore: fn(bool) -> bool| ignore::<>(true);",
        "assert!((|ignore: fn(bool) -> bool| ignore(over(10)))(id));",
        "assert!(matches!(id, Some(ignore) if ignore(over(10))));",
        "fn t( {",
    ] {
        assert!(body_may_bind(&body(statements), "ignore"), "{statements}");
    }
    for statements in [
        "assert_eq!(ignore(over(10)), true);",
        "let _ = |ignore: u8| ignore; assert_eq!(ignore(over(10)), true);",
        "match Some(1) { Some(ignore) => { let _ = ignore; } None => {} } assert_eq!(ignore(over(10)), true);",
        "if let Some(ignore) = Some(1) { let _ = ignore; } assert_eq!(ignore(over(10)), true);",
        "for ignore in 0..2 { let _ = ignore; } assert_eq!(ignore(over(10)), true);",
        "let ignored = 1; assert_eq!(self::ignore(over(10)), x.ignore);",
        "assert_eq!(r#ignore(over(10)), true);",
    ] {
        assert!(!body_may_bind(&body(statements), "ignore"), "{statements}");
    }
}

/// #20329: a spawned task, a `join_all`, a stream constructor and
/// `now_or_never` hand back a container around the owner's value, so a
/// shape-only read of the result does not observe that value.
#[test]
fn a_shape_only_read_of_an_async_wrapper_is_masked() {
    for assertion in [
        "assert_eq!(tokio::spawn(over(10)).await.is_ok(), true);",
        "assert_eq!(tokio::task::spawn(over(10)).await.is_err(), false);",
        "assert_eq!(tokio::task::spawn_local(over(10)).await.is_ok(), true);",
        "assert_eq!(spawn(over(10)).is_finished(), false);",
        "assert_eq!(format!(\"{:?}\", tokio::spawn(over(10)).await.is_ok()), \"true\");",
        "assert_eq!(futures::future::join_all([over(10)]).await.len(), 1);",
        "assert_eq!(join_all(vec![over(10), over(9)]).await.is_empty(), false);",
        "assert_eq!(try_join_all([over(10)]).await.is_ok(), true);",
        "assert_eq!(futures::stream::iter([over(10).await]).count().await, 1);",
        "assert_eq!(stream::once(over(10)).count().await, 1);",
        "assert_eq!(tokio_stream::once(over(10)).collect::<Vec<_>>().await.len(), 1);",
        "assert_eq!(over(10).now_or_never().is_some(), true);",
        "assert_eq!(over(10).catch_unwind().await.is_ok(), true);",
        "assert_eq!(tokio_test::task::spawn(over(10)).poll().is_ready(), true);",
    ] {
        assert_eq!(flow("", assertion), OwnerValueFlow::Masked, "{assertion}");
    }
    // A handle bound first reads the same way.
    for (body, assertion) in [
        (
            "let h = tokio::spawn(over(10));\nassert_eq!(h.is_finished(), true);",
            "assert_eq!(h.is_finished(), true);",
        ),
        (
            "let r = tokio::spawn(over(10)).await;\nassert_eq!(r.is_ok(), true);",
            "assert_eq!(r.is_ok(), true);",
        ),
    ] {
        assert_eq!(flow(body, assertion), OwnerValueFlow::Masked, "{assertion}");
    }
}

/// #20329: the payload rules still credit an async wrapper whose output is
/// taken out or compared whole.
#[test]
fn an_async_wrapper_output_taken_out_or_compared_whole_reaches() {
    for assertion in [
        "assert_eq!(tokio::spawn(over(10)).await.unwrap(), true);",
        "assert_eq!(tokio::spawn(over(10)).await.expect(\"joined\"), true);",
        "assert!(matches!(tokio::spawn(over(10)).await, Ok(true)));",
        "assert_eq!(futures::future::join_all([over(10)]).await, [true]);",
        "assert_eq!(stream::once(over(10)).collect::<Vec<_>>().await, vec![true]);",
        "assert_eq!(over(10).now_or_never(), Some(true));",
        "assert_eq!(over(10).now_or_never().unwrap(), true);",
        "assert_eq!(tokio_test::task::spawn(over(10)).poll(), Poll::Ready(true));",
        // Not a named wrapper: the forwarding reading is unchanged.
        "assert_eq!(futures::executor::block_on(over(10)), true);",
        "assert_eq!(Box::pin(over(10)).await, true);",
        "assert_eq!(iter(over(10)).count(), 1);",
        "assert_eq!(over(10).now_or_never(1).is_some(), true);",
    ] {
        assert_eq!(flow("", assertion), OwnerValueFlow::Reaches, "{assertion}");
    }
}

/// #20189: an element of an immutable array the test binds once, selected by
/// its literal position, is read like the tuple element `(over(10), 1).1`.
#[test]
fn a_literal_index_of_a_bound_array_selects_its_element() {
    assert_eq!(
        flow(
            "let p = [over(10), true];\nassert_eq!(p[1], true);",
            "assert_eq!(p[1], true);"
        ),
        OwnerValueFlow::Masked
    );
    assert_eq!(
        flow(
            "let p = [over(10), true];\nassert_eq!(p[0], true);",
            "assert_eq!(p[0], true);"
        ),
        OwnerValueFlow::Reaches
    );
    // A `mut` array may be written later, a repeat array has one element
    // written many times, and a computed index may select any element: these
    // keep the general index reading.
    for (body, assertion) in [
        (
            "let mut p = [over(10), true];\np[1] = over(9);\nassert_eq!(p[1], true);",
            "assert_eq!(p[1], true);",
        ),
        (
            "let i = 1;\nlet p = [over(10), true];\nassert_eq!(p[i], true);",
            "assert_eq!(p[i], true);",
        ),
    ] {
        assert_ne!(flow(body, assertion), OwnerValueFlow::Masked, "{body}");
    }
    assert_eq!(
        one("assert_eq!([over(10); 2][1], true);"),
        OwnerValueFlow::Masked,
        "a repeat array keeps the general reading of an unfollowed element"
    );
}
