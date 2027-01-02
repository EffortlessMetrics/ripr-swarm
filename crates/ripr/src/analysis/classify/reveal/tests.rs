#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]
use super::*;

mod self_computed_cap;

/// RIPR-SPEC-0228 rule 2: the field collection is read after the owner
/// call on the same, unrebound binding; comments and strings never call.
#[test]
fn only_a_plain_pub_use_is_a_reexport() {
    let paths = flattened_pub_use_paths(
        "pub mod other;\npub use other::Counter;\nuse dep::Gauge;\npub(crate) use dep::Meter;\npub use a::{b, c as d};\n// pub use x::Y;\n",
    );
    let spelled: Vec<_> = paths
        .iter()
        .map(|item| (item.path.as_str(), item.alias.as_deref()))
        .collect();
    assert_eq!(
        spelled,
        [
            ("other::Counter", None),
            ("a::b", None),
            ("a::c", Some("d"))
        ]
    );
}

#[test]
fn binding_untouched_after_owner_call_refuses_writes_between_call_and_read() {
    // The body starts at file line 10; the read sits on line 14.
    let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
    let untouched =
        |lines: &str| binding_untouched_after_owner_call(&body(lines), 10, "order", "add", 14);
    for kept in [
        "    let mut order = Order::new();\n    order.add(4);\n\n    assert_eq!(order.log, vec![4]);",
        // Plain field reads in an assertion between are not writes.
        "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.total, 4);\n    assert_eq!(order.log, vec![4]);",
        "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.tags, vec![]);\n    assert_eq!(order.log, vec![4]);",
        // Statements that do not name the binding.
        "    let mut order = Order::new();\n    order.add(4);\n    let expected = vec![4];\n    assert_eq!(order.log, expected);",
        // The result consumed by `unwrap`, `expect` or `?`.
        "    let mut order = Order::new();\n    order.add(4).unwrap();\n    order.add(5).expect(\"added\")?;\n    assert_eq!(order.log, vec![4, 5]);",
        // Further bare owner calls in the window.
        "    let mut order = Order::new();\n    order.add(1);\n    order.add(4);\n    assert_eq!(order.log, vec![1, 4]);",
    ] {
        assert!(untouched(kept), "{kept}");
    }
    for refused in [
        "    order.add(4);\n    order.log.clear();\n    order.log.push(4);\n    assert_eq!(order.log, vec![4]);",
        // A snapshot between two calls, however it is spelled.
        "    order.add(4);\n    let before = order.log.clone();\n    order.add(4);\n    assert_eq!(order.log, before);",
        "    order.add(4);\n    let before = if true { order.log.clone() } else { vec![] };\n    order.add(4);\n    assert_eq!(order.log, before);",
        "    order.add(4);\n    before.extend_from_slice(&order.log);\n    order.add(4);\n    assert_eq!(order.log, before);",
        "    order.add(1);\n    order.log.clear();\n    order.add(4);\n    assert_eq!(order.log, vec![4]);",
        // A later owner call whose arguments copy the binding.
        "    let mut order = Order::new();\n    order.add(4);\n    order.add((snap = order.log.clone(), 4).1);\n    assert_eq!(order.log, [snap.clone(), snap].concat());",
        // A later owner call that is not a bare statement.
        "    let mut order = Order::new();\n    order.add(1);\n    order.add(4).clear();\n    assert_eq!(order.log, vec![]);",
        "    let mut order = Order::new();\n    order.add(4);\n    order.log = vec![4];\n    assert_eq!(order.log, vec![4]);",
        "    let mut order = Order::new();\n    order.add(4);\n    let log = &mut order.log;\n    assert_eq!(order.log, vec![4]);",
        "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.log.pop(), Some(4));\n    assert_eq!(order.log, vec![4]);",
        "    let mut order = Order::new();\n    order.add(4);\n    normalize(&mut order);\n    assert_eq!(order.log, vec![4]);",
        // No call before the read, or only one that may not run.
        "    let mut order = Order::new();\n\n\n    assert_eq!(order.log, vec![4]);",
        "    let mut order = Order::new();\n    if false { order.add(4); }\n\n    assert_eq!(order.log, vec![4]);",
        // A chained or bound call result may write without naming `order`.
        "    let mut order = Order::new();\n    order.add(4).clear();\n\n    assert_eq!(order.log, vec![]);",
        "    let mut order = Order::new();\n    order.add(4).unwrap().clear();\n\n    assert_eq!(order.log, vec![]);",
        "    let mut order = Order::new();\n    let o = order.add(4);\n    o.log.clear();\n    assert_eq!(order.log, vec![]);",
        // A write earlier on the read line.
        "    let mut order = Order::new();\n    order.add(4);\n\n    order.log.clear(); assert_eq!(order.log, vec![]);",
        // Assertions that write, or are not plain assertions.
        "    let mut order = Order::new();\n    order.add(4);\n    assert!({ order.log[0] = 1; true });\n    assert_eq!(order.log, vec![1]);",
        "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.log[0], 4);\n    assert_eq!(order.log, vec![4]);",
        "    order.add(4);\n    assert!(match order { Order { ref mut log, .. } => { log.clear(); true } });\n\n    assert_eq!(order.log, vec![]);",
        "    let mut order = Order::new();\n    order.add(4);\n    assert!(reset(&mut (order)));\n    assert_eq!(order.log, vec![]);",
        "    let mut order = Order::new();\n    order.add(4);\n    assert_reset!(order);\n    assert_eq!(order.log, vec![]);",
        "    let mut order = Order::new();\n    order.add(4);\n    assert!(reset![1, order, 2], \"m\");\n    assert_eq!(order.log, vec![]);",
        "    let mut order = Order::new();\n    order.add(4);\n    assert!(my::vec![1, order, 2].is_empty());\n    assert_eq!(order.log, vec![]);",
    ] {
        assert!(!untouched(refused), "{refused}");
    }
}

/// #7688 review: a value built through the owner on another receiver
/// may carry the changed value into the other side of the equality.
#[test]
fn owner_called_on_other_receiver_sees_every_other_owner_call() {
    let called = |lines: &str| {
        owner_called_on_other_receiver(&format!("fn case() {{\n{lines}\n}}"), "order", "add")
    };
    for kept in [
        "    order.add(1);\n    order.add(2);",
        "    order.add(1);\n    readd(3);\n    order.address();",
        "    order.add(1);\n    // other.add(2);\n    let s = \"x.add(1)\";",
    ] {
        assert!(!called(kept), "{kept}");
    }
    for refused in [
        "    other.add(1);\n    order.add(1);",
        "    let exp = { let mut o = Order::new(); o.add(4); o };\n    order.add(4);",
        "    Order::add(&mut exp, 4);\n    order.add(4);",
        "    let exp = Order::new().add(4).clone();\n    order.add(4);",
        "    let exp = self.order.add(4);\n    order.add(4);",
        "    let f = Order::add;\n    f(&mut exp, 4);\n    order.add(4);",
        "    exp. add(4);\n    order.add(4);",
        "    Order::new()\n        .add(4);\n    order.add(4);",
    ] {
        assert!(called(refused), "{refused}");
    }
}

/// RIPR-SPEC-0228 keyed reads: only an insert at the owner's top level
/// runs on every call.
#[test]
fn unconditional_owner_insert_field_only_at_the_top_level() {
    let owner = "pub fn put(&mut self, sku: &str, qty: u32) {\n    if qty > 100 {\n        self.m.insert(sku.to_string(), 100);\n    } else {\n        self.m.insert(sku.to_string(), qty);\n    }\n    self.m.insert(sku.to_string(), qty);\n    self.items.iter().for_each(|k| self.m.insert(k.clone(), 1));\n    // self.m.insert(sku.to_string(), 0);\n}";
    let runs = |line: usize| unconditional_owner_insert_field(owner, 20, line).is_some();
    assert_eq!(
        unconditional_owner_insert_field(owner, 20, 26).as_deref(),
        Some("m")
    );
    assert!(!runs(22));
    assert!(!runs(24));
    assert!(runs(26));
    assert!(!runs(27));
    assert!(!runs(28));
    assert!(!runs(19));
    assert!(!runs(99));
}

/// #8204: a count-only read cannot confirm a map insert the test may
/// already hold the key for; an empty start or another key still can.
#[test]
fn field_collection_count_read_refuses_a_preexisting_key() {
    let owner = OwnerCall::from_symbol("src/shelf.rs::impl Shelf::restock");
    let confirms = |body: &str, assertion_text: &str, line: usize| {
        let test = TestSummary {
            start_line: 1,
            ..test_with_body_assertions(
                "case",
                body,
                vec![OracleFact {
                    line,
                    ..oracle(
                        assertion_text,
                        OracleKind::ExactValue,
                        OracleStrength::Strong,
                    )
                }],
            )
        };
        field_collection_observer_confirms(
            "stock",
            true,
            false,
            Some(0),
            owner,
            &test,
            &test.assertions[0],
            &|_, _, _| false,
            &|_| Vec::new(),
        )
    };
    let seeded = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock.insert(\"A\".to_string(), 1);\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 1);\n}";
    assert!(!confirms(seeded, "assert_eq!(shelf.stock.len(), 1);", 5));
    let empty = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 1);\n}";
    assert!(confirms(empty, "assert_eq!(shelf.stock.len(), 1);", 4));
    let other_key = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock.insert(\"B\".to_string(), 1);\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 2);\n}";
    assert!(confirms(other_key, "assert_eq!(shelf.stock.len(), 2);", 5));
    // A whole-map read of the seeded map still observes the write.
    let whole = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock.insert(\"A\".to_string(), 1);\n    shelf.restock(\"A\", 2);\n    assert_eq!(&shelf.stock[\"A\"], &2);\n}";
    assert!(confirms(whole, "assert_eq!(&shelf.stock[\"A\"], &2);", 5));
    // #8204: an assignment seeding names the key in its own right-hand
    // side; a later statement or a value-side literal cannot demote.
    let assign_seeded = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock = BTreeMap::from([(\"A\", 1)]);\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 1);\n}";
    assert!(!confirms(
        assign_seeded,
        "assert_eq!(shelf.stock.len(), 1);",
        5
    ));
    let later_mention = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock = BTreeMap::new();\n    let label = \"A\";\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 1);\n}";
    assert!(confirms(
        later_mention,
        "assert_eq!(shelf.stock.len(), 1);",
        6
    ));
    let value_side = "fn case() {\n    let mut shelf = Shelf::new();\n    shelf.stock = BTreeMap::from([(\"B\", \"A\")]);\n    shelf.restock(\"A\", 2);\n    assert_eq!(shelf.stock.len(), 2);\n}";
    assert!(confirms(value_side, "assert_eq!(shelf.stock.len(), 2);", 5));
}

/// #6640 (spec0231-oracle-events-sent-len-eq): `send(&mut events, 7)`
/// followed by `assert_eq!(events.len(), 1)` pins the count, not the
/// pushed id — a `push(id + 1)` mutant passes it. The count read must
/// confirm only a deleted push, never the payload; payload reads and
/// wrong-receiver refusals are unchanged.
#[test]
fn direct_collection_count_read_confirms_only_call_deletion() {
    let confirms = |count_reads: bool, assertion_text: &str| {
        let test = test_with_body_assertions(
            "send_records_one_event",
            &format!(
                "fn send_records_one_event() {{\n    let mut events = Vec::new();\n    send(&mut events, 7);\n    {assertion_text}\n}}"
            ),
            vec![OracleFact {
                line: 4,
                ..oracle(
                    assertion_text,
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )
            }],
        );
        collection_observer_confirms(
            "events.push(0 + id)",
            &|_, _, _| true,
            count_reads,
            &test,
            &test.assertions[0],
        )
    };
    assert!(!confirms(false, "assert_eq!(events.len(), 1);"));
    assert!(!confirms(false, "assert!(events.is_empty());"));
    assert!(confirms(true, "assert_eq!(events.len(), 1);"));
    assert!(confirms(false, "assert_eq!(events, vec![7]);"));
    assert!(confirms(false, "assert_eq!(events[0], 7);"));
    assert!(confirms(false, "assert_eq!(events.contains(&7), true);"));
    assert!(!confirms(true, "assert_eq!(other.len(), 1);"));
    assert!(!confirms(false, "assert_eq!(other, vec![7]);"));
}
/// The mutation is observable only while the read still names the passed vector.
#[test]
fn direct_collection_read_tracks_replacements_in_source_order() {
    for (setup, trailing, preserved) in [
        ("let v = vec![11];", "", false),
        ("v = vec![11];", "", false),
        ("let (v, _) = (vec![11], ());", "", false),
        ("(v, _) = (vec![11], ());", "", false),
        ("[v] = [vec![11]];", "", false),
        ("let mut v = vec![11]; unrelated(&mut v);", "", false),
        ("let mut v = Vec::new(); add(&mut v, 11);", "", true),
        (
            "let mut v = vec![11]; unrelated::add(&mut v, 11);",
            "",
            false,
        ),
        ("let mut v = vec![11]; other.add(&mut v, 11);", "", false),
        ("let mut v = vec![11]; add(11, &mut v);", "", false),
        ("{ let v = vec![11]; drop(v); }", "", true),
        ("let label = \"let v = vec![11]\";", "", true),
        ("let mut out = [0; 2]; out[v.len()] = 1;", "", true),
        ("", "let v = vec![11];", true),
        ("let f = || {", "}; f();", true),
        ("let v = vec![11]; let f = || {", "}; f();", false),
        ("let f = |v: Vec<u32>| {", "}; f(vec![11]);", false),
        ("while let Some(v) = inputs.next() {", "}", false),
        ("for v in [vec![11]] {", "}", false),
        ("if let Some(v) = Some(vec![11]) {", "}", false),
    ] {
        let check = "assert_eq!(v, vec![11]);";
        let body = format!(
            "fn observes() {{\n    let mut v = Vec::new();\n    add(&mut v, 11);\n    {setup} {check} {trailing}\n}}"
        );
        let fact = OracleFact {
            line: 4,
            ..oracle(check, OracleKind::ExactValue, OracleStrength::Strong)
        };
        let test = test_with_body_assertions("observes", &body, vec![fact]);
        assert_eq!(
            collection_observer_confirms(
                "v.push(x)",
                &|test, fact, receiver| {
                    use ra_ap_syntax::AstNode;
                    super::super::propagation_witness::collection_argument::collection_binding_reaches_read(
                        test, fact, receiver, |call, position| {
                            position == 0 && call.expr().is_some_and(|expr| expr.syntax().text() == "add")
                        })
                },
                false,
                &test,
                &test.assertions[0]
            ),
            preserved,
            "{setup} / {trailing}"
        );
    }
}

/// #7976, RIPR-SPEC-0228 rule 3 for argument-free reads: a call on the
/// binding between the owner call and the read may rewrite the field,
/// and a `#[should_panic]` test passes when the values differ.
#[test]
fn field_collection_read_refuses_rewrites_and_should_panic() {
    let confirms = |attrs: Vec<String>, lines: &str, assertion_text: &str| {
        let body = format!("fn t() {{\n{lines}\n    {assertion_text}\n}}");
        let line = 2 + lines.lines().count();
        let test = TestSummary {
            start_line: 1,
            attrs: attrs.into(),
            ..test_with_body_assertions(
                "t",
                &body,
                vec![OracleFact {
                    line,
                    ..oracle(
                        assertion_text,
                        OracleKind::ExactValue,
                        OracleStrength::Strong,
                    )
                }],
            )
        };
        field_collection_observer_confirms(
            "log",
            false,
            true,
            None,
            OwnerCall::from_symbol("src/lib.rs::impl Ob::add"),
            &test,
            &test.assertions[0],
            &|_, getter, field| getter == "entries" && field == "log",
            &|_| Vec::new(),
        )
    };
    let read = "assert_eq!(o.entries(), &[4]);";
    let setup = "    let mut o = Ob::new();\n    o.add(4);";
    assert!(confirms(Vec::new(), setup, read));
    // Reads of the collection between the call and the assertion are fine.
    let peek = format!("{setup}\n    let n = o.entries().len();\n    let m = o.log.len();");
    assert!(confirms(Vec::new(), &peek, read));
    // #19658: a formatting or assertion macro argument, `.as_slice()` and a
    // literal index are reads too.
    for peek in [
        "let s = format!(\"{:?}\", o.log);",
        "println!(\"{} {:?}\", 1, o.log);",
        "let s = format!(\"{:?}\", o.log[0]);",
        "let v = o.log.as_slice();",
        "let f = o.log[0];",
        "assert_eq!(format!(\"{:?}\", o.log), format!(\"{:?}\", vec![4]));",
        "assert_eq!(o.log[0], 4);",
        "assert!(o.log[0] == 4);",
        "let s = format!(\"{:?}\", o);",
        "assert_eq!(format!(\"{:?}\", o), format!(\"{:?}\", Ob::new()));",
    ] {
        let lines = format!("{setup}\n    {peek}");
        assert!(confirms(Vec::new(), &lines, read), "{peek}");
    }
    for rewrite in [
        "let s = format!(\"{:?}\", consume(1, o.log));",
        "let v = vec![1, o.log];",
        "let r = &mut o.log[0]; *r = 4;",
        "o.log[0] -= 1;",
        "o.log[i] = 4;",
        "let ref mut first = o.log[0]; *first = 4;",
        "let (ref mut first) = o.log[0]; *first = 4;",
        "let s = format!(\"{:?}\", consume(1, o));",
        "let s = format!(\"{:?}\", o.reset_to(&[4]));",
    ] {
        let lines = format!("{setup}\n    {rewrite}");
        assert!(!confirms(Vec::new(), &lines, read), "{rewrite}");
    }
    for rewrite in [
        "o.reset_to(&[4]);",
        "o.log = vec![4];",
        "o.log.clear();",
        "o.log += 1;",
        "touch(&mut o);",
    ] {
        let lines = format!("{setup}\n    {rewrite}");
        assert!(!confirms(Vec::new(), &lines, read), "{rewrite}");
    }
    for rewrite in [
        "let v = &mut o.log; v.clear(); v.push(4);",
        "write!(o.log, \"x\").unwrap();",
        "(o.log).clear();",
        "(o.log)[0] = 4;",
        "let ref mut v = o.log; v.clear();",
        "o.log <<= 1;",
        "assert!(o.reset_to(&[4]).is_ok()); assert_eq!(1, 1);",
        "std::mem::take(&mut o.log);",
        "o.log[0] = 4;",
        "o.log[0] += 1;",
    ] {
        let lines = format!("{setup}\n    {rewrite}");
        assert!(!confirms(Vec::new(), &lines, read), "{rewrite}");
    }
    // Chained or bound owner results, a write earlier on the read line,
    // and a parenthesized `&mut` borrow (#8866 review).
    for lines in [
        "    let mut o = Ob::new();\n    o.add(4).clear_log();".to_string(),
        "    let mut o = Ob::new();\n    let r = o.add(4);\n    r.log.clear();".to_string(),
        format!("{setup}\n    let r = &mut (o.log); *r = vec![4];"),
    ] {
        assert!(!confirms(Vec::new(), &lines, read), "{lines}");
    }
    assert!(!confirms(
        Vec::new(),
        &format!("{setup}\n    o.reset_to(&[4]);"),
        "assert_eq!(o.entries(), &[4]);"
    ));
    let test = TestSummary {
        start_line: 1,
        ..test_with_body_assertions(
            "t",
            "fn t() {\n    let mut o = Ob::new();\n    o.add(4);\n    o.reset_to(&[4]); assert_eq!(o.entries(), &[4]);\n}",
            Vec::new(),
        )
    };
    assert!(!owner_call_reaches_read_unrewritten(
        &test,
        "o",
        "add",
        4,
        Some("entries"),
        "log",
        Some("Ob"),
    ));
    assert!(confirms(
        Vec::new(),
        "    let mut o = Ob::new();\n    o.add(4).unwrap();",
        read
    ));
    // An owner call on the assertion's own line is never accepted
    // (`owner_calls_before_read` needs an earlier line), so a rewrite
    // between them cannot be credited either (#8866 review).
    let on_line = |middle: &str| {
        let test = TestSummary {
            start_line: 1,
            ..test_with_body_assertions(
                "t",
                &format!(
                    "fn t() {{\n    let mut o = Ob::new(); o.add(4); {middle}assert_eq!(o.entries(), &[4]);\n}}"
                ),
                Vec::new(),
            )
        };
        owner_call_reaches_read_unrewritten(
            &test,
            "o",
            "add",
            2,
            Some("entries"),
            "log",
            Some("Ob"),
        )
    };
    assert!(!on_line(""));
    assert!(!on_line("o.reset_to(&[4]); "));
    // A second owner call after the rewrite is observed again.
    let again = format!("{setup}\n    o.reset_to(&[]);\n    o.add(4);");
    assert!(confirms(Vec::new(), &again, read));
    assert!(!confirms(vec!["#[should_panic]".to_string()], setup, read));
}

/// RIPR-SPEC-0228 keyed reads: a `#[should_panic]` test passes when the
/// compared values differ, so it never confirms a keyed read.
#[test]
fn keyed_field_read_refuses_should_panic_tests() {
    let assertion_text = "assert_eq!(inv.on_hand(\"A\"), 7);";
    let test = TestSummary {
        start_line: 1,
        ..test_with_body_assertions(
            "ships",
            "fn ships() {\n    let mut inv = Inventory::new(2);\n    inv.ship(\"A\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"A\"), 7);\n}",
            vec![OracleFact {
                line: 4,
                ..oracle(
                    assertion_text,
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )
            }],
        )
    };
    let admission = ReturnOracleAdmission {
        only_untouched_parts_read: &|_, _| false,
        recording_double_observed: &|_, _| false,
        assertion_has_known_implicit_observer: &|_, _| None,
        owner_return_pin_required: false,
        returned_closure_pin_required: false,
        owner_is_free_function: false,
        changed_line_reach: LineReach::Always,
        chain_entry_calless: &[],
        owner_return_pin: &|_, _| false,
        agreeing_tuple_token_withhold: &|_, _| false,
        tolerance_pins: &|_| Vec::new(),
        fixture_receiver_pin: &|_, _| false,
        wrapper_return_pin: &|_, _| false,
        reached_tail_pin: &|_, _| false,
        call_leaves_before_probe: &|_, _| false,
        assertion_admitted: &|_, _| true,
        sibling_exclusion_admitted: &|_, _| true,
        equality_twin: &|_, _| None,
        proximity_may_reach_owner: &|_| false,
        proximity_calls_owner_reaching: &|_| false,
        assertion_pins_other_function: &|_, _| false,
        assertion_reads_other_receiver_method: &|_, _| false,
        parse_result_unobserved: &|_, _| false,
        closed_constant_call: &|_, _, _| false,
        arm_float_change: None,
        owner_parameters: &[],
        arm_result_variants_shared: &[],
        owner_value_helper_ignores_argument: &|_, _| false,
        asserted_operand_collapses_change: &|_, _| false,
        asserted_operand_separates_change: &|_, _| false,
        expected_reaches_owner: &|_, _| false,
        equality_may_hold_on_both: &|_, _| false,
        expected_operand_value: &|_, _| None,
        effect_state_carried: &|_, _| EffectObservation::Possible,
        reach_only: &|_| false,
        setter_writes_field: &|_, _, _| false,
        getter_reads_field: &|_, _, _| false,
        callee_bodies: &|_| Vec::new(),
        collection_argument_observed: &|_, _| false,
        pushed_literal_observed: &|_, _| false,
        assigned_field_observed: &|_, _| false,
        written_field_missed: &|_, _| false,
        out_parameter_read: &|_, _| None,
        getter_reads_key: &|_, getter, field| {
            (getter == "on_hand" && field == "stock")
                .then(|| KeyedFallback::Literal("0".to_string()))
        },
        owner_argument_names: &[],
        owner_returns_value: true,
        record_field_line: None,
        owner_may_exit_before_probe: false,
        constructor_starts_empty: &|_, _, _| true,
        call_cannot_store: &|_, _, _, _| Some(EarlierWrite::Reads),
        captured_log_exact_membership_confirms: &|_, _| false,
        removed_exit_entered: &|_| false,
        self_copy_comparison_admitted: &|_, _| false,
    };
    let confirms = |test: &TestSummary| {
        keyed_field_read_confirms(
            "stock",
            0,
            OwnerCall::from_symbol("src/inv.rs::impl Inventory::ship"),
            test,
            &test.assertions[0],
            &admission,
        )
    };
    assert!(confirms(&test));
    let panicking = TestSummary {
        attrs: vec!["#[should_panic]".to_string()].into(),
        ..test.clone()
    };
    assert!(!confirms(&panicking));
}

/// RIPR-SPEC-0228 keyed reads: the owner call must pass the read key in
/// the insert key's argument position and must not end on an error path.
#[test]
fn owner_call_passes_key_matches_the_key_argument_position() {
    // The body starts at file line 10; the read is its last line.
    let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
    let check = |lines: &str, returns_value: bool, index: usize, key: &str| {
        owner_call_passes_key(
            &body(lines),
            10,
            10 + lines.lines().count(),
            &KeyedCall {
                binding: "inv",
                method: "ship",
                getter: "on_hand",
                expected: "7",
                impl_type: "Inventory",
                returns_value,
                index,
                key,
                path: "stock",
                // `Inventory::seeded(..)` stands for a constructor that
                // fills the map.
                starts_empty: &|impl_type, ctor, field| {
                    impl_type == "Inventory" && field == "stock" && ctor != "seeded"
                },
                // `inv.load_defaults()` stands for a method that stores
                // the expected value; `receive` adds to an entry and
                // `set` overwrites one.
                cannot_store: &|impl_type, method, field, expected| {
                    (impl_type == "Inventory"
                        && field == "stock"
                        && expected == "7"
                        && method != "load_defaults")
                        .then_some(match method {
                            "receive" => EarlierWrite::Accumulates,
                            "set" => EarlierWrite::Overwrites,
                            _ => EarlierWrite::Reads,
                        })
                },
            },
        )
    };
    let passes = |lines: &str, index: usize, key: &str| check(lines, true, index, key);
    let shipped = "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);";
    assert!(passes(shipped, 0, "\"BOLT-M8\""));
    // A `&` on either side is the same key.
    assert!(passes(shipped, 0, "&\"BOLT-M8\""));
    assert!(passes(
        "    let mut inv = Inventory::new(2);\n    let receipt = inv.ship(sku, 3).unwrap();\n    assert_eq!(inv.on_hand(&sku), 7);",
        0,
        "&sku"
    ));
    // A bound result named again before the read may be a `&mut Self`
    // that rewrites the entry.
    for compared in [
        "    assert_eq!(receipt, Receipt { remaining: 7 });\n",
        "    assert_eq!(Receipt { remaining: 7 }, receipt);\n",
    ] {
        assert!(
            passes(
                &format!(
                    "    let mut inv = Inventory::new(2);\n    let receipt = inv.ship(sku, 3).unwrap();\n{compared}    assert_eq!(inv.on_hand(&sku), 7);"
                ),
                0,
                "&sku"
            ),
            "{compared}"
        );
    }
    for reused in [
        "    let _ = receipt;\n",
        "    receipt.set(sku, 7);\n",
        "    assert_eq!(receipt.set(sku, 7), ());\n",
        "    assert!(touch(receipt));\n",
        "    assert_eq!(x, touch(1, receipt));\n",
        "    assert_reset!(receipt, 7);\n",
        "    assert_eq!(x, touch!(1, receipt));\n",
    ] {
        assert!(!passes(
            &format!(
                "    let mut inv = Inventory::new(2);\n    let receipt = inv.ship(sku, 3).unwrap();\n{reused}    assert_eq!(inv.on_hand(&sku), 7);"
            ),
            0,
            "&sku"
        ));
    }
    // `?` and `.expect(..)` run the owner to completion; so does a bare
    // call when the owner returns nothing.
    for consumed in [
        "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3)?;\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv = Inventory::new(2);\n    let mut r = inv.ship(\"BOLT-M8\", 3).expect(\"ships\");\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv: Inventory = Default::default();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv = Inventory::default();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
    ] {
        assert!(passes(consumed, 0, "\"BOLT-M8\""), "{consumed}");
    }
    let bare = "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3);\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);";
    assert!(check(bare, false, 0, "\"BOLT-M8\""));
    // A bare call to an owner that returns a value may have returned
    // `Err` before the insert.
    assert!(!check(bare, true, 0, "\"BOLT-M8\""));
    // Another key, another position, a key past the argument list.
    assert!(!passes(shipped, 0, "\"NUT-M8\""));
    assert!(!passes(shipped, 1, "\"BOLT-M8\""));
    assert!(!passes(shipped, 2, "\"BOLT-M8\""));
    for refused in [
        // The owner may have returned before the insert.
        "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 30).unwrap_err();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        "    let mut inv = Inventory::new(2);\n    let e = inv.ship(\"BOLT-M8\", 30).expect_err(\"refused\");\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        "    let mut inv = Inventory::new(2);\n    assert!(inv.ship(\"BOLT-M8\", 30).is_err());\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        // A result kept, discarded or projected without being consumed.
        "    let mut inv = Inventory::new(2);\n    let r = inv.ship(\"BOLT-M8\", 30);\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        "    let mut inv = Inventory::new(2);\n    let _ = inv.ship(\"BOLT-M8\", 30).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        "    let mut inv = Inventory::new(2);\n    let ok = inv.ship(\"BOLT-M8\", 30).is_ok();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        "    let mut inv = Inventory::new(2);\n    assert!(!inv.ship(\"BOLT-M8\", 30).is_ok());\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        "    let mut inv = Inventory::new(2);\n    let (a, b) = inv.ship(\"BOLT-M8\", 30).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        // A call that may never run, or no call before the read.
        "    let mut inv = Inventory::new(2);\n    if false { inv.ship(\"BOLT-M8\", 3).unwrap(); }\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);",
        "    let mut inv = Inventory::new(2);\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 10);\n    inv.ship(\"BOLT-M8\", 3).unwrap();",
        // A receiver not built as the owner type, or not declared here.
        "    let mut inv = Other::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv = inventory();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv: InventoryView = make();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv = InventoryView::new();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        // A struct literal or an unannotated `Default::default()` is not
        // a constructor verified to leave the map empty.
        "    let mut inv = Inventory { stock: BTreeMap::new() };\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv = Default::default();\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv = Inventory::new(2).with(\"BOLT-M8\", 7);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        // A second or nested declaration of the binding.
        "    let mut inv = Inventory::seeded(&[(\"BOLT-M8\", 7)]);\n    { let inv = Inventory::new(2); inv.len(); }\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv = Inventory::seeded(&[(\"BOLT-M8\", 7)]);\n    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    {\n    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);\n    }",
        // An early return before the read, after or before the call.
        "    let mut inv = Inventory::new(2);\n    if skip() { return; }\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    if skip() { return; }\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        // A write on the read's own line, before the assertion.
        "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    inv.set(\"BOLT-M8\", 7); assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
    ] {
        assert!(!passes(refused, 0, "\"BOLT-M8\""), "{refused}");
    }
    // A key variable must hold the same value at the call and the read.
    let keyed = |between: &str| {
        format!(
            "    let mut inv = Inventory::new(2);\n    let mut sku = \"A\";\n    inv.ship(sku, 3).unwrap();\n{between}    assert_eq!(inv.on_hand(sku), 7);"
        )
    };
    assert!(passes(&keyed(""), 0, "sku"));
    assert!(passes(&keyed("    let n = 1;\n"), 0, "sku"));
    for between in [
        "    sku = \"B\";\n",
        "    let sku = \"B\";\n",
        "    change(&mut sku);\n",
    ] {
        assert!(!passes(&keyed(between), 0, "sku"), "{between}");
    }
    // Rule 3: between the call and the read the binding may only be
    // read through the getter.
    let rewritten = |between: &str| {
        format!(
            "    let mut inv = Inventory::new(2);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n{between}    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);"
        )
    };
    assert!(passes(
        &rewritten("    let before = inv.on_hand(\"BOLT-M8\");\n"),
        0,
        "\"BOLT-M8\""
    ));
    assert!(passes(
        &rewritten("    let invoice = 3;\n"),
        0,
        "\"BOLT-M8\""
    ));
    // A second owner call is itself the accepted call before the read.
    assert!(passes(
        &rewritten("    inv.ship(\"BOLT-M8\", 1).unwrap();\n"),
        0,
        "\"BOLT-M8\""
    ));
    for between in [
        "    inv.set(\"BOLT-M8\", 7);\n",
        "    inv.stock.clear();\n",
        "    reset(&mut inv);\n",
    ] {
        assert!(!passes(&rewritten(between), 0, "\"BOLT-M8\""), "{between}");
    }
    // An earlier statement that already stores the expected value under
    // the key: the read passes whether or not the insert runs.
    let seeded = |before: &str| {
        format!(
            "    let mut inv = Inventory::new(2);\n{before}    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);"
        )
    };
    assert!(passes(
        &seeded("    inv.receive(\"BOLT-M8\", 10);\n"),
        0,
        "\"BOLT-M8\""
    ));
    assert!(passes(
        &seeded("    inv.set(\"NUT-M8\", 1).unwrap();\n    inv.set(\"BOLT-M8\", 10)?;\n"),
        0,
        "\"BOLT-M8\""
    ));
    assert!(passes(
        &seeded("    other.set(\"BOLT-M8\", 7);\n"),
        0,
        "\"BOLT-M8\""
    ));
    // Any earlier call on the binding that could store the expected
    // value: a literal equal to it under any spelling or suffix, a
    // computed or variable argument, a helper taking the binding, or
    // anything that is not a plain call statement.
    for before in [
        "    inv.set(\"BOLT-M8\", 7);\n",
        "    inv.receive(\"BOLT-M8\", 7).unwrap();\n",
        "    inv.receive(\"NUT-M8\", 7);\n",
        "    inv.set(\"BOLT-M8\", 7u32);\n",
        "    inv.set(\"BOLT-M8\", 7_u32);\n",
        "    inv.set(\"BOLT-M8\", 3 + 4);\n",
        "    let v = 7;\n    inv.set(\"BOLT-M8\", v);\n",
        "    seed(&mut inv);\n",
        "    inv.stock.insert(\"BOLT-M8\".into(), 7);\n",
        "    inv.set(\"BOLT-M8\", 10).set(\"BOLT-M8\", 7);\n",
        "    if ready { inv.set(\"BOLT-M8\", 10); }\n",
        "    inv.load_defaults();\n",
        // Two writes where one accumulates can sum to the expected value.
        "    inv.receive(\"BOLT-M8\", 3);\n    inv.receive(\"BOLT-M8\", 4);\n",
        "    inv.set(\"BOLT-M8\", 3);\n    inv.receive(\"BOLT-M8\", 4);\n",
    ] {
        assert!(!passes(&seeded(before), 0, "\"BOLT-M8\""), "{before}");
    }
    assert!(!passes(
        "    let mut inv = Inventory::seeded(&[(\"BOLT-M8\", 7)]);\n    inv.ship(\"BOLT-M8\", 3).unwrap();\n    assert_eq!(inv.on_hand(\"BOLT-M8\"), 7);",
        0,
        "\"BOLT-M8\""
    ));
    // A computed key is never matched by spelling alone.
    assert!(!passes(
        "    let mut inv = Inventory::new(2);\n    inv.ship(next(), 3).unwrap();\n    assert_eq!(inv.on_hand(next()), 7);",
        0,
        "next()"
    ));
}

#[test]
fn owner_call_precedes_read_in_crate_admits_only_the_own_crate_literal() {
    // #14407: the receiver of an integration test is built through the
    // owner's own library name. The body starts at file line 10; the read
    // sits on line 13.
    let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
    let precedes = |lines: &str, own_crate: Option<&str>| {
        owner_call_precedes_read_in_crate(
            &body(lines),
            10,
            "c",
            "reset",
            13,
            Some("Counter"),
            own_crate,
        )
    };
    let built = "    let mut c = probe::Counter { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);";
    assert!(precedes(built, Some("probe")));
    // Without the established crate name, or under another one, the
    // qualified literal names no known type.
    assert!(!precedes(built, None));
    assert!(!precedes(built, Some("other")));
    for refused in [
        // Another crate's or another type's literal.
        "    let mut c = other::Counter { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);",
        "    let mut c = probe::Gauge { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);",
        // The call is on another binding.
        "    let mut c = probe::Counter { n: 5 };\n    d.reset();\n    assert_eq!(c.n, 1);",
        // Rebound between the call and the read.
        "    let mut c = probe::Counter { n: 5 };\n    c.reset(); let c = probe::Counter { n: 1 };\n    assert_eq!(c.n, 1);",
        // The read comes before the call.
        "    let mut c = probe::Counter { n: 5 };\n    assert_eq!(c.n, 5);\n    c.reset();",
    ] {
        assert!(!precedes(refused, Some("probe")), "{refused}");
    }
    // The unqualified spelling keeps its existing authority either way.
    let plain = "    let mut c = Counter { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);";
    assert!(precedes(plain, None));
}

#[test]
fn owner_call_precedes_read_needs_an_earlier_call_on_the_same_binding() {
    // The body starts at file line 10; the read sits on line 13.
    let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
    let precedes =
        |lines: &str| owner_call_precedes_read(&body(lines), 10, "order", "add", 13, Some("Order"));
    assert!(precedes(
        "    let mut order = Order::new();\n    order.add(4);\n    assert_eq!(order.entries(), &[4]);"
    ));
    for refused in [
        // Read before the call.
        "    let mut order = Order::new();\n    assert_eq!(order.entries(), &[] as &[u32]);\n    order.add(4);",
        // Rebound between the call and the read.
        "    order.add(4);\n    let order = Order::new();\n    assert!(order.entries().is_empty());",
        "    order.add(4);\n    let mut order = Order::new();\n    assert!(order.entries().is_empty());",
        // A call in a comment or string, or on another binding.
        "    let mut order = Order::new();\n    // order.add(4);\n    assert_eq!(order.entries(), &[] as &[u32]);",
        "    let mut order = Order::new();\n    let s = \"order.add(4)\";\n    assert_eq!(order.entries(), &[] as &[u32]);",
        "    let mut order = Order::new();\n    my_order.add(4);\n    assert_eq!(order.entries(), &[] as &[u32]);",
        // Rebound by a plain assignment, or by a shadow on the call's line.
        "    order.add(4);\n    order = Order::new();\n    assert!(order.entries().is_empty());",
        "    order.add(4); let order = Order::new();\n\n    assert!(order.entries().is_empty());",
        // A call that may never run: in a closure, a branch or a loop.
        "    let later = || order.add(4);\n\n    assert!(order.entries().is_empty());",
        "    if false { order.add(4); }\n\n    assert!(order.entries().is_empty());",
        "    for _ in 0..0 {\n        order.add(4);\n    assert!(order.entries().is_empty());",
    ] {
        assert!(!precedes(refused), "{refused}");
    }
    // A comparison of the binding is not an assignment.
    assert!(precedes(
        "    let mut order = Order::new();\n    order.add(4);\n    let same = order == Order::new();\n    assert_eq!(order.entries(), &[4]);"
    ));
    // Rebinding another name between the call and the read is fine.
    assert!(precedes(
        "    let mut order = Order::new();\n    order.add(4);\n    let orders = Order::new();\n    assert_eq!(order.entries(), &[4]);"
    ));
}

/// #7683: a same-named method on another type must not stand in for the
/// owner's call when crediting a field-collection read.
#[test]
fn owner_call_precedes_read_refuses_a_homonym_method_on_another_type() {
    let body = |lines: &str| format!("fn case() {{\n{lines}\n}}");
    let precedes = |lines: &str, impl_type: &str| {
        owner_call_precedes_read(&body(lines), 10, "other", "add", 13, Some(impl_type))
    };
    assert!(precedes(
        "    let mut other = Inventory::new();\n    other.add(4);\n    assert_eq!(other.log, vec![4]);",
        "Inventory",
    ));
    for refused in [
        "    let mut other = OtherInventory::default();\n    other.add(4);\n    assert_eq!(other.log, vec![4]);",
        "    let mut other: OtherInventory = Default::default();\n    other.add(4);\n    assert_eq!(other.log, vec![4]);",
        "    // let other = Inventory::new();\n    let mut other = OtherInventory::default();\n    other.add(4);\n    assert_eq!(other.log, vec![4]);",
    ] {
        assert!(!precedes(refused, "Inventory"), "{refused}");
    }
    let confirms = |lines: &str| {
        let test = TestSummary {
            start_line: 10,
            ..test_with_body_assertions(
                "case",
                &body(lines),
                vec![OracleFact {
                    line: 13,
                    ..oracle(
                        "assert_eq!(other.log, vec![4]);",
                        OracleKind::ExactValue,
                        OracleStrength::Strong,
                    )
                }],
            )
        };
        field_collection_observer_confirms(
            "log",
            false,
            true,
            None,
            OwnerCall::from_symbol("src/lib.rs::impl Inventory::add"),
            &test,
            &test.assertions[0],
            &|_, _, _| true,
            &|_| Vec::new(),
        )
    };
    assert!(!confirms(
        "    let mut other = OtherInventory::default();\n    other.add(4);"
    ));
    assert!(confirms(
        "    let mut other = Inventory::new();\n    other.add(4);"
    ));
}
use std::path::PathBuf;

fn related(name: &str, line: usize, reason: Option<RelationReason>) -> RelatedTest {
    RelatedTest {
        name: name.to_string(),
        file: PathBuf::from("tests/lib.rs"),
        line,
        oracle: Some(format!("assert_eq!({name}, 1);")),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: reason,
        relation_confidence: reason.map(RelationReason::confidence),
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

fn smoke_row(name: &str, line: usize, text: &str) -> RelatedTest {
    RelatedTest {
        oracle: Some(text.to_string()),
        oracle_kind: OracleKind::SmokeOnly,
        oracle_strength: OracleStrength::Smoke,
        ..related(name, line, Some(RelationReason::DirectOwnerCall))
    }
}

#[test]
fn complete_proximity_scope_rejects_a_hidden_direct_or_refused_oracle() {
    let mut direct = related("snapshot", 1, Some(RelationReason::DirectOwnerCall));
    direct.oracle = None;
    direct.miss = Some(RelatedTestMiss::NoAssertion);
    let mut rows = vec![direct.clone()];
    rows.extend((0..12).map(|n| {
        related(
            &format!("sibling{n}"),
            n + 2,
            Some(RelationReason::SameTestFile),
        )
    }));
    assert!(super::only_proximity_oracles(&rows));
    for hidden in [
        related("hidden", 100, Some(RelationReason::DirectOwnerCall)),
        RelatedTest {
            name: "refused".to_string(),
            miss: Some(RelatedTestMiss::AssertionNotCredited),
            ..direct.clone()
        },
        related("unknown_relation", 101, None),
    ] {
        let mut control = rows.clone();
        control.push(hidden);
        assert!(!super::only_proximity_oracles(&control));
    }
}

fn oracle_texts(rows: &[RelatedTest]) -> Vec<(&str, &str)> {
    rows.iter()
        .map(|row| (row.name.as_str(), row.oracle.as_deref().unwrap_or("")))
        .collect()
}

/// #8386: `let v = f().unwrap(); assert_eq!(v, ..)` is one test; the
/// setup statement must not appear as a second, "smoke only" row.
#[test]
fn setup_unwrap_row_is_dropped_beside_the_same_tests_assertion() {
    let (finalized, total) = finalize_related_tests(
        vec![
            smoke_row("parses_small", 3, "parse(\"5\").unwrap();"),
            RelatedTest {
                oracle: Some("assert_eq!(v, 5);".to_string()),
                ..related("parses_small", 3, Some(RelationReason::DirectOwnerCall))
            },
            smoke_row("setup_expect", 9, "parse(\"5\").expect(\"parses\");"),
            RelatedTest {
                oracle: Some("assert!(v.is_ok());".to_string()),
                oracle_kind: OracleKind::SmokeOnly,
                oracle_strength: OracleStrength::Smoke,
                ..related("setup_expect", 9, Some(RelationReason::DirectOwnerCall))
            },
        ],
        None,
    );
    assert_eq!(
        oracle_texts(&finalized),
        vec![
            ("parses_small", "assert_eq!(v, 5);"),
            ("setup_expect", "assert!(v.is_ok());")
        ]
    );
    assert_eq!(total, 2);
}

/// #9122: a multi-line builder chain ending in `.unwrap()` is the same
/// setup statement as the one-line form, so it is dropped beside the
/// test's real `assert_eq!` rather than graded "smoke only".
#[test]
fn multiline_builder_chain_setup_row_is_dropped_beside_the_assertion() {
    let chain = "Dfa::builder()\n            .configure(true)\n            .build(\"a+\")\n            .unwrap();";
    let (finalized, total) = finalize_related_tests(
        vec![
            smoke_row("builder_test", 3, chain),
            RelatedTest {
                oracle: Some("assert_eq!(expected, dfa.try_search_fwd(&input));".to_string()),
                ..related("builder_test", 3, Some(RelationReason::DirectOwnerCall))
            },
        ],
        None,
    );
    assert_eq!(
        oracle_texts(&finalized),
        vec![(
            "builder_test",
            "assert_eq!(expected, dfa.try_search_fwd(&input));"
        )]
    );
    assert_eq!(total, 1);
}

/// Discriminating negatives for #9122: a multi-line chain stays a row when
/// it is the test's only oracle, when it does not end in unwrap/expect,
/// when a continuation line carries an assertion, or when the lines are
/// separate statements rather than one method chain.
#[test]
fn multiline_setup_row_stays_unless_it_is_a_bare_unwrap_chain_beside_an_assertion() {
    let real = |name: &str, line: usize| RelatedTest {
        oracle: Some("assert_eq!(v, 5);".to_string()),
        ..related(name, line, Some(RelationReason::DirectOwnerCall))
    };
    let rows = vec![
        smoke_row(
            "only_chain",
            3,
            "Dfa::builder()\n    .build(\"a\")\n    .unwrap();",
        ),
        smoke_row(
            "not_unwrap",
            10,
            "Dfa::builder()\n    .build(\"a\")\n    .len();",
        ),
        real("not_unwrap", 10),
        smoke_row(
            "asserting",
            20,
            "Dfa::builder()\n    .inspect(|d| assert!(d.ok()))\n    .unwrap();",
        ),
        real("asserting", 20),
        smoke_row("two_statements", 30, "setup();\n    build().unwrap();"),
        real("two_statements", 30),
    ];
    let (finalized, total) = finalize_related_tests(rows, None);
    assert_eq!(total, 7);
    let names: Vec<(&str, bool)> = finalized
        .iter()
        .map(|row| {
            (
                row.name.as_str(),
                row.oracle.as_deref() == Some("assert_eq!(v, 5);"),
            )
        })
        .collect();
    for name in ["only_chain", "not_unwrap", "asserting", "two_statements"] {
        let smoke_kept = finalized
            .iter()
            .any(|row| row.name == name && row.oracle.as_deref() != Some("assert_eq!(v, 5);"));
        assert!(smoke_kept, "{name} smoke row must stay: {names:?}");
    }
}

/// The drop is conditional: a test whose only oracle is the unwrap, a
/// same-named test elsewhere, a real smoke assertion and a chained call
/// all stay listed.
#[test]
fn setup_unwrap_row_stays_when_it_is_the_tests_only_oracle() {
    let (finalized, total) = finalize_related_tests(
        vec![
            smoke_row("only_unwrap", 3, "parse(\"5\").unwrap();"),
            smoke_row("other_test", 20, "parse(\"5\").unwrap();"),
            RelatedTest {
                file: PathBuf::from("tests/other.rs"),
                oracle: Some("assert_eq!(v, 5);".to_string()),
                ..related("other_test", 20, Some(RelationReason::DirectOwnerCall))
            },
            smoke_row("chained", 30, "parse(\"5\").unwrap().len();"),
            smoke_row(
                "chained",
                30,
                "parse(\"5\").expect(\"a\").expect(\"b\").len();",
            ),
            smoke_row("real_smoke", 40, "assert!(parse(\"5\").is_ok());"),
            smoke_row("real_smoke", 40, "parse(\"5\").unwrap();"),
        ],
        None,
    );
    assert_eq!(total, 6);
    let mut got: Vec<(String, String, String)> = finalized
        .iter()
        .map(|row| {
            (
                row.name.clone(),
                row.file.display().to_string(),
                row.oracle.clone().unwrap_or_default(),
            )
        })
        .collect();
    got.sort();
    let row = |n: &str, f: &str, o: &str| (n.to_string(), f.to_string(), o.to_string());
    let mut want = vec![
        row("only_unwrap", "tests/lib.rs", "parse(\"5\").unwrap();"),
        row("other_test", "tests/lib.rs", "parse(\"5\").unwrap();"),
        row("other_test", "tests/other.rs", "assert_eq!(v, 5);"),
        row("chained", "tests/lib.rs", "parse(\"5\").unwrap().len();"),
        row(
            "chained",
            "tests/lib.rs",
            "parse(\"5\").expect(\"a\").expect(\"b\").len();",
        ),
        row(
            "real_smoke",
            "tests/lib.rs",
            "assert!(parse(\"5\").is_ok());",
        ),
    ];
    want.sort();
    assert_eq!(got, want);
}

/// Renderers show the first related test as the primary one, so the
/// finalized order must lead with the strongest relation rather than
/// the alphabetically first name.
#[test]
fn finalized_related_tests_lead_with_the_strongest_relation() {
    let (finalized, _) = finalize_related_tests(
        vec![
            related(
                "a_same_file_neighbor",
                3,
                Some(RelationReason::SameTestFile),
            ),
            related("b_unknown_origin", 5, None),
            related(
                "c_direct_owner_call",
                9,
                Some(RelationReason::DirectOwnerCall),
            ),
            related(
                "c_direct_owner_call",
                9,
                Some(RelationReason::DirectOwnerCall),
            ),
            related(
                "d_direct_owner_call",
                1,
                Some(RelationReason::DirectOwnerCall),
            ),
        ],
        None,
    );
    let names: Vec<&str> = finalized.iter().map(|test| test.name.as_str()).collect();
    let ranks: Vec<u8> = finalized.iter().map(related_test_rank).collect();
    let mut descending = ranks.clone();
    descending.sort_by(|a, b| b.cmp(a));
    assert_eq!(ranks, descending, "ranks must not increase: {names:?}");
    assert_eq!(names.first(), Some(&"c_direct_owner_call"));
    assert_eq!(names.last(), Some(&"b_unknown_origin"));
    assert_eq!(names.len(), 4, "duplicate entries still dedup: {names:?}");
}

/// #8387: a test the diff adds or changes leads its confidence tier and
/// survives the render cap, but is never lifted above a higher tier.
#[test]
fn finalized_related_tests_lead_with_diff_touched_tests_within_a_tier() {
    let mut input: Vec<_> = (0..10)
        .map(|index| {
            related(
                &format!("case_{index:02}"),
                10 + index,
                Some(RelationReason::WeakTokenSubstring),
            )
        })
        .collect();
    input.push(related(
        "strong_direct_call",
        1,
        Some(RelationReason::DirectOwnerCall),
    ));
    let files = [crate::analysis::diff::ChangedFile {
        path: input[9].file.clone(),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 19,
            text: String::new(),
            new_side_line: 19,
        }],
        removed_lines: Vec::new(),
    }];
    let tests = [TestSummary {
        name: "case_09".to_string(),
        file: input[9].file.clone(),
        start_line: 19,
        end_line: 25,
        body: Default::default(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }];
    let touched = crate::analysis::classify::DiffTouchedTests::from_changed_files(&files, &tests);
    assert!(
        touched.touches(&input[9].file, 19),
        "setup: case_09 touched"
    );

    let (plain, _) = finalize_related_tests(input.clone(), None);
    assert!(
        plain.iter().all(|test| test.name != "case_09"),
        "setup: without the diff signal the cap drops case_09: {plain:?}"
    );

    let (ranked, total) = finalize_related_tests(input, Some(&touched));
    let names: Vec<&str> = ranked.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(total, 11);
    assert_eq!(names[0], "strong_direct_call", "a higher tier still leads");
    assert_eq!(names[1], "case_09", "the touched test leads its tier");
}

/// #8387 (serde_json `d8bbd39`): when every related test is linked only by
/// file, module or name, the test the diff adds leads the whole list, ahead
/// of same-file doctests in a higher link tier. Its confidence is unchanged.
#[test]
fn diff_touched_test_leads_a_list_with_no_established_relation() {
    let mut input: Vec<_> = (0..3)
        .map(|index| {
            related(
                &format!("doc_{index:02}"),
                10 + index,
                Some(RelationReason::SameTestFile),
            )
        })
        .collect();
    input.push(related(
        "added_for_this_change",
        40,
        Some(RelationReason::WeakTokenSubstring),
    ));
    input.push(related(
        "unrelated_token",
        50,
        Some(RelationReason::WeakTokenSubstring),
    ));
    let added_file = input[3].file.clone();
    let files = [crate::analysis::diff::ChangedFile {
        path: added_file.clone(),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 41,
            text: String::new(),
            new_side_line: 41,
        }],
        removed_lines: Vec::new(),
    }];
    let tests = [TestSummary {
        name: "added_for_this_change".to_string(),
        file: added_file.clone(),
        start_line: 40,
        end_line: 45,
        body: Default::default(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }];
    let touched = crate::analysis::classify::DiffTouchedTests::from_changed_files(&files, &tests);
    assert!(
        touched.touches(&added_file, 40),
        "setup: added test touched"
    );
    assert!(
        related_test_rank(&input[0]) > related_test_rank(&input[3]),
        "setup: the doctest rows sit in a higher link tier"
    );

    let (plain, _) = finalize_related_tests(input.clone(), None);
    assert_eq!(
        plain[0].name, "doc_00",
        "without the diff signal: {plain:?}"
    );

    let (ranked, total) = finalize_related_tests(input.clone(), Some(&touched));
    let names: Vec<&str> = ranked.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(total, 5);
    assert_eq!(names[0], "added_for_this_change", "{names:?}");
    assert_eq!(&names[1..4], ["doc_00", "doc_01", "doc_02"], "{names:?}");
    assert_eq!(
        ranked[0].relation_confidence, input[3].relation_confidence,
        "ranking only: confidence unchanged"
    );

    // Any established relation keeps today's tiered order.
    let mut with_reach = input;
    with_reach.push(related(
        "calls_owner",
        60,
        Some(RelationReason::DirectOwnerCall),
    ));
    let (tiered, _) = finalize_related_tests(with_reach, Some(&touched));
    let tiered: Vec<&str> = tiered.iter().map(|test| test.name.as_str()).collect();
    let added = tiered
        .iter()
        .position(|name| *name == "added_for_this_change");
    let doc = tiered.iter().position(|name| *name == "doc_00");
    assert!(added > doc, "a reach-bearing list is unchanged: {tiered:?}");
}

fn nine_file_location_rows_and_one_demoted_row() -> Vec<RelatedTest> {
    let mut input: Vec<_> = (0..9)
        .map(|index| RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                &format!("doc_{index:02}"),
                10 + index,
                Some(RelationReason::SameTestFile),
            )
        })
        .collect();
    input.push(RelatedTest {
        miss: Some(RelatedTestMiss::NoCallPath),
        miss_support: None,
        ..related(
            "truncate_to_zero",
            40,
            Some(RelationReason::WeakTokenSubstring),
        )
    });
    input
}

fn owner_call_rows(lines: &[usize]) -> std::collections::BTreeSet<OwnerCallKey> {
    lines
        .iter()
        .map(|line| {
            (
                PathBuf::from("tests/lib.rs"),
                *line,
                "truncate_to_zero".to_string(),
            )
        })
        .collect()
}

/// #9175: a demoted row whose test calls the owner replaces a trailing
/// file-location-only row in the capped window, keeps its disclosure, and
/// never becomes the primary (first) row.
#[test]
fn owner_calling_demoted_row_is_retained_over_file_location_rows_but_never_first() {
    let input = nine_file_location_rows_and_one_demoted_row();
    let (plain, _) = finalize_related_tests(input.clone(), None);
    assert!(
        plain.iter().all(|test| test.name != "truncate_to_zero"),
        "setup: without the owner-call signal the cap drops the demoted row: {plain:?}"
    );

    let calls = owner_call_rows(&[40]);
    let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!(total, 10);
    assert_eq!(kept.len(), RELATED_TESTS_RENDER_CAP);
    assert_eq!(kept[0], plain[0], "the primary row is unchanged");
    assert_eq!(kept[1].name, "truncate_to_zero");
    assert_eq!(
        kept[1].relation_reason,
        Some(RelationReason::WeakTokenSubstring)
    );
    assert_eq!(kept[1].relation_confidence, Some(RelationConfidence::Low));
    assert_eq!(kept[1].miss, Some(RelatedTestMiss::NoCallPath));
    assert_eq!(&kept[2..], &plain[1..plain.len() - 1], "no other row moves");
}

/// #9175 negative and order pin: an unsignalled demoted row stays
/// dropped; with the signal, higher tiers and other medium relations
/// (here `AssertionTargetAffinity`) keep their positions, the lifted row
/// goes after the last of them and before the remaining file-location
/// rows, and only the trailing file-location row is displaced.
#[test]
fn owner_call_signal_keeps_other_relations_in_place() {
    let mut input = nine_file_location_rows_and_one_demoted_row();
    input.push(related("direct", 1, Some(RelationReason::DirectOwnerCall)));
    input.push(related(
        "affinity",
        2,
        Some(RelationReason::AssertionTargetAffinity),
    ));
    let (plain, _) = finalize_related_tests(input.clone(), None);
    let calls = owner_call_rows(&[99]);
    let (ranked, _) = finalize_related_tests_with_owner_calls(input.clone(), None, &calls);
    assert_eq!(ranked, plain, "an unsignalled demoted row changes nothing");

    let calls = owner_call_rows(&[40]);
    let (ranked, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
    let names: Vec<&str> = ranked.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(total, 12);
    assert_eq!(
        names,
        [
            "direct",
            "affinity",
            "truncate_to_zero",
            "doc_00",
            "doc_01",
            "doc_02",
            "doc_03",
            "doc_04"
        ]
    );
}

/// #9175 order pin: with a medium non-location row at the window tail the
/// last location-only row is displaced, the tail row shifts up, and the
/// lifted row lands ahead of every surviving location-only row (not
/// behind the tail row). Row 0 is unchanged.
#[test]
fn owner_call_signal_shifts_a_tail_medium_row_up_one_place() {
    let mut input: Vec<_> = (0..6)
        .map(|index| RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                &format!("doc_{index:02}"),
                10 + index,
                Some(RelationReason::SameTestFile),
            )
        })
        .collect();
    input.push(related("direct", 1, Some(RelationReason::DirectOwnerCall)));
    input.push(related(
        "zzz_affinity",
        2,
        Some(RelationReason::AssertionTargetAffinity),
    ));
    input.push(RelatedTest {
        miss: Some(RelatedTestMiss::NoCallPath),
        miss_support: None,
        ..related(
            "truncate_to_zero",
            40,
            Some(RelationReason::WeakTokenSubstring),
        )
    });
    let names = |rows: &[RelatedTest]| -> Vec<String> {
        rows.iter().map(|test| test.name.clone()).collect()
    };
    let (plain, _) = finalize_related_tests(input.clone(), None);
    assert_eq!(
        names(&plain),
        [
            "direct",
            "doc_00",
            "doc_01",
            "doc_02",
            "doc_03",
            "doc_04",
            "doc_05",
            "zzz_affinity"
        ]
    );
    let calls = owner_call_rows(&[40]);
    let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!(total, 9);
    assert_eq!(
        names(&kept),
        [
            "direct",
            "truncate_to_zero",
            "doc_00",
            "doc_01",
            "doc_02",
            "doc_03",
            "doc_04",
            "zzz_affinity"
        ]
    );
}

/// #9175: rows are keyed by file, start line and name, so an unsignalled
/// demoted test sharing a start line with a signalled one is not lifted.
#[test]
fn owner_call_signal_does_not_lift_a_sibling_sharing_a_start_line() {
    let mut input = nine_file_location_rows_and_one_demoted_row();
    input.push(RelatedTest {
        miss: Some(RelatedTestMiss::NoCallPath),
        miss_support: None,
        ..related(
            "sibling_same_line",
            40,
            Some(RelationReason::WeakTokenSubstring),
        )
    });
    let calls = owner_call_rows(&[40]);
    let (kept, _) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert!(kept.iter().any(|test| test.name == "truncate_to_zero"));
    assert!(kept.iter().all(|test| test.name != "sibling_same_line"));
}

/// #9175 regression: extra assertions of one absent demoted test must
/// not evict distinct tests; the test is retained once.
#[test]
fn owner_call_signal_admits_one_row_per_absent_test() {
    let mut input = nine_file_location_rows_and_one_demoted_row();
    for index in 0..8 {
        input.push(RelatedTest {
            oracle: Some(format!("assert_eq!(extra_{index}, 1);")),
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                "truncate_to_zero",
                40,
                Some(RelationReason::WeakTokenSubstring),
            )
        });
    }
    let calls = owner_call_rows(&[40]);
    let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!(total, 18);
    assert_eq!(kept.len(), RELATED_TESTS_RENDER_CAP);
    assert_eq!(
        kept.iter()
            .filter(|test| test.name == "truncate_to_zero")
            .count(),
        1
    );
    assert_ne!(kept[0].name, "truncate_to_zero");
    assert_eq!(
        kept.iter()
            .filter(|test| test.name.starts_with("doc_"))
            .count(),
        7
    );
}

/// #9175 regression: a demoted test already in the window behind
/// location-only rows moves up without gaining rows or evicting others.
#[test]
fn owner_call_signal_repositions_a_test_already_in_the_window_without_extra_rows() {
    let mut input: Vec<_> = (0..7)
        .map(|index| RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                &format!("doc_{index:02}"),
                10 + index,
                Some(RelationReason::SameTestFile),
            )
        })
        .collect();
    for oracle in [
        "assert_eq!(a, 1);",
        "assert_eq!(b, 2);",
        "assert_eq!(c, 3);",
    ] {
        input.push(RelatedTest {
            oracle: Some(oracle.to_string()),
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                "truncate_to_zero",
                40,
                Some(RelationReason::WeakTokenSubstring),
            )
        });
    }
    let (plain, plain_total) = finalize_related_tests(input.clone(), None);
    let plain_index = plain
        .iter()
        .position(|test| test.name == "truncate_to_zero");
    assert_eq!(
        plain_index,
        Some(7),
        "setup: the demoted test is already in the window, behind seven location-only rows"
    );
    let calls = owner_call_rows(&[40]);
    let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!((kept.len(), total), (plain.len(), plain_total));
    assert_eq!(kept[0], plain[0], "row 0 is unchanged");
    assert_eq!(kept[1].name, "truncate_to_zero", "moved ahead of the docs");
    let mut kept_rows = kept.clone();
    let mut plain_rows = plain;
    kept_rows.sort_by(|a, b| (&a.name, &a.oracle).cmp(&(&b.name, &b.oracle)));
    plain_rows.sort_by(|a, b| (&a.name, &a.oracle).cmp(&(&b.name, &b.oracle)));
    assert_eq!(kept_rows, plain_rows, "no row added, evicted or changed");
}

/// #9175 regression: several distinct signalled tests already in the
/// window behind location-only rows (one at the last index) move up
/// together, in their original relative order, without panicking or
/// changing the multiset of rows.
#[test]
fn owner_call_signal_repositions_several_windowed_tests_in_order() {
    let mut input: Vec<_> = (0..6)
        .map(|index| RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                &format!("doc_{index:02}"),
                10 + index,
                Some(RelationReason::SameTestFile),
            )
        })
        .collect();
    for (name, line) in [("demoted_a", 40), ("demoted_b", 41)] {
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(name, line, Some(RelationReason::WeakTokenSubstring))
        });
    }
    for (name, line) in [("zz_extra_a", 90), ("zz_extra_b", 91)] {
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(name, line, Some(RelationReason::WeakTokenSubstring))
        });
    }
    let (plain, plain_total) = finalize_related_tests(input.clone(), None);
    let names = |rows: &[RelatedTest]| -> Vec<String> {
        rows.iter().map(|test| test.name.clone()).collect()
    };
    assert_eq!(
        names(&plain),
        [
            "doc_00",
            "doc_01",
            "doc_02",
            "doc_03",
            "doc_04",
            "doc_05",
            "demoted_a",
            "demoted_b"
        ],
        "setup: both signalled tests sit behind the location rows, one at the last index"
    );
    let calls: std::collections::BTreeSet<OwnerCallKey> = [
        (PathBuf::from("tests/lib.rs"), 40, "demoted_a".to_string()),
        (PathBuf::from("tests/lib.rs"), 41, "demoted_b".to_string()),
    ]
    .into_iter()
    .collect();
    let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!((kept.len(), total), (plain.len(), plain_total));
    assert_eq!(
        names(&kept),
        [
            "doc_00",
            "demoted_a",
            "demoted_b",
            "doc_01",
            "doc_02",
            "doc_03",
            "doc_04",
            "doc_05"
        ]
    );
    let mut kept_rows = kept;
    let mut plain_rows = plain;
    kept_rows.sort_by(|a, b| a.name.cmp(&b.name));
    plain_rows.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(kept_rows, plain_rows, "no row added, evicted or changed");
}

/// #9175 regression: non-adjacent signalled tests (an unsignalled demoted
/// row between them) move up without moving the unsignalled row.
#[test]
fn owner_call_signal_repositions_non_adjacent_windowed_tests() {
    let mut input: Vec<_> = (0..5)
        .map(|index| RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                &format!("doc_{index:02}"),
                10 + index,
                Some(RelationReason::SameTestFile),
            )
        })
        .collect();
    for (name, line) in [
        ("demoted_a", 40),
        ("demoted_b_plain", 41),
        ("demoted_c", 42),
    ] {
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(name, line, Some(RelationReason::WeakTokenSubstring))
        });
    }
    for (name, line) in [("zz_extra_a", 90), ("zz_extra_b", 91)] {
        input.push(RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(name, line, Some(RelationReason::WeakTokenSubstring))
        });
    }
    let (plain, plain_total) = finalize_related_tests(input.clone(), None);
    let calls: std::collections::BTreeSet<OwnerCallKey> = [
        (PathBuf::from("tests/lib.rs"), 40, "demoted_a".to_string()),
        (PathBuf::from("tests/lib.rs"), 42, "demoted_c".to_string()),
    ]
    .into_iter()
    .collect();
    let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!((kept.len(), total), (plain.len(), plain_total));
    let names: Vec<&str> = kept.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "doc_00",
            "demoted_a",
            "demoted_c",
            "doc_01",
            "doc_02",
            "doc_03",
            "doc_04",
            "demoted_b_plain"
        ]
    );
}

/// #9175 control: distinct signalled tests that tie are each retained,
/// one row apiece, up to the number of displaceable rows.
#[test]
fn owner_call_signal_retains_distinct_tied_tests() {
    let mut input = nine_file_location_rows_and_one_demoted_row();
    input.push(RelatedTest {
        miss: Some(RelatedTestMiss::NoCallPath),
        miss_support: None,
        ..related(
            "second_demoted",
            41,
            Some(RelationReason::WeakTokenSubstring),
        )
    });
    let calls: std::collections::BTreeSet<OwnerCallKey> = [
        (
            PathBuf::from("tests/lib.rs"),
            40,
            "truncate_to_zero".to_string(),
        ),
        (
            PathBuf::from("tests/lib.rs"),
            41,
            "second_demoted".to_string(),
        ),
    ]
    .into_iter()
    .collect();
    let (kept, total) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!(total, 11);
    assert_eq!(kept.len(), RELATED_TESTS_RENDER_CAP);
    assert_ne!(kept[0].name, "truncate_to_zero");
    for name in ["truncate_to_zero", "second_demoted"] {
        assert_eq!(kept.iter().filter(|test| test.name == name).count(), 1);
    }
}

/// #9175 control: an unmatched demoted row (`assertion_not_observing`)
/// is packed only into free slots, so the signal never retains it.
#[test]
fn owner_call_signal_never_retains_an_unmatched_row() {
    let mut input: Vec<_> = (0..9)
        .map(|index| RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                &format!("doc_{index:02}"),
                10 + index,
                Some(RelationReason::SameTestFile),
            )
        })
        .collect();
    input.push(RelatedTest {
        oracle: None,
        miss: Some(RelatedTestMiss::AssertionNotObserving),
        miss_support: None,
        role: RelatedTestRole::ExaminedOnly,
        ..related(
            "truncate_to_zero",
            40,
            Some(RelationReason::WeakTokenSubstring),
        )
    });
    let (plain, _) = finalize_related_tests(input.clone(), None);
    let calls = owner_call_rows(&[40]);
    let (kept, _) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!(kept, plain);
    assert!(kept.iter().all(|test| test.name != "truncate_to_zero"));
}

/// #9175 negative: with no file-location row to displace, nothing moves.
#[test]
fn owner_call_signal_displaces_nothing_without_file_location_rows() {
    let mut input: Vec<_> = (0..9)
        .map(|index| {
            related(
                &format!("direct_{index}"),
                index + 1,
                Some(RelationReason::DirectOwnerCall),
            )
        })
        .collect();
    input.push(RelatedTest {
        miss: Some(RelatedTestMiss::NoCallPath),
        miss_support: None,
        ..related(
            "truncate_to_zero",
            40,
            Some(RelationReason::WeakTokenSubstring),
        )
    });
    let (plain, _) = finalize_related_tests(input.clone(), None);
    let calls = owner_call_rows(&[40]);
    let (kept, _) = finalize_related_tests_with_owner_calls(input, None, &calls);
    assert_eq!(kept, plain);
}

/// #9175: only a captured call to the owner's bare name on a demoted
/// relation raises the signal.
#[test]
fn owner_call_signal_needs_a_captured_owner_call_on_a_demoted_relation() {
    let call = |name: &str| crate::analysis::rust_index::CallFact {
        line: 1,
        name: name.to_string(),
        text: format!("x.{name}(0)").into(),
    };
    let test = |name: &str, line: usize, calls: Vec<_>| TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/lib.rs"),
        start_line: line,
        end_line: line + 3,
        body: Default::default(),
        calls: calls.into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let calling = test("calls_owner", 1, vec![call("truncate")]);
    let other_call = test("calls_other", 5, vec![call("clear")]);
    let direct = test("direct", 9, vec![call("truncate")]);
    let mut probe = probe(ProbeFamily::Predicate, "len == 0");
    probe.owner = Some(SymbolId("src/bytes.rs::impl Bytes::truncate".to_string()));
    let related_tests = [
        (&calling, RelationReason::WeakTokenSubstring),
        (&other_call, RelationReason::WeakTokenSubstring),
        (&direct, RelationReason::DirectOwnerCall),
    ];
    assert_eq!(
        owner_call_demoted_rows(&probe, &related_tests),
        std::collections::BTreeSet::from([(
            PathBuf::from("tests/lib.rs"),
            1,
            "calls_owner".to_string()
        )])
    );
    probe.owner = None;
    assert!(owner_call_demoted_rows(&probe, &related_tests).is_empty());
}

/// #15026: a row is near the owner when its test calls the owner or a
/// name the caller walk says reaches it; a test calling neither is not.
#[test]
fn near_owner_rows_name_tests_that_call_the_owner_or_its_caller() {
    let call = |name: &str| crate::analysis::rust_index::CallFact {
        line: 1,
        name: name.to_string(),
        text: format!("{name}(\"\", \"\")").into(),
    };
    let test = |name: &str, line: usize, calls: Vec<_>| TestSummary {
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: line,
        end_line: line + 3,
        body: Default::default(),
        calls: calls.into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let wrapper = test("jaro_both_empty", 10, vec![call("jaro")]);
    let direct = test("generic_jaro_diff", 20, vec![call("generic_jaro")]);
    let unrelated = test("bigrams_iterator", 30, vec![call("bigrams")]);
    let mut probe = probe(ProbeFamily::Predicate, "min_bound < j");
    probe.owner = Some(SymbolId("src/lib.rs::generic_jaro".to_string()));
    let related_tests = [
        (&wrapper, RelationReason::SameTestFile),
        (&direct, RelationReason::DirectOwnerCall),
        (&unrelated, RelationReason::SameTestFile),
    ];
    let calls_jaro = |test: &TestSummary| test.calls.iter().any(|call| call.name == "jaro");
    let key = |name: &str, line: usize| (PathBuf::from("src/lib.rs"), line, name.to_string());
    assert_eq!(
        near_owner_rows(&probe, &related_tests, &calls_jaro),
        std::collections::BTreeSet::from([
            key("jaro_both_empty", 10),
            key("generic_jaro_diff", 20)
        ])
    );
    assert_eq!(
        near_owner_rows(&probe, &related_tests, &|_| false),
        std::collections::BTreeSet::from([key("generic_jaro_diff", 20)]),
        "without a reaching caller only the direct call is near"
    );
}

/// #15026: within one tier, a row near the owner fills the window ahead
/// of name order, while a higher tier still leads and the total stays.
#[test]
fn finalized_related_tests_lead_with_rows_near_the_owner_within_a_tier() {
    let mut input: Vec<_> = (0..10)
        .map(|index| RelatedTest {
            miss: Some(RelatedTestMiss::NoCallPath),
            miss_support: None,
            ..related(
                &format!("case_{index:02}"),
                10 + index,
                Some(RelationReason::SameTestFile),
            )
        })
        .collect();
    input.push(related(
        "strong_direct_call",
        1,
        Some(RelationReason::DirectOwnerCall),
    ));
    let near_key = (input[9].file.clone(), input[9].line, input[9].name.clone());

    let (plain, _) = finalize_related_tests(input.clone(), None);
    assert!(
        plain.iter().all(|test| test.name != "case_09"),
        "setup: in name order the cap drops case_09: {plain:?}"
    );

    let (ranked, total, _) = finalize_related_tests_with_direct_rows(
        input,
        None,
        &std::collections::BTreeSet::new(),
        &std::collections::BTreeSet::from([near_key]),
    );
    let names: Vec<&str> = ranked.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(total, 11);
    assert_eq!(names[0], "strong_direct_call", "a higher tier still leads");
    assert_eq!(names[1], "case_09", "the near row leads its tier");
    assert_eq!(names[2], "case_00", "name order holds after it");
}

#[test]
fn related_test_total_retains_six_eight_nine_matches_without_changing_packed_prefix() {
    for count in [6, 8, 9] {
        let input: Vec<_> = (0..count)
            .map(|index| {
                related(
                    &format!("case_{index:02}"),
                    index + 1,
                    Some(RelationReason::DirectOwnerCall),
                )
            })
            .collect();
        let (packed, total) = finalize_related_tests(input.clone(), None);
        assert_eq!(total, count);
        assert_eq!(packed.len(), count.min(RELATED_TESTS_RENDER_CAP));
        let previous_prefix = if count > RELATED_TESTS_RENDER_CAP {
            pack_unique_tests_first(input, RELATED_TESTS_RENDER_CAP)
        } else {
            input
        };
        assert_eq!(packed, previous_prefix);
    }
}

#[test]
fn related_test_total_uses_existing_post_dedup_oracle_row_unit() {
    let mut input: Vec<_> = (0..9)
        .map(|index| {
            related(
                &format!("case_{index:02}"),
                index + 1,
                Some(RelationReason::DirectOwnerCall),
            )
        })
        .collect();
    let first = related("case_00", 1, Some(RelationReason::DirectOwnerCall));
    input.push(first.clone()); // Existing name/oracle dedup removes this.
    let mut second_oracle = first;
    second_oracle.oracle = Some("assert_eq!(different_observer, 2);".to_string());
    input.push(second_oracle); // A distinct oracle row remains the count unit.
    let (packed, total) = finalize_related_tests(input, None);
    assert_eq!(total, 10);
    assert_eq!(packed.len(), 8);
    assert_eq!(
        packed
            .iter()
            .map(|test| test.name.as_str())
            .collect::<Vec<_>>(),
        (0..8)
            .map(|index| format!("case_{index:02}"))
            .collect::<Vec<_>>()
    );
}

#[test]
fn strongest_oracle_cannot_borrow_weaker_assertion_confirmation() -> Result<(), String> {
    for family in [ProbeFamily::ReturnValue, ProbeFamily::CallDeletion] {
        let probe = probe(family, "compute_score(input)");
        let exact = oracle(
            "assert_eq!(unrelated, 42);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        );
        let weak = oracle(
            "assert!(compute_score > 0);",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        );
        for assertions in [
            vec![exact.clone(), weak.clone()],
            vec![weak.clone(), exact.clone()],
        ] {
            let test = test_with_assertions("mixed_oracles", assertions);
            let (_, discriminate, _) =
                reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
            if discriminate.state != StageState::Weak {
                return Err(format!(
                    "unrelated exact oracle borrowed weak confirmation: {discriminate:?}"
                ));
            }
        }
        let strong_test = test_with_assertions("unrelated_exact", vec![exact]);
        let weak_test = test_with_assertions("weak_owner_observer", vec![weak]);
        for related in [
            vec![
                (&strong_test, RelationReason::SameTestFile),
                (&weak_test, RelationReason::DirectOwnerCall),
            ],
            vec![
                (&weak_test, RelationReason::DirectOwnerCall),
                (&strong_test, RelationReason::SameTestFile),
            ],
        ] {
            let (_, discriminate, _) = reveal_evidence(&probe, &related);
            if discriminate.state != StageState::Weak {
                return Err(format!(
                    "unrelated test supplied exact discrimination: {discriminate:?}"
                ));
            }
        }
    }
    Ok(())
}

/// A changed `?` propagation is visible only as an error. A success-value
/// assertion that shares the reader's name (ripgrep `line_buffer.rs`
/// `rdr.read(..)?` vs a test's `rdr.bstr()`) must not confirm it; an
/// error-observing assertion over the same name still does.
#[test]
fn error_path_is_confirmed_only_by_an_error_observing_assertion() -> Result<(), String> {
    let probe = probe(ProbeFamily::ErrorPath, "let n = rdr.read(&mut buf)?;");
    let success = test_with_assertions(
        "reads_everything",
        vec![oracle(
            "assert_eq!(rdr.len(), 10);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_, discriminate, _) =
        reveal_evidence(&probe, &[(&success, RelationReason::DirectOwnerCall)]);
    if discriminate.state != StageState::Weak {
        return Err(format!(
            "success-value assertion confirmed an error path: {discriminate:?}"
        ));
    }
    for text in [
        "assert!(matches!(rdr.read(&mut buf), Err(_)));",
        "assert_eq!(read_all(rdr).unwrap_err().kind(), Other);",
        "assert_eq!(rdr.last_error(), Some(ReadError::Closed));",
    ] {
        let failing = test_with_assertions(
            "reports_read_error",
            vec![oracle(text, OracleKind::ExactValue, OracleStrength::Strong)],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&failing, RelationReason::DirectOwnerCall)]);
        if discriminate.state != StageState::Yes {
            return Err(format!(
                "error-observing assertion `{text}` lost confirmation: {discriminate:?}"
            ));
        }
    }
    Ok(())
}

/// Diagnostic operands cannot turn a success check into an error observer,
/// including diagnostic expressions that the producer used to type as errors.
#[test]
fn error_path_diagnostics_do_not_confirm_observation() -> Result<(), String> {
    let probe = probe(ProbeFamily::ErrorPath, "let n = rdr.read(&mut buf)?;");
    for text in [
        r#"assert_eq!(rdr.len(), 10);"#,
        r#"assert_eq!(rdr.len(), 10, "read mismatch");"#,
        r#"assert_eq!(rdr.len(), 10, "read error");"#,
        r##"assert_eq!(rdr.len(), 10, r#"read "error", (Err(_))"#);"##,
        r#"assert_eq!(rdr.len(), 10, "read \"error\", (panic)");"#,
        r#"assert_eq!(rdr.len(), 10, "{}", read_error);"#,
        r#"assert_eq!(rdr.len(), 10, "{:?}", Err::<(), _>(ReadError::Closed));"#,
        r#"assert_eq!(rdr.len(), 10, "assert!(matches!(rdr, Err(ReadError::Closed)))");"#,
        r#"assert_eq![rdr.len(), 10, "read error"];"#,
        r#"assert!{rdr.len() == 10, "read error"};"#,
        r#"assert_eq!(rdr.len() /* read error */, 10);"#,
    ] {
        let classification = crate::analysis::extract::classify_assertion(text);
        let test = test_with_assertions(
            "reads_successfully",
            vec![oracle(text, classification.kind, classification.strength)],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
        if discriminate.state != StageState::Weak {
            return Err(format!(
                "diagnostic `{text}` confirmed an error path: {discriminate:?}"
            ));
        }
    }
    Ok(())
}

/// A test-local identifier that merely contains an error lexeme
/// (`error_count`, `nonerror`) is not an error observer. #4748 excluded
/// diagnostics; this residual is operand position (#5255).
#[test]
fn error_path_operand_error_lexeme_does_not_confirm_observation() -> Result<(), String> {
    let probe = probe(ProbeFamily::ErrorPath, "let n = rdr.read(&mut buf)?;");
    for text in [
        "assert_eq!((rdr.len(), error_count), (10, 0));",
        "assert_eq!(rdr.len(), error_count);",
        "assert_eq!(rdr.len(), err_count);",
        "assert_eq!((rdr.len(), nonerror), (10, 0));",
    ] {
        let classification = crate::analysis::extract::classify_assertion(text);
        let test = test_with_assertions(
            "reads_successfully",
            vec![oracle(text, classification.kind, classification.strength)],
        );
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
        if discriminate.state != StageState::Weak {
            return Err(format!(
                "operand error lexeme `{text}` confirmed an error path: {discriminate:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn error_path_diagnostic_tokens_cannot_pin_the_changed_error() -> Result<(), String> {
    // The operand observes an error, but only the message names the changed reader.
    let read = probe(ProbeFamily::ErrorPath, "let n = rdr.read(&mut buf)?;");
    let text = r#"assert_eq!(unrelated.unwrap_err().kind(), Other, "rdr read buf");"#;
    let test = test_with_assertions(
        "checks_another_error",
        vec![oracle(text, OracleKind::ExactValue, OracleStrength::Strong)],
    );
    let (_, discriminate, _) = reveal_evidence(&read, &[(&test, RelationReason::DirectOwnerCall)]);
    if discriminate.state != StageState::Weak {
        return Err(format!(
            "diagnostic tokens pinned changed reader: {discriminate:?}"
        ));
    }
    let variant = probe(ProbeFamily::ErrorPath, "return Err(ReadError::Closed);");
    let text = r#"assert_eq!(rdr, Err(ReadError::Busy), "Closed");"#;
    let test = test_with_assertions(
        "checks_sibling_variant",
        vec![oracle(
            text,
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (_, discriminate, _) =
        reveal_evidence(&variant, &[(&test, RelationReason::DirectOwnerCall)]);
    if discriminate.state == StageState::Yes {
        return Err(format!(
            "diagnostic pinned sibling variant: {discriminate:?}"
        ));
    }
    Ok(())
}

/// #7063: the discriminate stage of `probe`, read at `expression`,
/// against `test` when the owner-return pin admits every `assert_eq!`
/// (`pinned`) or none.
fn discriminate_with_owner_pin(
    probe: &Probe,
    expression: &str,
    test: &TestSummary,
    pinned: bool,
) -> StageEvidence {
    let pin = move |_: &TestSummary, assertion: &OracleFact| {
        pinned && assertion.text.starts_with("assert_eq!")
    };
    reveal_evidence_with_expression(
        probe,
        expression,
        &[(test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            assertion_has_known_implicit_observer: &|_, _| None,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &pin,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    )
    .1
}

/// #7063 rule 7: a RIPR-SPEC-0231 sibling exclusion on the owner call
/// (`assert_ne!(owner(..), Err(E::Sibling { .. }))`) observes that the
/// changed result is not the sibling; it says nothing about the changed
/// variant's payload, so it confirms a changed variant but not a change
/// that may sit only in the payload.
#[test]
fn a_sibling_exclusion_does_not_confirm_a_payload_only_change() {
    let changed = "return Err(ConfigError::MissingEquals { line: idx + 1 });";
    let with_before = |before: Option<&str>| Probe {
        before: before.map(str::to_string),
        after: Some(changed.to_string()),
        ..owned_probe(ProbeFamily::ErrorPath, changed, "parse_pairs")
    };
    for text in [
        "assert_ne!(parse_pairs(\"port\"), Err(ConfigError::EmptyKey { line: 1 }));",
        "assert!(!matches!(parse_pairs(\"port\"), Err(ConfigError::EmptyKey { .. })));",
    ] {
        let test = test_with_assertions(
            "port_is_not_an_empty_key",
            vec![oracle(
                text,
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
            )],
        );
        let variant_changed = with_before(Some(
            "return Err(ConfigError::DuplicateKey { line: idx + 1 });",
        ));
        let seen = discriminate_with_owner_pin(&variant_changed, changed, &test, false);
        assert!(
            !seen.summary.contains("observation_unverified"),
            "{text}: a changed variant is confirmed by the exclusion: {seen:?}"
        );
        for before in [
            Some("return Err(ConfigError::MissingEquals { line: line_no });"),
            None,
        ] {
            let payload_only = with_before(before);
            let unseen = discriminate_with_owner_pin(&payload_only, changed, &test, false);
            assert!(
                unseen.summary.contains("observation_unverified"),
                "{text} {before:?}: a payload-only change was confirmed: {unseen:?}"
            );
        }
    }
}

/// #7063: a changed construction whose payload may be all that changed
/// (`line: line_no` -> `line: idx + 1`) is not observed by a variant-only
/// oracle: `matches!(r, Err(E::V { .. }))`, a guarded match on the
/// variant, or an `assert_eq!` the owner-return pin refused. Only the
/// admitted whole-value owner pin confirms it. A changed variant is still
/// seen by a variant pin.
#[test]
fn a_payload_change_needs_the_whole_value_owner_pin() -> Result<(), String> {
    let reveal = |probe: &Probe, test: &TestSummary, pinned: bool| {
        let pin = move |_: &TestSummary, assertion: &OracleFact| {
            pinned && assertion.text.starts_with("assert_eq!")
        };
        reveal_evidence_with_expression(
            probe,
            &probe.expression,
            &[(test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                only_untouched_parts_read: &|_, _| false,
                recording_double_observed: &|_, _| false,
                assertion_has_known_implicit_observer: &|_, _| None,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                owner_is_free_function: false,
                changed_line_reach: LineReach::Always,
                chain_entry_calless: &[],
                owner_return_pin: &pin,
                agreeing_tuple_token_withhold: &|_, _| false,
                tolerance_pins: &|_| Vec::new(),
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                call_leaves_before_probe: &|_, _| false,
                assertion_admitted: &|_, _| true,
                sibling_exclusion_admitted: &|_, _| true,
                equality_twin: &|_, _| None,
                proximity_may_reach_owner: &|_| false,
                proximity_calls_owner_reaching: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                assertion_reads_other_receiver_method: &|_, _| false,
                parse_result_unobserved: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                arm_float_change: None,
                owner_parameters: &[],
                arm_result_variants_shared: &[],
                owner_value_helper_ignores_argument: &|_, _| false,
                asserted_operand_collapses_change: &|_, _| false,
                asserted_operand_separates_change: &|_, _| false,
                expected_reaches_owner: &|_, _| false,
                equality_may_hold_on_both: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| EffectObservation::Possible,
                reach_only: &|_| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                written_field_missed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                callee_bodies: &|_| Vec::new(),
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
                removed_exit_entered: &|_| false,
                self_copy_comparison_admitted: &|_, _| false,
            },
            None,
        )
        .1
    };
    let changed = "return Err(ConfigError::MissingEquals { line: idx + 1 });";
    let payload_only = |family: ProbeFamily| Probe {
        before: Some("return Err(ConfigError::MissingEquals { line: line_no });".to_string()),
        after: Some(changed.to_string()),
        ..owned_probe(family, changed, "parse_pairs")
    };
    let whole = test_with_assertions(
        "missing_equals_reports_its_line",
        vec![oracle(
            "assert_eq!(parse_pairs(\"port 9000\"), Err(ConfigError::MissingEquals { line: 1 }));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let variant_only = test_with_assertions(
        "missing_equals_is_reported",
        vec![oracle(
            "assert!(matches!(parse_pairs(\"port 9000\"), Err(ConfigError::MissingEquals { .. })));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        // Positive: the admitted whole-value pin confirms the payload.
        let pinned = reveal(&payload_only(family.clone()), &whole, true);
        if pinned.state != StageState::Yes {
            return Err(format!(
                "{family:?}: whole-value pin must confirm: {pinned:?}"
            ));
        }
        // The same `assert_eq!` without an admitted pin names the
        // variant but not, for ripr, the payload's source.
        let refused = reveal(&payload_only(family.clone()), &whole, false);
        if refused.state == StageState::Yes {
            return Err(format!(
                "{family:?}: unpinned equality confirmed: {refused:?}"
            ));
        }
        // A variant-only `matches!` never sees a payload change.
        let loose = reveal(&payload_only(family.clone()), &variant_only, true);
        if loose.state == StageState::Yes {
            return Err(format!(
                "{family:?}: variant-only oracle confirmed: {loose:?}"
            ));
        }
        // An unknown old text is held to the payload rule too.
        let unknown_before = Probe {
            before: None,
            ..payload_only(family.clone())
        };
        let unknown = reveal(&unknown_before, &variant_only, true);
        if unknown.state == StageState::Yes {
            return Err(format!(
                "{family:?}: unknown old text confirmed: {unknown:?}"
            ));
        }
        // A changed variant is what a variant pin sees.
        let variant_changed = Probe {
            before: Some("return Err(ConfigError::EmptyKey { line: line_no });".to_string()),
            ..payload_only(family.clone())
        };
        let seen = reveal(&variant_changed, &variant_only, false);
        if seen.state != StageState::Yes {
            return Err(format!(
                "{family:?}: changed variant must confirm: {seen:?}"
            ));
        }
        // An unknown old text with the admitted pin confirms.
        let unknown_pinned = reveal(&unknown_before, &whole, true);
        if unknown_pinned.state != StageState::Yes {
            return Err(format!(
                "{family:?}: pinned unknown old text must confirm: {unknown_pinned:?}"
            ));
        }
    }
    // The old and new paths name one variant by their two trailing
    // segments: a re-qualified path (`crate::ConfigError::..`) with a
    // changed payload is still a payload-only change.
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        let requalified_text = "return Err(crate::ConfigError::MissingEquals { line: idx + 1 });";
        let requalified = Probe {
            before: Some("return Err(ConfigError::MissingEquals { line: line_no });".to_string()),
            after: Some(requalified_text.to_string()),
            ..owned_probe(family.clone(), requalified_text, "parse_pairs")
        };
        let loose = reveal(&requalified, &variant_only, false);
        if loose.state == StageState::Yes {
            return Err(format!(
                "{family:?}: re-qualified payload change confirmed: {loose:?}"
            ));
        }
    }
    // Named residual (RIPR-SPEC-0197 early error-variant pins, rule 7):
    // a `.ok_or(E::V(x))?` builds the variant inside a `?`, which no
    // early error-variant gate admits, so even a written-out equality
    // on the owner call does not confirm its payload.
    let ok_or = "let v = slot.ok_or(ConfigError::MissingLine(idx + 1))?;";
    let ok_or_probe = Probe {
        before: Some("let v = slot.ok_or(ConfigError::MissingLine(line_no))?;".to_string()),
        after: Some(ok_or.to_string()),
        ..owned_probe(ProbeFamily::ErrorPath, ok_or, "parse_pairs")
    };
    let ok_or_whole = test_with_assertions(
        "missing_line_reports_its_line",
        vec![oracle(
            "assert_eq!(parse_pairs(\"port 9000\"), Err(ConfigError::MissingLine(1)));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let residual = reveal(&ok_or_probe, &ok_or_whole, false);
    if residual.state == StageState::Yes {
        return Err(format!("`ok_or(..)?` payload confirmed: {residual:?}"));
    }
    // #21893: variant-only oracles must not confirm a payload-only `ok_or`
    // change, including when the probe names only the variant argument or
    // uses `ok_or_else` / tail `ok_or` forms.
    let parse_syntax_ok_or = |line: &str, before: &str, owner: &str| Probe {
        before: Some(before.to_string()),
        after: Some(line.to_string()),
        ..owned_probe(ProbeFamily::ErrorPath, line, owner)
    };
    let variant_oracles = |body: &str| {
        test_with_assertions(
            "syntax_variant_only",
            vec![oracle(
                body,
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            )],
        )
    };
    let ok_or_before = "let v = i.checked_sub(5).ok_or(ParseError::Syntax(i + 1))?;";
    for (line, before, oracle) in [
        (
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax(i))?;",
            ok_or_before,
            "assert!(matches!(parse(1), Err(ParseError::Syntax(_))));",
        ),
        (
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax(i))?;",
            ok_or_before,
            "assert!(matches!(parse(1), Err(ParseError::Syntax(..))));",
        ),
        (
            "i.checked_sub(5).ok_or(ParseError::Syntax(i))?",
            "i.checked_sub(5).ok_or(ParseError::Syntax(i + 1))?",
            "assert!(matches!(parse(1), Err(ParseError::Syntax(_))));",
        ),
        (
            "i.checked_sub(5).ok_or(ParseError::Syntax(i))",
            "i.checked_sub(5).ok_or(ParseError::Syntax(i + 1))",
            "assert!(matches!(parse(1), Err(ParseError::Syntax(_))));",
        ),
        (
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax { pos: i })?;",
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax { pos: i + 1 })?;",
            "assert!(matches!(parse(1), Err(ParseError::Syntax { .. })));",
        ),
        (
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax { pos: i })?;",
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax { pos: i + 1 })?;",
            "assert!(matches!(parse(1), Err(ParseError::Syntax { pos: _, })));",
        ),
        (
            "let v = i.checked_sub(5).ok_or_else(|| ParseError::Syntax(i))?;",
            "let v = i.checked_sub(5).ok_or_else(|| ParseError::Syntax(i + 1))?;",
            "assert!(matches!(parse(1), Err(ParseError::Syntax(_))));",
        ),
        (
            "ParseError::Syntax(i)",
            "ParseError::Syntax(i + 1)",
            "let e = parse(1).unwrap_err(); assert!(matches!(e, ParseError::Syntax(_)));",
        ),
    ] {
        let loose = reveal(
            &parse_syntax_ok_or(line, before, "parse"),
            &variant_oracles(oracle),
            true,
        );
        if loose.state == StageState::Yes {
            return Err(format!(
                "#21893: variant-only oracle confirmed `{line}`: {loose:?}"
            ));
        }
    }
    let exact = variant_oracles("assert_eq!(parse(1), Err(ParseError::Syntax(1)));");
    let pinned = reveal(
        &parse_syntax_ok_or(
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax(i))?",
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax(i + 1))?",
            "parse",
        ),
        &exact,
        true,
    );
    if pinned.state != StageState::Yes {
        return Err(format!(
            "#21893: exact payload pin must confirm the change: {pinned:?}"
        ));
    }
    let variant_swap = Probe {
        before: Some("return Err(ParseError::Other);".to_string()),
        after: Some("let v = i.checked_sub(5).ok_or(ParseError::Syntax(i))?;".to_string()),
        ..owned_probe(
            ProbeFamily::ErrorPath,
            "let v = i.checked_sub(5).ok_or(ParseError::Syntax(i))?",
            "parse",
        )
    };
    let seen = reveal(
        &variant_swap,
        &variant_oracles("assert!(matches!(parse(1), Err(ParseError::Syntax(_))));"),
        true,
    );
    if seen.state != StageState::Yes {
        return Err(format!(
            "#21893: changed variant must stay observable: {seen:?}"
        ));
    }
    // Named residual: a literal-field pattern pins one field by
    // `matches!`, not the whole value, so it does not confirm either.
    let field_pattern = test_with_assertions(
        "missing_equals_names_line_two",
        vec![oracle(
            "assert!(matches!(parse_pairs(\"a = 1\\nport\"), Err(ConfigError::MissingEquals { line: 2 })));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    for family in [ProbeFamily::ErrorPath, ProbeFamily::ReturnValue] {
        let pattern = reveal(&payload_only(family.clone()), &field_pattern, false);
        if pattern.state == StageState::Yes {
            return Err(format!(
                "{family:?}: literal-field pattern confirmed: {pattern:?}"
            ));
        }
    }
    Ok(())
}

/// A deleted call on a binding the owner introduces (`let table = ..;
/// table.validate()?;`, regex `dfa.accels.validate()?`) is not observed by
/// a test's same-named local. A parameter receiver (`cache.insert(..)` on
/// `cache: &mut Cache`) and the target's method token still confirm.
#[test]
fn effect_target_rooted_at_an_owner_local_needs_more_than_the_local_name() -> Result<(), String> {
    let owner_locals = vec!["table".to_string()];
    let reveal = |probe: &Probe, test: &TestSummary| {
        reveal_evidence_with_expression(
            probe,
            &probe.expression,
            &[(test, RelationReason::DirectOwnerCall)],
            &owner_locals,
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                only_untouched_parts_read: &|_, _| false,
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                owner_is_free_function: false,
                changed_line_reach: LineReach::Always,
                chain_entry_calless: &[],
                owner_return_pin: &|_, _| false,
                agreeing_tuple_token_withhold: &|_, _| false,
                tolerance_pins: &|_| Vec::new(),
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                call_leaves_before_probe: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                equality_twin: &|_, _| None,
                proximity_may_reach_owner: &|_| false,
                proximity_calls_owner_reaching: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                assertion_reads_other_receiver_method: &|_, _| false,
                parse_result_unobserved: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                arm_float_change: None,
                owner_parameters: &[],
                arm_result_variants_shared: &[],
                owner_value_helper_ignores_argument: &|_, _| false,
                asserted_operand_collapses_change: &|_, _| false,
                asserted_operand_separates_change: &|_, _| false,
                expected_reaches_owner: &|_, _| false,
                equality_may_hold_on_both: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| EffectObservation::Possible,
                reach_only: &|_| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                written_field_missed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                callee_bodies: &|_| Vec::new(),
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
                removed_exit_entered: &|_| false,
                self_copy_comparison_admitted: &|_, _| false,
            },
            None,
        )
        .1
    };
    let deletion = probe(ProbeFamily::CallDeletion, "table.validate()?;");
    let same_name = test_with_assertions(
        "keeps_rows",
        vec![oracle(
            "assert_eq!(table.total(), 3);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let discriminate = reveal(&deletion, &same_name);
    if discriminate.state != StageState::Weak {
        return Err(format!(
            "owner-local name confirmed a deleted call: {discriminate:?}"
        ));
    }
    let names_method = test_with_assertions(
        "validates",
        vec![oracle(
            "assert_eq!(table.validate(), Ok(()));",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    if reveal(&deletion, &names_method).state != StageState::Yes {
        return Err("the target's method token must still confirm".to_string());
    }
    let parameter = probe(ProbeFamily::CallDeletion, "cache.insert(\"k\", value);");
    let parameter_observer = test_with_assertions(
        "stores",
        vec![oracle(
            "assert_eq!(cache.inserted, vec![1]);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    if reveal(&parameter, &parameter_observer).state != StageState::Yes {
        return Err("a receiver that is not an owner local must still confirm".to_string());
    }
    Ok(())
}

/// #6773 review: the clone-field missing-field cleanup reads reveal's
/// credited owner-pin outcome. A name-only test that holds
/// `assert_eq!(w.clone(), w)` next to a reach-bearing test supplies no
/// oracle, so the pin is not credited; neither is it through a foreign
/// same-name import or a cross-package same-name definition. A
/// reach-bearing test holding the same assertion credits it.
#[test]
fn a_clone_field_owner_pin_is_credited_only_through_reveals_gates() -> Result<(), String> {
    let mut probe = probe(ProbeFamily::FieldConstruction, "start: self.start,");
    probe.owner = Some(SymbolId(
        "src/lib.rs::impl Clone for Window::clone".to_string(),
    ));
    let pinned_text = "assert_eq!(w.clone(), w);";
    let pinned = test_with_assertions(
        "clone_round_trip",
        vec![oracle(
            pinned_text,
            OracleKind::WholeObjectEquality,
            OracleStrength::Strong,
        )],
    );
    let reach = test_with_assertions(
        "builds_a_window",
        vec![oracle(
            "assert!(w.is_open());",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        )],
    );
    let pin = |_: &TestSummary, assertion: &OracleFact| assertion.text == pinned_text;
    let credited = |related: &[(&TestSummary, RelationReason)],
                    import: &dyn Fn(&TestSummary, &str) -> bool,
                    package: &dyn Fn(&TestSummary, &str) -> bool| {
        reveal_outcome(
            &probe,
            &probe.expression,
            None,
            None,
            related,
            &[],
            import,
            package,
            &ReturnOracleAdmission {
                only_untouched_parts_read: &|_, _| false,
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                owner_is_free_function: false,
                changed_line_reach: LineReach::Always,
                chain_entry_calless: &[],
                owner_return_pin: &pin,
                agreeing_tuple_token_withhold: &|_, _| false,
                tolerance_pins: &|_| Vec::new(),
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                call_leaves_before_probe: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                equality_twin: &|_, _| None,
                proximity_may_reach_owner: &|_| false,
                proximity_calls_owner_reaching: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                assertion_reads_other_receiver_method: &|_, _| false,
                parse_result_unobserved: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                arm_float_change: None,
                owner_parameters: &[],
                arm_result_variants_shared: &[],
                owner_value_helper_ignores_argument: &|_, _| false,
                asserted_operand_collapses_change: &|_, _| false,
                asserted_operand_separates_change: &|_, _| false,
                expected_reaches_owner: &|_, _| false,
                equality_may_hold_on_both: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| EffectObservation::Possible,
                reach_only: &|_| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                written_field_missed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                callee_bodies: &|_| Vec::new(),
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
                removed_exit_entered: &|_| false,
                self_copy_comparison_admitted: &|_, _| false,
            },
            None,
            false,
            None,
            &|_| false,
            &|_, _| false,
            &|_, _, _| true,
        )
        .owner_pin_credited
    };
    let never = |_: &TestSummary, _: &str| false;
    let always = |_: &TestSummary, _: &str| true;
    if !credited(
        &[(&pinned, RelationReason::DirectOwnerCall)],
        &never,
        &never,
    ) {
        return Err("a reach-bearing test's owner pin must be credited".to_string());
    }
    for name_only in [
        RelationReason::WeakTokenSubstring,
        RelationReason::OwnerNamedTest,
    ] {
        if credited(
            &[
                (&pinned, name_only),
                (&reach, RelationReason::DirectOwnerCall),
            ],
            &never,
            &never,
        ) {
            return Err(format!(
                "{name_only:?} test credited the owner pin next to a reach-bearing test"
            ));
        }
    }
    if credited(
        &[(&pinned, RelationReason::DirectOwnerCall)],
        &always,
        &never,
    ) || credited(
        &[(&pinned, RelationReason::DirectOwnerCall)],
        &never,
        &always,
    ) {
        return Err("a same-name import or package definition must defeat the pin".to_string());
    }
    Ok(())
}

#[test]
fn name_only_test_cannot_supply_the_oracle_for_reach_from_another_test() -> Result<(), String> {
    let probe = probe(ProbeFamily::ReturnValue, "compute_score(input)");
    // Token-confirmed and strong on its own: #4404's single-assertion
    // binding does not stop it, only its relation can. It confirms through
    // `input`: the changed line names `compute_score` only as a call head,
    // which a bare mention does not confirm (#22721).
    let confirmed_exact = oracle(
        "assert_eq!(input, 42);",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let weak = oracle(
        "assert!(compute_score(input).is_ok());",
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
    );
    let proximity_test = test_with_assertions("compute_score_named", vec![confirmed_exact]);
    let owner_test = test_with_assertions("calls_owner", vec![weak]);
    for name_only in [
        RelationReason::WeakTokenSubstring,
        RelationReason::OwnerNamedTest,
    ] {
        for related in [
            vec![
                (&proximity_test, name_only),
                (&owner_test, RelationReason::DirectOwnerCall),
            ],
            vec![
                (&owner_test, RelationReason::DirectOwnerCall),
                (&proximity_test, name_only),
            ],
        ] {
            let (_, discriminate, _) = reveal_evidence(&probe, &related);
            if discriminate.state == StageState::Yes {
                return Err(format!(
                    "{name_only:?} test supplied the oracle for reach from another test: {discriminate:?}"
                ));
            }
        }
    }
    // A same-file or same-module test commonly reaches a private helper
    // through the module's entry point, so it keeps crediting when it may
    // reach the owner (#9167: one that cannot, no longer does).
    for proximity in [RelationReason::SameTestFile, RelationReason::SameModule] {
        let (_, discriminate, _) = reveal_evidence_proximity_reach(
            &probe,
            &[
                (&proximity_test, proximity),
                (&owner_test, RelationReason::DirectOwnerCall),
            ],
            &|_| true,
        );
        if discriminate.state != StageState::Yes {
            return Err(format!(
                "{proximity:?} test lost its oracle credit: {discriminate:?}"
            ));
        }
    }
    // With no reach-bearing relation, reach itself stays weak or absent
    // (reach.rs), so the proximity oracle keeps its old reading here.
    // An assertionless same-file or same-module neighbour supplies no
    // reach either, so it must not switch the rule on.
    let bystander = test_with_assertions("same_file_bystander", Vec::new());
    for related in [
        vec![(&proximity_test, RelationReason::OwnerNamedTest)],
        vec![
            (&bystander, RelationReason::SameModule),
            (&proximity_test, RelationReason::OwnerNamedTest),
        ],
    ] {
        let (_, discriminate, _) = reveal_evidence(&probe, &related);
        if discriminate.state != StageState::Yes {
            return Err(format!(
                "relation with no reach-bearing test lost its oracle reading: {discriminate:?}"
            ));
        }
    }
    // #9169: a name-token neighbour (`count_test` beside a changed
    // `count_zero`) pins other functions, so it never credits an oracle,
    // reach-bearing test or not.
    for related in [
        vec![(&proximity_test, RelationReason::WeakTokenSubstring)],
        vec![
            (&bystander, RelationReason::SameTestFile),
            (&proximity_test, RelationReason::WeakTokenSubstring),
        ],
    ] {
        let (_, discriminate, _) = reveal_evidence(&probe, &related);
        if discriminate.state == StageState::Yes {
            return Err(format!(
                "a name-token relation credited an oracle: {discriminate:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn equally_strong_confirmed_oracle_preserves_discrimination_in_either_order() -> Result<(), String>
{
    let probe = probe(ProbeFamily::ReturnValue, "compute_score(input)");
    let unrelated = oracle(
        "assert_eq!(unrelated, 42);",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let aligned = oracle(
        "assert_eq!(compute_score(input), 42);",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    for assertions in [
        vec![unrelated.clone(), aligned.clone()],
        vec![aligned, unrelated],
    ] {
        let test = test_with_assertions("exact_owner_observer", assertions);
        let (_, discriminate, _) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
        if discriminate.state != StageState::Yes {
            return Err(format!(
                "confirmed exact oracle lost discrimination: {discriminate:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn reveal_evidence_keeps_assertionless_related_test_without_observe_signal() {
    let probe = probe(ProbeFamily::ReturnValue, "score");
    let test = test_with_assertions("score_returns_value", Vec::new());
    let (observe, discriminate, related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(observe.state, StageState::No);
    assert_eq!(discriminate.state, StageState::No);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "score_returns_value");
    assert_eq!(related[0].oracle, None);
}

// #9122: a same-file assertion macro earns only an unknown-strength fact.
// Crediting it must never read as a weak or exact discriminator, however
// little the macro's body actually pins.
#[test]
fn local_assertion_macro_credit_never_reads_as_a_discriminator() {
    for family in [ProbeFamily::ReturnValue, ProbeFamily::Predicate] {
        let probe = probe(family, "score");
        let macro_test = test_with_assertions(
            "score_through_macro",
            vec![oracle(
                "assert_tautology!(score())",
                OracleKind::Unknown,
                OracleStrength::Unknown,
            )],
        );
        let (observe, discriminate, _) =
            reveal_evidence(&probe, &[(&macro_test, RelationReason::DirectOwnerCall)]);

        assert!(
            !matches!(discriminate.state, StageState::Yes | StageState::Weak),
            "macro credit raised the discriminator to {:?}",
            discriminate.state
        );
        let yes = StageEvidence::new(StageState::Yes, Confidence::High, "stage");
        let class = crate::analysis::classify::decision::classify(
            &yes,
            &yes,
            &yes,
            &observe,
            &discriminate,
            &probe,
        );
        assert_ne!(
            class,
            crate::domain::ExposureClass::Exposed,
            "macro credit must never classify as exposed"
        );
    }
}

#[test]
fn reveal_evidence_records_matching_assertions_and_sorts_related_tests() {
    let probe = probe(
        ProbeFamily::ErrorPath,
        "return Err(AuthError::RevokedToken);",
    );
    let late = test_with_assertions(
        "z_error_path",
        vec![oracle(
            "assert!(score(\"\").is_err());",
            OracleKind::BroadError,
            OracleStrength::Weak,
        )],
    );
    let early = test_with_assertions(
        "a_error_path",
        vec![oracle(
            "assert_matches!(score(\"\"), Err(AuthError::RevokedToken));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (observe, discriminate, related) = reveal_evidence(
        &probe,
        &[
            (&late, RelationReason::DirectOwnerCall),
            (&early, RelationReason::DirectOwnerCall),
        ],
    );

    assert_eq!(observe.state, StageState::Yes);
    assert_eq!(discriminate.state, StageState::Yes);
    assert_eq!(related.len(), 2);
    assert_eq!(related[0].name, "a_error_path");
    assert_eq!(related[0].oracle_strength, OracleStrength::Strong);
    assert_eq!(related[1].name, "z_error_path");
}

/// #4760: per-assertion rows stay under the render cap. When one test has
/// more matching oracles than the cap, unique tests still occupy a slot.
#[test]
fn related_tests_cap_keeps_a_second_test_when_one_test_has_many_oracles() {
    let probe = probe(ProbeFamily::ReturnValue, "(0, self.iter.size_hint().1)");
    let multi = test_with_assertions(
        "combinations_inexact_size_hints",
        (0..9)
            .map(|index| {
                oracle(
                    &format!("assert_eq!(it.size_hint().1, Some({index}));"),
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )
            })
            .collect(),
    );
    let other = test_with_assertions(
        "while_some_is_untested",
        // A value read: a literal-only assertion would match nothing
        // (#14968) and leave no oracle row to pack.
        vec![oracle(
            "assert_eq!(it.next(), None);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        )],
    );
    let (_, _, related) = reveal_evidence(
        &probe,
        &[
            (&multi, RelationReason::DirectOwnerCall),
            (&other, RelationReason::SameTestFile),
        ],
    );

    let named: Vec<&str> = related.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(
        related.len(),
        RELATED_TESTS_RENDER_CAP,
        "packed to the render cap: {named:?}"
    );
    assert!(
        named.contains(&"while_some_is_untested"),
        "a second test must survive the 8-row cap: {named:?}"
    );
}

#[test]
fn reveal_evidence_lists_a_test_whose_assertions_do_not_match_as_a_miss() {
    let probe = probe(ProbeFamily::StaticUnknown, "opaque_changed_expr");
    let test = test_with_assertions(
        "opaque_behavior",
        vec![
            oracle(
                "assert_eq!(unrelated, 3);",
                OracleKind::Unknown,
                OracleStrength::Unknown,
            ),
            oracle(
                "assert!(other_value);",
                OracleKind::Unknown,
                OracleStrength::Unknown,
            ),
        ],
    );
    let (observe, discriminate, related) =
        reveal_evidence(&probe, &[(&test, RelationReason::WeakTokenSubstring)]);

    // Unmatched assertions still supply no oracle (#5344): the stages
    // stay `no`. The examined test is listed, marked as a miss, with its
    // first assertion as the checked text and no oracle strength.
    assert_eq!(observe.state, StageState::No);
    assert_eq!(discriminate.state, StageState::No);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].name, "opaque_behavior");
    assert_eq!(
        related[0].miss,
        Some(RelatedTestMiss::AssertionNotObserving)
    );
    assert!(related[0].is_examined_only());
    assert_eq!(
        related[0].oracle.as_deref(),
        Some("assert_eq!(unrelated, 3);")
    );
    assert_eq!(related[0].oracle_strength, OracleStrength::None);
    assert_eq!(related[0].oracle_kind, OracleKind::Unknown);
}

/// #5344 review: examined misses must not enter the unique-test packing.
/// One test with two matched rows (weak, then strong) plus seven examined
/// misses: both oracle rows survive, the misses fill the slots left.
#[test]
fn examined_misses_never_push_a_second_oracle_row_out_of_the_window() {
    let probe = probe(ProbeFamily::StaticUnknown, "score");
    let exact = test_with_assertions(
        "check_exact",
        vec![
            oracle(
                "assert!(score > 0);",
                OracleKind::Unknown,
                OracleStrength::Weak,
            ),
            oracle(
                "assert_eq!(score, 3);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            ),
        ],
    );
    let misses: Vec<_> = (0..7)
        .map(|idx| {
            test_with_assertions(
                &format!("aaa_miss_{idx}"),
                vec![
                    oracle(
                        "assert!(other);",
                        OracleKind::Unknown,
                        OracleStrength::Unknown,
                    ),
                    oracle(
                        "assert!(more);",
                        OracleKind::Unknown,
                        OracleStrength::Unknown,
                    ),
                ],
            )
        })
        .collect();
    let mut related_input = vec![(&exact, RelationReason::DirectOwnerCall)];
    related_input.extend(misses.iter().map(|test| (test, RelationReason::SameModule)));
    let (_, _, related, total) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &related_input,
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_eq!(total, 9);
    assert_eq!(related.len(), 8);
    let exact_rows: Vec<_> = related
        .iter()
        .filter(|test| test.name == "check_exact")
        .filter_map(|test| test.oracle.as_deref())
        .collect();
    assert_eq!(
        exact_rows,
        vec!["assert!(score > 0);", "assert_eq!(score, 3);"],
        "{related:?}"
    );
    assert_eq!(
        related
            .iter()
            .filter(|test| test.is_examined_only())
            .count(),
        6
    );
}

#[test]
fn a_matched_test_ranks_ahead_of_an_examined_miss_and_keeps_its_window_slot() {
    // Eight matched tests fill the render window; a ninth test whose
    // assertions do not match must not displace any of them.
    let probe = probe(ProbeFamily::StaticUnknown, "score");
    let matched: Vec<_> = (0..8)
        .map(|idx| {
            test_with_assertions(
                &format!("matched_{idx}"),
                vec![oracle(
                    "assert_eq!(score, 3);",
                    OracleKind::ExactValue,
                    OracleStrength::Strong,
                )],
            )
        })
        .collect();
    let miss = test_with_assertions(
        "aaa_examined_miss",
        vec![
            oracle(
                "assert!(other);",
                OracleKind::Unknown,
                OracleStrength::Unknown,
            ),
            oracle(
                "assert!(more);",
                OracleKind::Unknown,
                OracleStrength::Unknown,
            ),
        ],
    );
    let mut related_input: Vec<_> = matched
        .iter()
        .map(|test| (test, RelationReason::DirectOwnerCall))
        .collect();
    related_input.insert(0, (&miss, RelationReason::DirectOwnerCall));
    let (_, _, related, total) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &related_input,
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_eq!(total, 9, "every examined test is counted");
    assert_eq!(related.len(), 8);
    assert!(
        related.iter().all(|test| test.is_contributing()),
        "the miss is outside the window: {related:?}"
    );
}

#[test]
fn return_lexical_confirmation_uses_operands_not_diagnostics() {
    let tokens = vec!["verifies".to_string()];
    for (text, expected) in [
        ("assert_eq!(value, \"verifies\");", true),
        ("assert_eq!(value, \"other\", \"verifies\");", false),
        (
            "wrapper!(assert_eq!(value, \"other\", \"verifies\"));",
            true,
        ),
    ] {
        let assertion = oracle(text, OracleKind::ExactValue, OracleStrength::Strong);
        let (matched, confirmed) = assertion_matches_probe_detail(
            &tokens,
            &[],
            &[],
            None,
            &ProbeFamily::ReturnValue,
            &assertion,
            1,
            None,
        );
        assert!(matched, "assertion stays associated: {text}");
        assert_eq!(confirmed, expected, "{text}");
    }
}

#[test]
fn assertion_matching_accepts_token_family_and_single_assertion_fallbacks() {
    let token_assertion = oracle(
        "assert_eq!(score, 3);",
        OracleKind::Unknown,
        OracleStrength::Unknown,
    );
    let (matched, has_token) = assertion_matches_probe_detail(
        &["score".to_string()],
        &[],
        &[],
        None,
        &ProbeFamily::StaticUnknown,
        &token_assertion,
        2,
        None,
    );
    assert!(matched, "token match must fire");
    assert!(has_token, "token match must set has_token_match");

    let family_assertion = oracle(
        "assert!(result.is_err());",
        OracleKind::BroadError,
        OracleStrength::Weak,
    );
    let (matched, has_token) = assertion_matches_probe_detail(
        &["err".to_string()],
        &[],
        &[],
        None,
        &ProbeFamily::ErrorPath,
        &family_assertion,
        2,
        None,
    );
    assert!(matched, "family match must fire");
    assert!(!has_token, "family-only match must not set has_token_match");

    let fallback_assertion = oracle(
        "assert!(ran);",
        OracleKind::Unknown,
        OracleStrength::Unknown,
    );
    let (matched, has_token) = assertion_matches_probe_detail(
        &["run".to_string()],
        &[],
        &[],
        None,
        &ProbeFamily::StaticUnknown,
        &fallback_assertion,
        1,
        None,
    );
    assert!(matched, "single-assertion fallback must fire");
    assert!(
        !has_token,
        "escape-hatch-only match must not set has_token_match"
    );

    let (matched, _) = assertion_matches_probe_detail(
        &["run".to_string()],
        &[],
        &[],
        None,
        &ProbeFamily::StaticUnknown,
        &fallback_assertion,
        2,
        None,
    );
    assert!(!matched, "fallback must not fire for assertion_count > 1");
}

// Literal-arm identity (#1714): an assertion supplying the arm's string
// literal confirms a MatchArm probe with no `::` variant tokens.
#[test]
fn literal_assertion_confirms_literal_match_arm() {
    let aligned = oracle(
        "assert_eq!(route(\"sensor\"), \"sensor-v2\");",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let (matched, has_token) = assertion_matches_probe_detail(
        &[],
        &[],
        &["sensor".to_string()],
        None,
        &ProbeFamily::MatchArm,
        &aligned,
        2,
        Some("route"),
    );
    assert!(matched, "literal overlap must associate");
    assert!(has_token, "owner-supplied pattern literal must confirm");
}

// Sibling rejection (#1714): a sibling arm's literals never overlap this
// arm's expression, so the sibling oracle leaves it unverified.
#[test]
fn sibling_literal_assertion_does_not_confirm_changed_arm() {
    let sibling = oracle(
        "assert_eq!(route(\"focused-test\"), \"proof\");",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let (matched, has_token) = assertion_matches_probe_detail(
        &[],
        &[],
        &["sensor".to_string()],
        None,
        &ProbeFamily::MatchArm,
        &sibling,
        2,
        Some("route"),
    );
    assert!(
        !has_token,
        "sibling literals must not confirm the changed arm"
    );
    let _ = matched;
}

// Shared result (#1714): a sibling returning the same result literal does
// not select the changed arm, even though the literal overlaps.
#[test]
fn shared_result_literal_does_not_confirm_sibling_arm() {
    let shared = oracle(
        "assert_eq!(route(\"focused-test\"), \"sensor-v2\");",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let (_, has_token) = assertion_matches_probe_detail(
        &[],
        &[],
        &["sensor".to_string()],
        None,
        &ProbeFamily::MatchArm,
        &shared,
        2,
        Some("route"),
    );
    assert!(
        !has_token,
        "result-side overlap must not confirm the changed arm"
    );
}

// Only a direct bare owner call in one of the two compared operands
// supplies an observable literal input. Every other shape fails closed.
#[test]
fn owner_call_literal_scope_rejects_longer_callee_names() {
    for assertion in [
        "assert_eq!(reroute(\"sensor\"), 1);",
        "assert_eq!(other::route(\"sensor\"), 1);",
        "assert_eq!(other :: route(\"sensor\"), 1);",
        "assert_eq!(router.route(\"sensor\"), 1);",
        "assert_eq!(router . route(\"sensor\"), 1);",
        "assert_eq!(route(wrap(\"sensor\")), 1);",
        "assert_eq!(route(if false { \"sensor\" } else { \"focused-test\" }), 1);",
    ] {
        assert!(
            owner_call_literals(assertion, "route").is_empty(),
            "unsupported owner-call shape unexpectedly supplied an input: {assertion}"
        );
    }
    assert_eq!(
        owner_call_literals(
            "assert_eq!(route(\"focused-test\"), \"proof\", \"{}\", route(\"sensor\"));",
            "route"
        ),
        vec!["focused-test".to_string()]
    );
    assert_eq!(
        owner_call_literals("assert_eq!(route(\"sensor\"), \"v\");", "route"),
        vec!["sensor".to_string()]
    );
    assert_eq!(
        owner_call_literals("assert_eq!(\"v\", route(\"sensor\"));", "route"),
        vec!["sensor".to_string()]
    );
}

#[test]
fn match_arm_guard_detection_masks_literals_and_comments() {
    assert!(match_arm_pattern_has_guard(
        "\"sensor\" if kind.len() > 10 => \"sensor-v2\""
    ));
    assert!(!match_arm_pattern_has_guard("\"if\" => \"literal\""));
    assert!(!match_arm_pattern_has_guard(
        "/* if */ \"sensor\" => \"sensor-v2\""
    ));
    assert!(!match_arm_pattern_has_guard("Mode::If => 1"));
}

#[test]
fn match_arm_pattern_literals_ignore_comment_text() {
    assert_eq!(
        match_arm_pattern_literals("\"sensor\" /* \"focused-test\" */ => \"sensor-v2\""),
        vec!["sensor".to_string()]
    );
    assert_eq!(
        match_arm_pattern_literals(
            "\"sensor\" /* outer /* r#\"focused-test\"# */ tail */ => \"sensor-v2\""
        ),
        vec!["sensor".to_string()]
    );
    assert_eq!(
        match_arm_pattern_literals("\"sensor\" // \"focused-test\"\n => \"sensor-v2\""),
        vec!["sensor".to_string()]
    );
    assert_eq!(
        match_arm_pattern_literals("/* \"focused-test\" */ \"sensor\" => \"sensor-v2\""),
        vec!["sensor".to_string()]
    );
    assert_eq!(
        match_arm_pattern_literals("// \"focused-test\"\n\"sensor\" => \"sensor-v2\""),
        vec!["sensor".to_string()]
    );
    assert_eq!(
        match_arm_pattern_literals("\"/*\" => \"comment-like\""),
        vec!["/*".to_string()]
    );
    assert_eq!(
        match_arm_pattern_literals("r#\"//\"# => \"comment-like\""),
        vec!["//".to_string()]
    );
    // An unterminated comment swallows the separator, so no arm
    // identity is established at all (fail closed, not a partial
    // literal).
    assert_eq!(
        match_arm_pattern_literals("\"sensor\" /* unterminated => \"sensor-v2\""),
        Vec::<String>::new()
    );
}

#[test]
fn match_arm_literal_confirmation_respects_owner_ambiguity_and_guards() {
    let aligned = oracle(
        "assert_eq!(route(\"sensor\"), \"sensor-v2\");",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let empty = Vec::<String>::new();
    let pattern_literals = vec!["sensor".to_string()];
    let family = ProbeFamily::MatchArm;

    for (guarded, import_defeats_owner, cross_package_defeats_owner, expected) in [
        (false, false, false, true),
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, true, true, false),
    ] {
        let context = RevealMatchContext {
            probe_tokens: &empty,
            changed_floats: &[],
            effect_literals: &empty,
            match_arm_variants: &empty,
            match_arm_literals: &pattern_literals,
            match_arm_guarded: guarded,
            error_construction_variant: None,
            error_construction_qualifier: None,
            family: &family,
            wrapper_seam: false,
            owner_callee: Some("route"),
            owner_recurses: false,
            call_head_tokens: &[],
            owner_result_locals: &[],
            read_field_tokens: &[],
            field_namesake_locals: &[],
            read_in_closure: false,
            arm_selector: None,
            error_path_arm_selector: None,
            error_path_pattern_only_shares_fallback: false,
            arm_inputs_readable: false,
            arm_pattern_pinned: false,
            arm_lent_selected: false,
            arm_result_remapped: false,
            arm_float_change: None,
            arm_float_blind: false,
            owner_scoped_tokens: &empty,
            operand_literal_tokens: &empty,
            owner_shadowed: false,
            proximity_token_withheld: false,
            sibling_excluded: false,
            owner_pin_required: false,
            removed_variant_arm: None,
            removed_variant_exit: None,
            removed_variant_exit_payload: None,
            removed_variant_selected: false,
            owner_is_free_function: false,
            resolve_expected_operand: None,
        };
        let (_, has_token) = assertion_matches_probe_detail_with_literals(
            &context,
            &aligned,
            2,
            import_defeats_owner,
            cross_package_defeats_owner,
            false,
            false,
        );
        assert_eq!(
            has_token, expected,
            "wrong confirmation: guarded={guarded} import={import_defeats_owner} cross_package={cross_package_defeats_owner}"
        );
    }
}

// A diagnostic message that spells the owner call binds no input: the
// callee occurrence inside the message string is not a call.
#[test]
fn owner_call_literal_scope_rejects_call_text_inside_message() {
    assert!(
        owner_call_literals(
            "assert!(value == 1, \"route(\\\"sensor\\\") should hold\");",
            "route"
        )
        .is_empty()
    );
}

// Variable-bound inputs are not statically visible: `route(input)` with
// no literal argument supplies nothing, so confirmation fails closed.
#[test]
fn owner_call_literal_scope_rejects_variable_bound_inputs() {
    assert!(owner_call_literals("assert_eq!(route(input), \"sensor-v2\");", "route").is_empty());
}

// Diagnostic text (#1714): a pattern literal appearing only as assertion
// message text is not an owner-supplied input.
#[test]
fn diagnostic_literal_does_not_confirm_changed_arm() {
    let diagnostic = oracle(
        "assert_eq!(route(\"focused-test\"), \"proof\", \"sensor\");",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    );
    let (_, has_token) = assertion_matches_probe_detail(
        &[],
        &[],
        &["sensor".to_string()],
        None,
        &ProbeFamily::MatchArm,
        &diagnostic,
        2,
        Some("route"),
    );
    assert!(
        !has_token,
        "message-only literal must not confirm the changed arm"
    );
}

// RIPR-SPEC-0106 Control 2 (SIBLING-VARIANT): a Negative-pinning assertion
// must not match a TooLarge error_path probe.
#[test]
fn sibling_variant_assertion_does_not_match_too_large_probe() {
    let sibling_assertion = oracle(
        "assert_eq!(err, CalcError::Negative);",
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    );
    // Probe expression names TooLarge; error_path_variant = Some("TooLarge").
    let (matched, has_token) = assertion_matches_probe_detail(
        &["CalcError".to_string(), "TooLarge".to_string()],
        &[],
        &[],
        Some("TooLarge"),
        &ProbeFamily::ErrorPath,
        &sibling_assertion,
        2,
        None,
    );
    assert!(
        !matched,
        "sibling-variant Negative assertion must not match TooLarge probe"
    );
    assert!(
        !has_token,
        "sibling-variant assertion must not set has_token_match for TooLarge probe"
    );
}

// #3700 (final consolidation): a wrapper error seam never confirms
// observation from lexical matching — not from a callee-side exact Err
// pin, not from a wrapper-invoking downcast pin, not from message text —
// so the seam stays `weakly_exposed` (unverified observation) and the
// typed `wrapper_error_binding_unresolved` limitation (attached by
// `apply_wrapper_error_binding_limit`) is the honest outcome instead of
// an escalating lexical binding heuristic.
#[test]
fn wrapper_seam_never_confirms_and_stays_weak_under_strongest_witnesses() {
    let wrapper_probe = probe(
        ProbeFamily::ErrorPath,
        "try_parse_summary(raw).map_err(Into::into)",
    );
    let binder = test_with_body_assertions(
        "try_parse_summary_pins_malformed_source",
        "let result = try_parse_summary(\"@bad;\");",
        vec![oracle(
            "if !matches!(result, Err(ParseSummaryError::MalformedSource)) {
return Err(\"callee pin\".into());
}",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let observer = test_with_body_assertions(
        "parse_summary_boxed_variant_propagates_malformed_source",
        "let error = parse_summary(\"@bad;\").err().ok_or(\"expected error\")?;",
        vec![oracle(
            "if !matches!(error.downcast_ref::<ParseSummaryError>(), Some(ParseSummaryError::MalformedSource)) {
return Err(\"boxed identity should survive\".into());
}",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (observe, discriminate, _) = reveal_evidence(
        &wrapper_probe,
        &[
            (&binder, RelationReason::OwnerNamedTest),
            (&observer, RelationReason::DirectOwnerCall),
        ],
    );
    assert_eq!(observe.state, StageState::Yes);
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "a wrapper seam without a parseable variant must never read exposed from lexical heuristics"
    );
}

// #3700 removal-fails control for the typed path: the parseable-variant
// site (`return Err(ParseSummaryError::MalformedSource);`) credits only
// while the witness pins the exact variant against the callee's own
// result. Removing the variant pin (broad is_err) drops the seam to
// weakly_exposed — the pre-existing main behavior, no wrapper heuristics
// involved.
#[test]
fn typed_variant_site_loses_credit_when_witness_pin_removed() {
    let typed_probe = probe(
        ProbeFamily::ErrorPath,
        "return Err(ParseSummaryError::MalformedSource);",
    );
    let exact_witness = test_with_body_assertions(
        "try_parse_summary_fails_closed_on_malformed_source",
        "let result = try_parse_summary(\"@bad;\");",
        vec![oracle(
            "if !matches!(result, Err(ParseSummaryError::MalformedSource)) {
return Err(\"typed pin\".into());
}",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (observe, discriminate, _) = reveal_evidence(
        &typed_probe,
        &[(&exact_witness, RelationReason::OwnerNamedTest)],
    );
    assert_eq!(observe.state, StageState::Yes);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "the parseable-variant path keeps the pre-existing variant-bound credit"
    );

    let broad_witness = test_with_body_assertions(
        "try_parse_summary_fails_closed_on_malformed_source",
        "let result = try_parse_summary(\"@bad;\");",
        vec![oracle(
            "assert!(result.is_err());",
            OracleKind::BroadError,
            OracleStrength::Weak,
        )],
    );
    let (_, degraded, _) = reveal_evidence(
        &typed_probe,
        &[(&broad_witness, RelationReason::OwnerNamedTest)],
    );
    assert_eq!(
        degraded.state,
        StageState::Weak,
        "removing the variant pin must fail the typed path's credit"
    );
}

// RIPR-SPEC-0106 Control 1 (POSITIVE): exact variant assertion DOES match
// the probe when the specific variant token is present.
#[test]
fn exact_variant_assertion_matches_matching_probe() {
    let exact_assertion = oracle(
        "assert_eq!(err, CalcError::Negative);",
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    );
    let (matched, has_token) = assertion_matches_probe_detail(
        &["CalcError".to_string(), "Negative".to_string()],
        &[],
        &[],
        Some("Negative"),
        &ProbeFamily::ErrorPath,
        &exact_assertion,
        2,
        None,
    );
    assert!(
        matched,
        "exact variant assertion must match the probe when variant token matches"
    );
    assert!(
        has_token,
        "matching variant assertion must set has_token_match"
    );
}

// #3700 callee-extraction pins: the converted callee is the final
// top-level call segment before `.map_err(..)` — receiver qualification,
// chaining, and turbofish must not misattribute it, and non-call shapes
// fail closed to `None`.

#[test]
fn sibling_variant_assertion_does_not_confirm_return_value_error_construction() {
    let sibling_assertion = oracle(
        "assert_eq!(err, CalcError::Negative);",
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    );
    let (matched, has_token) = assertion_matches_probe_detail(
        &[
            "return".to_string(),
            "Err".to_string(),
            "CalcError".to_string(),
            "TooLarge".to_string(),
        ],
        &[],
        &[],
        Some("TooLarge"),
        &ProbeFamily::ReturnValue,
        &sibling_assertion,
        2,
        None,
    );
    assert!(
        matched,
        "the sibling test still observes near the changed behavior and stays associated"
    );
    assert!(
        !has_token,
        "a Negative pin must not confirm observation of a TooLarge construction"
    );
}

#[test]
fn aligned_variant_assertion_confirms_return_value_error_construction() {
    let aligned_assertion = oracle(
        "assert_eq!(result.unwrap_err(), CalcError::TooLarge);",
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    );
    let (matched, has_token) = assertion_matches_probe_detail(
        &[
            "return".to_string(),
            "Err".to_string(),
            "CalcError".to_string(),
            "TooLarge".to_string(),
        ],
        &[],
        &[],
        Some("TooLarge"),
        &ProbeFamily::ReturnValue,
        &aligned_assertion,
        2,
        None,
    );
    assert!(matched);
    assert!(
        has_token,
        "an oracle pinning the constructed variant confirms observation"
    );
}

// XQFf: the error-construction variant guard must also cover
// `FieldConstruction` probes — a probe whose field is an `Err(...)`
// construction (`outcome: Err(CalcError::TooLarge)`) has no separate
// `error_construction_variant` source, so without the guard a
// sibling-variant oracle (`CalcError::Negative`) confirmed observation
// through the shared `CalcError` qualifier token.
#[test]
fn sibling_variant_assertion_does_not_confirm_field_construction_error_construction() {
    let probe = probe(
        ProbeFamily::FieldConstruction,
        "outcome: Err(CalcError::TooLarge)",
    );
    let test = test_with_assertions(
        "negative_outcome_asserted",
        vec![oracle(
            "assert_eq!(err, CalcError::Negative);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (observe, discriminate, related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    // #18691: the shared `CalcError` qualifier observes nothing either, as
    // it already did not for a name the token extractor drops (`E`).
    assert_eq!(observe.state, StageState::No);
    assert_eq!(
        discriminate.state,
        StageState::No,
        "the sibling Negative pin must not confirm the TooLarge field construction"
    );
    assert_eq!(related.len(), 1);
}

#[test]
fn aligned_variant_assertion_confirms_field_construction_error_construction() {
    let probe = probe(
        ProbeFamily::FieldConstruction,
        "outcome: Err(CalcError::TooLarge)",
    );
    let test = test_with_assertions(
        "too_large_outcome_asserted",
        vec![oracle(
            "assert_eq!(err, CalcError::TooLarge);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "an oracle pinning the constructed variant must keep the field seam exposed"
    );
}

// End-to-end: the sibling fixture shape (RIPR-SPEC-0106) keeps the
// return_value finding's discrimination unconfirmed instead of crediting
// the sibling oracle as a strong discriminator.
#[test]
fn sibling_variant_oracle_leaves_return_value_discrimination_unconfirmed() {
    let probe = probe(ProbeFamily::ReturnValue, "return Err(CalcError::TooLarge);");
    let test = test_with_assertions(
        "negative_input_rejects_with_negative_error",
        vec![oracle(
            "assert_eq!(err, CalcError::Negative);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (observe, discriminate, related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    // #18691: the shared enum name is no observation of the changed return.
    assert_eq!(observe.state, StageState::No);
    assert_eq!(
        discriminate.state,
        StageState::No,
        "sibling oracle must not credit discrimination; got: {}",
        discriminate.summary
    );
    assert_eq!(related.len(), 1);
}

#[test]
fn discriminate_evidence_names_strength_and_oracle_kind() {
    let cases = [
        (
            OracleStrength::Strong,
            OracleKind::ExactErrorVariant,
            ProbeFamily::ErrorPath,
            StageState::Yes,
            "Strong oracle found: exact error variant assertion",
        ),
        (
            OracleStrength::Strong,
            OracleKind::WholeObjectEquality,
            ProbeFamily::ReturnValue,
            StageState::Yes,
            "Strong oracle found: whole-object equality assertion",
        ),
        (
            OracleStrength::Strong,
            OracleKind::ExactValue,
            ProbeFamily::ReturnValue,
            StageState::Yes,
            "Strong oracle found: exact value or pattern assertion",
        ),
        (
            OracleStrength::Medium,
            OracleKind::Snapshot,
            ProbeFamily::ReturnValue,
            StageState::Weak,
            "Medium oracle found: snapshot assertion observes the changed behavior",
        ),
        (
            OracleStrength::Medium,
            OracleKind::MockExpectation,
            ProbeFamily::SideEffect,
            StageState::Weak,
            "Medium oracle found: mock or expectation observes the changed behavior",
        ),
        (
            OracleStrength::Medium,
            OracleKind::ExactValue,
            ProbeFamily::ReturnValue,
            StageState::Weak,
            "Medium oracle found: property or partial structural assertion",
        ),
        (
            OracleStrength::Weak,
            OracleKind::BroadError,
            ProbeFamily::ErrorPath,
            StageState::Weak,
            "Only broad error oracle found; is_err() does not discriminate exact error variants",
        ),
        (
            OracleStrength::Weak,
            OracleKind::BroadError,
            ProbeFamily::ReturnValue,
            StageState::Weak,
            "Only broad error oracle found; it may not discriminate the changed behavior exactly",
        ),
        (
            OracleStrength::Weak,
            OracleKind::RelationalCheck,
            ProbeFamily::Predicate,
            StageState::Weak,
            "Only relational oracle found; it may not discriminate the changed value exactly",
        ),
        (
            OracleStrength::Weak,
            OracleKind::ExactValue,
            ProbeFamily::ReturnValue,
            StageState::Weak,
            "Only weak oracle found, such as a broad relational assertion or non-empty check",
        ),
        (
            OracleStrength::Smoke,
            OracleKind::SmokeOnly,
            ProbeFamily::ReturnValue,
            StageState::Weak,
            "Only smoke oracle found, such as unwrap/expect or execution without a discriminator",
        ),
        (
            OracleStrength::None,
            OracleKind::Unknown,
            ProbeFamily::ReturnValue,
            StageState::No,
            "No assertion found on related tests",
        ),
        (
            OracleStrength::Unknown,
            OracleKind::Unknown,
            ProbeFamily::ReturnValue,
            StageState::Unknown,
            "Assertions exist, but oracle strength is unknown",
        ),
    ];

    for (strength, kind, family, state, summary) in cases {
        let evidence = build_discriminate_evidence(&strength, &kind, &family, false, false);
        assert_eq!(evidence.state, state);
        assert_eq!(evidence.summary, summary);
    }
}

/// #9122 (an HTTP client dogfood case): an `assert!(matches!(.., Err(..)))` in a
/// test related to the owner only by file location supplied "exact error
/// variant assertion" as the oracle for a predicate it does not pin.
#[test]
fn proximity_only_error_variant_assertion_is_not_named_for_a_predicate() {
    let probe = probe(ProbeFamily::Predicate, "should_remove_con_len");
    let exact_error = oracle(
        "assert!(matches!(parse_resp(Some(37)), Err(Parse::TooLarge)));",
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    );
    let test = test_with_assertions("max_header_size", vec![exact_error]);
    let (_, proximity, _) = reveal_evidence(&probe, &[(&test, RelationReason::SameTestFile)]);
    assert_eq!(proximity.state, StageState::Yes, "{proximity:?}");
    assert!(
        !proximity.summary.contains("error variant"),
        "proximity-linked assertion kind was named: {proximity:?}"
    );
    // Discriminating alternate: the same assertion reached by a call
    // keeps its kind-specific wording.
    let (_, called, _) = reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
    assert_eq!(
        called.summary, "Strong oracle found: exact error variant assertion",
        "{called:?}"
    );
}

/// A file-only link is proximity: the summary names no assertion kind
/// (a name-token-only link no longer credits at all, #9169).
#[test]
fn name_token_proximity_error_variant_assertion_names_no_kind_or_location() {
    let probe = probe(ProbeFamily::Predicate, "should_remove_con_len");
    let exact_error = oracle(
        "assert!(matches!(parse_resp(Some(37)), Err(Parse::TooLarge)));",
        OracleKind::ExactErrorVariant,
        OracleStrength::Strong,
    );
    let test = test_with_assertions("max_header_size", vec![exact_error]);
    let (_, proximity, _) = reveal_evidence(&probe, &[(&test, RelationReason::SameTestFile)]);
    assert_eq!(proximity.state, StageState::Yes, "{proximity:?}");
    assert_eq!(
        proximity.summary,
        "Strong oracle found: assertion kind not established (test linked by file, module or name proximity only)",
        "{proximity:?}"
    );
}

#[test]
fn proximity_only_strong_oracle_names_no_kind() {
    for kind in [
        OracleKind::ExactErrorVariant,
        OracleKind::GuardedResultMatch,
    ] {
        let evidence = build_discriminate_evidence(
            &OracleStrength::Strong,
            &kind,
            &ProbeFamily::Predicate,
            false,
            true,
        );
        assert_eq!(evidence.state, StageState::Yes);
        assert_eq!(
            evidence.summary,
            "Strong oracle found: assertion kind not established (test linked by file, module or name proximity only)"
        );
    }
    // Discriminating negatives: an exact value keeps its wording under
    // proximity, and an error-path probe keeps the error-variant wording.
    let evidence = build_discriminate_evidence(
        &OracleStrength::Strong,
        &OracleKind::ExactValue,
        &ProbeFamily::Predicate,
        false,
        true,
    );
    assert_eq!(
        evidence.summary,
        "Strong oracle found: exact value or pattern assertion"
    );
    let evidence = build_discriminate_evidence(
        &OracleStrength::Strong,
        &OracleKind::ExactErrorVariant,
        &ProbeFamily::ErrorPath,
        false,
        true,
    );
    assert_eq!(
        evidence.summary,
        "Strong oracle found: exact error variant assertion"
    );
    // A call-linked assertion keeps its kind.
    let evidence = build_discriminate_evidence(
        &OracleStrength::Strong,
        &OracleKind::ExactErrorVariant,
        &ProbeFamily::ErrorPath,
        false,
        false,
    );
    assert_eq!(
        evidence.summary,
        "Strong oracle found: exact error variant assertion"
    );
    // Weaker strengths are unchanged by proximity.
    let evidence = build_discriminate_evidence(
        &OracleStrength::Weak,
        &OracleKind::RelationalCheck,
        &ProbeFamily::Predicate,
        false,
        true,
    );
    assert!(evidence.summary.starts_with("Only relational oracle found"));
}

#[test]
fn oracle_family_matching_covers_family_specific_shapes() {
    assert!(oracle_matches_family(
        &ProbeFamily::ErrorPath,
        &oracle(
            "assert_matches!(result, Err(AuthError::RevokedToken));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::ErrorPath,
        &oracle(
            "assert!(result.is_err());",
            OracleKind::BroadError,
            OracleStrength::Weak
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::ErrorPath,
        &oracle(
            "assert!(matches!(result, Err(_)));",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::ErrorPath,
        &oracle(
            "assert_eq!(kind, Error::Denied);",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::SideEffect,
        &oracle(
            "mock.expect_send();",
            OracleKind::MockExpectation,
            OracleStrength::Medium
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::SideEffect,
        &oracle(
            "assert!(event.saved);",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::SideEffect,
        &oracle(
            "assert!(event.published);",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::FieldConstruction,
        &oracle(
            "assert_eq!(item.id, 3);",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(!oracle_matches_family(
        &ProbeFamily::FieldConstruction,
        &oracle(
            "assert!(3.14_f64 > 0.0_f64);",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    // #2904: a dot inside a string literal is not a field access.
    assert!(!oracle_matches_family(
        &ProbeFamily::FieldConstruction,
        &oracle(
            "assert_eq!(msg, \"error.timeout\");",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::FieldConstruction,
        &oracle(
            "assert_debug_snapshot!(item);",
            OracleKind::Snapshot,
            OracleStrength::Medium
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::Predicate,
        &oracle(
            "assert!(value >= 3);",
            OracleKind::RelationalCheck,
            OracleStrength::Weak
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::ReturnValue,
        &oracle(
            "assert_eq!(score(), 3);",
            OracleKind::ExactValue,
            OracleStrength::Strong
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::ReturnValue,
        &oracle(
            "score().unwrap();",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke
        )
    ));
    assert!(!oracle_matches_family(
        &ProbeFamily::ReturnValue,
        &oracle(
            "assert_custom(score());",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::CallDeletion,
        &oracle(
            "assert!(sent);",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::CallDeletion,
        &oracle(
            "expect_send_called();",
            OracleKind::Unknown,
            OracleStrength::Unknown
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::CallDeletion,
        &oracle(
            "mock.expect_send();",
            OracleKind::MockExpectation,
            OracleStrength::Medium
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::MatchArm,
        &oracle(
            "assert_matches!(kind, Ready);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong
        )
    ));
    assert!(oracle_matches_family(
        &ProbeFamily::MatchArm,
        &oracle(
            "assert_eq!(kind, Ready);",
            OracleKind::ExactValue,
            OracleStrength::Strong
        )
    ));
    assert!(!oracle_matches_family(
        &ProbeFamily::StaticUnknown,
        &oracle(
            "assert_eq!(value, 3);",
            OracleKind::ExactValue,
            OracleStrength::Strong
        )
    ));
}

#[test]
fn pin_strength_gate_keeps_exact_pins_strong_and_defers_bool_pins_to_owner_pin() {
    // RIPR-SPEC-0231 decision 4: a weak exact oracle never pins.
    assert!(!pin_strength_admits(&oracle(
        "assert_ne!(f(), Foo { a: 1 })",
        OracleKind::WholeObjectEquality,
        OracleStrength::Weak,
    )));
    assert!(!pin_strength_admits(&oracle(
        "assert_eq!(f(), 1)",
        OracleKind::ExactValue,
        OracleStrength::Medium,
    )));
    assert!(pin_strength_admits(&oracle(
        "assert_eq!(f(), 1)",
        OracleKind::ExactValue,
        OracleStrength::Strong,
    )));
    // RIPR-SPEC-0197: the bool-owner `assert!` pin keeps its weak
    // relational kind; `owner_pin` decides whether it pins.
    assert!(pin_strength_admits(&oracle(
        "assert!(!gate(9))",
        OracleKind::RelationalCheck,
        OracleStrength::Weak,
    )));
    // #6578: of the medium snapshots, only the inline and golden-file
    // expect-test comparisons the owner pin reads like `assert_eq!`.
    for text in [
        "expect![[\"w12\"]].assert_eq(&render(4));",
        "expect_file![\"w.txt\"].assert_eq(&render(4));",
    ] {
        assert!(
            pin_strength_admits(&oracle(text, OracleKind::Snapshot, OracleStrength::Medium)),
            "{text}"
        );
    }
    for text in [
        "insta::assert_snapshot!(render(4));",
        "expect![[\"w12\"]].assert_debug_eq(&render(4));",
        "expect_file![\"w.txt\"].assert_debug_eq(&render(4));",
    ] {
        assert!(
            !pin_strength_admits(&oracle(text, OracleKind::Snapshot, OracleStrength::Medium)),
            "{text}"
        );
    }
}

#[test]
fn probe_relative_oracle_strength_preserves_family_overrides() {
    let cases = [
        (
            ProbeFamily::ErrorPath,
            oracle("exact", OracleKind::ExactErrorVariant, OracleStrength::Weak),
            OracleStrength::Weak,
        ),
        (
            ProbeFamily::ErrorPath,
            oracle(
                "exact",
                OracleKind::ExactErrorVariant,
                OracleStrength::Medium,
            ),
            OracleStrength::Medium,
        ),
        (
            ProbeFamily::ErrorPath,
            oracle("broad", OracleKind::BroadError, OracleStrength::Weak),
            OracleStrength::Weak,
        ),
        (
            ProbeFamily::ErrorPath,
            oracle("smoke", OracleKind::SmokeOnly, OracleStrength::Strong),
            OracleStrength::Smoke,
        ),
        (
            ProbeFamily::ErrorPath,
            oracle("snapshot", OracleKind::Snapshot, OracleStrength::Medium),
            OracleStrength::Medium,
        ),
        (
            ProbeFamily::ReturnValue,
            oracle("exact", OracleKind::ExactValue, OracleStrength::Weak),
            OracleStrength::Weak,
        ),
        (
            ProbeFamily::ReturnValue,
            oracle("exact", OracleKind::ExactValue, OracleStrength::Medium),
            OracleStrength::Medium,
        ),
        (
            ProbeFamily::Predicate,
            oracle("snapshot", OracleKind::Snapshot, OracleStrength::Medium),
            OracleStrength::Medium,
        ),
        (
            ProbeFamily::FieldConstruction,
            oracle("smoke", OracleKind::SmokeOnly, OracleStrength::Strong),
            OracleStrength::Smoke,
        ),
        (
            ProbeFamily::MatchArm,
            oracle("unknown", OracleKind::Unknown, OracleStrength::Strong),
            OracleStrength::Unknown,
        ),
        (
            ProbeFamily::SideEffect,
            oracle("mock", OracleKind::MockExpectation, OracleStrength::Medium),
            OracleStrength::Medium,
        ),
        (
            ProbeFamily::SideEffect,
            oracle(
                "exact",
                OracleKind::WholeObjectEquality,
                OracleStrength::Weak,
            ),
            OracleStrength::Weak,
        ),
        (
            ProbeFamily::CallDeletion,
            oracle("rel", OracleKind::RelationalCheck, OracleStrength::Weak),
            OracleStrength::Weak,
        ),
        (
            ProbeFamily::CallDeletion,
            oracle("smoke", OracleKind::SmokeOnly, OracleStrength::Strong),
            OracleStrength::Smoke,
        ),
        (
            ProbeFamily::SideEffect,
            oracle(
                "exact_error",
                OracleKind::ExactErrorVariant,
                OracleStrength::Strong,
            ),
            OracleStrength::Medium,
        ),
        (
            ProbeFamily::SideEffect,
            oracle("snapshot", OracleKind::Snapshot, OracleStrength::Weak),
            OracleStrength::Weak,
        ),
        (
            ProbeFamily::SideEffect,
            oracle("unknown", OracleKind::Unknown, OracleStrength::Strong),
            OracleStrength::Unknown,
        ),
        (
            ProbeFamily::StaticUnknown,
            oracle("exact", OracleKind::ExactValue, OracleStrength::Strong),
            OracleStrength::Unknown,
        ),
    ];

    for (family, assertion, expected) in cases {
        assert_eq!(
            probe_relative_oracle_strength(&family, &assertion),
            expected
        );
    }
}

/// RIPR-SPEC-0231 rule 1 (#6670 review): the classifier keeps
/// `assert_ne!(build(), Config { retries: 9 })` at
/// `whole_object_equality` / weak, and the family override that gives
/// that kind strong credit for equality must not lift the inequality.
#[test]
fn probe_relative_oracle_strength_never_promotes_an_inequality() {
    let fact = |text: &str| {
        let classification = crate::analysis::rust_index::classify_assertion(text);
        oracle(text, classification.kind, classification.strength)
    };
    let inequality = fact("assert_ne!(build(), Config { retries: 9 });");
    let debug_inequality = fact("debug_assert_ne!(build(), Config { retries: 9 });");
    let equality = fact("assert_eq!(build(), Config { retries: 9 });");
    assert_eq!(inequality.kind, OracleKind::WholeObjectEquality);
    assert_eq!(inequality.strength, OracleStrength::Weak);
    assert_eq!(debug_inequality.kind, OracleKind::WholeObjectEquality);
    assert_eq!(debug_inequality.strength, OracleStrength::Weak);
    assert_eq!(equality.kind, OracleKind::WholeObjectEquality);
    assert_eq!(equality.strength, OracleStrength::Strong);
    for family in [
        ProbeFamily::ReturnValue,
        ProbeFamily::Predicate,
        ProbeFamily::FieldConstruction,
        ProbeFamily::SideEffect,
    ] {
        assert_eq!(
            probe_relative_oracle_strength(&family, &inequality),
            OracleStrength::Weak,
            "{family:?} lifted an inequality"
        );
        assert_eq!(
            probe_relative_oracle_strength(&family, &debug_inequality),
            OracleStrength::Weak,
            "{family:?} lifted a debug inequality"
        );
        assert_eq!(
            probe_relative_oracle_strength(&family, &equality),
            OracleStrength::Strong,
            "{family:?} lost equality's strong credit"
        );
    }
    // A family override may still lower an inequality.
    let smoke = oracle(
        "assert_ne!(run(), Config { retries: 9 });",
        OracleKind::SmokeOnly,
        OracleStrength::Weak,
    );
    assert_eq!(
        probe_relative_oracle_strength(&ProbeFamily::ReturnValue, &smoke),
        OracleStrength::Smoke
    );
}

fn owned_probe(family: ProbeFamily, expression: &str, owner: &str) -> Probe {
    Probe {
        owner: Some(SymbolId(format!("src/lib.rs::{owner}"))),
        ..probe(family, expression)
    }
}

fn probe(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new("src/lib.rs", 1, 1),
        owner: None,
        family,
        delta: DeltaKind::Value,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn test_with_assertions(name: &str, assertions: Vec<OracleFact>) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/value.rs"),
        start_line: 1,
        end_line: 3,
        body: "score();".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions,
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

/// #3700: a witness whose body binds the seam's callee (the shape the
/// wrapper-establishment rule keys on), with no captured call facts — the
/// lexical fallback in `body_contains_owner_call` must carry the binding.
fn test_with_body_assertions(name: &str, body: &str, assertions: Vec<OracleFact>) -> TestSummary {
    TestSummary {
        body: body.into(),
        ..test_with_assertions(name, assertions)
    }
}

fn oracle(text: &str, kind: OracleKind, strength: OracleStrength) -> OracleFact {
    OracleFact {
        line: 2,
        text: text.to_string(),
        kind,
        strength,
        observed_tokens: extract_identifier_tokens(text),
        ok_value_observed: None,
    }
}

/// A guarded Result-match oracle fact with an explicit Ok-arm
/// observation decision, mirroring what the extraction-side scanner
/// threads into the fact (#3731 observation authority).
fn guarded_oracle(text: &str, strength: OracleStrength, ok_value_observed: bool) -> OracleFact {
    OracleFact {
        line: 2,
        text: text.to_string(),
        kind: OracleKind::GuardedResultMatch,
        strength,
        observed_tokens: extract_identifier_tokens(text),
        ok_value_observed: Some(ok_value_observed),
    }
}

/// Reveal for one direct-call test, with the RIPR-SPEC-0228 assigned-field
/// read answer under the test's control (#14407).
fn reveal_with_assigned_field_read(
    probe: &Probe,
    test: &TestSummary,
    reason: RelationReason,
    assigned_field_observed: &dyn Fn(&TestSummary, &OracleFact) -> bool,
) -> (StageEvidence, StageEvidence) {
    let (observe, discriminate, _, _) = reveal_evidence_with_expression(
        probe,
        &probe.expression,
        &[(test, reason)],
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: false,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    (observe, discriminate)
}

/// #14407: `self.n = 1` read back as `c.n` after `c.reset()`. The field
/// name is too short to be a token match, so before the shared
/// RIPR-SPEC-0228 read rule was consulted the exact oracle stayed
/// `observation_unverified`.
#[test]
fn an_exact_read_of_the_assigned_field_confirms_a_short_field_write() {
    let probe = owned_probe(
        ProbeFamily::FieldConstruction,
        "self.n = 1",
        "impl Counter::reset",
    );
    let test = test_with_body_assertions(
        "reference",
        "fn reference() {\n    let mut c = probe::Counter { n: 5 };\n    c.reset();\n    assert_eq!(c.n, 1);\n}",
        vec![oracle(
            "assert_eq!(c.n, 1);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (observe, discriminate) =
        reveal_with_assigned_field_read(&probe, &test, RelationReason::DirectOwnerCall, &|_, _| {
            true
        });
    assert_eq!(observe.state, StageState::Yes, "{observe:?}");
    assert_eq!(discriminate.state, StageState::Yes, "{discriminate:?}");

    // The rule refusing (another binding, another field, a rewrite, a
    // default-like value) leaves the same oracle unconfirmed.
    let (_, refused) =
        reveal_with_assigned_field_read(&probe, &test, RelationReason::DirectOwnerCall, &|_, _| {
            false
        });
    assert_ne!(refused.state, StageState::Yes, "{refused:?}");
    assert!(
        refused.summary.contains("observation_unverified"),
        "{refused:?}"
    );

    // A name-only relation supplies no oracle, whatever the read rule says.
    let (_, name_only) = reveal_with_assigned_field_read(
        &probe,
        &test,
        RelationReason::WeakTokenSubstring,
        &|_, _| true,
    );
    assert_ne!(name_only.state, StageState::Yes, "{name_only:?}");

    // A `#[should_panic]` test passes when the values differ.
    let panicking = TestSummary {
        attrs: crate::analysis::facts::SharedFactSlice::from(vec!["#[should_panic]".to_string()]),
        ..test.clone()
    };
    let (_, panics) = reveal_with_assigned_field_read(
        &probe,
        &panicking,
        RelationReason::DirectOwnerCall,
        &|_, _| true,
    );
    assert_ne!(panics.state, StageState::Yes, "{panics:?}");
}

// --- #3709 producer-owned guarded Result match ---

/// A guarded Result match whose scrutinee directly calls the probe's
/// owner confirms observation even with zero changed-line token overlap.
#[test]
fn guarded_result_match_on_owner_confirms_observation_without_token_overlap() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        "expect_response",
    );
    let test = test_with_assertions(
        "validates_ready_response",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let (observe, discriminate, related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(observe.state, StageState::Yes);
    assert_eq!(discriminate.state, StageState::Yes, "{discriminate:?}");
    assert!(
        discriminate
            .summary
            .contains("guarded Result match over the changed owner's result"),
        "{discriminate:?}"
    );
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].oracle_kind, OracleKind::GuardedResultMatch);
}

/// The same oracle against a probe owned by a different function never
/// confirms observation: the binding is same-entity by name.
#[test]
fn guarded_result_match_on_wrong_owner_stays_unverified() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        "expect_response",
    );
    let test = test_with_assertions(
        "guards_a_different_helper",
        vec![guarded_oracle(
            "match other_helper(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let (_, discriminate, related) =
        reveal_evidence(&probe, &[(&test, RelationReason::SameTestFile)]);

    assert_eq!(discriminate.state, StageState::Weak, "{discriminate:?}");
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "wrong owner must not confirm: {discriminate:?}"
    );
    assert_eq!(related.len(), 1, "association is via single-assertion only");
}

/// A medium (type-pin) guarded match confirms observation but keeps the
/// seam below exposed: the error type is pinned, the variant is not.
#[test]
fn guarded_result_match_type_pin_keeps_discriminate_weak() {
    let probe = owned_probe(
        ProbeFamily::ErrorPath,
        "return Err(Box::new(ParseError::InvalidData { .. }));",
        "expect_response",
    );
    let test = test_with_assertions(
        "checks_error_type",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => .downcast_ref::<ParseError> }",
            OracleStrength::Medium,
            true,
        )],
    );
    let (observe, discriminate, _) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(observe.state, StageState::Yes);
    assert_eq!(discriminate.state, StageState::Weak, "{discriminate:?}");
    assert!(
        !matches!(discriminate.state, StageState::Yes),
        "a type-only pin must not read exposed"
    );
}

/// Effect families never take the producer-owned path: a changed call or
/// effect inside the owner need not flow through the matched result.
#[test]
fn guarded_result_match_does_not_credit_effect_families() {
    let probe = owned_probe(
        ProbeFamily::SideEffect,
        "audit_log.append(event);",
        "expect_response",
    );
    let test = test_with_assertions(
        "guards_result",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let (_, discriminate, _) = reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_ne!(
        discriminate.state,
        StageState::Yes,
        "effect families keep their own observers: {discriminate:?}"
    );
}

/// #3731 review: a guarded match pinning a SIBLING variant does not
/// confirm a probe whose changed expression constructs the exact
/// variant — the shared enum-qualifier token is not a specificity
/// signal, so the seam stays weakly exposed with an unverified
/// observation.
#[test]
fn guarded_result_match_sibling_variant_does_not_confirm() {
    let probe = owned_probe(
        ProbeFamily::ErrorPath,
        "return Err(ParseError::InvalidData);",
        "expect_response",
    );
    let test = test_with_assertions(
        "pins_a_sibling_variant",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::UnexpectedEof }",
            OracleStrength::Strong,
            true,
        )],
    );
    let (observe, discriminate, related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(observe.state, StageState::Yes, "the guard still observes");
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "a sibling-variant guard must not read exposed: {discriminate:?}"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "the sibling variant leaves observation unverified: {discriminate:?}"
    );
    assert_eq!(
        related.len(),
        1,
        "association survives; confirmation does not"
    );
}

/// Positive control for the sibling gate: the SAME guarded match
/// pinning the exact changed variant does confirm, through the
/// variant-gated owner binding.
#[test]
fn guarded_result_match_exact_variant_on_owner_confirms() {
    let probe = owned_probe(
        ProbeFamily::ErrorPath,
        "return Err(ParseError::InvalidData);",
        "expect_response",
    );
    let test = test_with_assertions(
        "pins_the_exact_variant",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
            OracleStrength::Strong,
            true,
        )],
    );
    let (_, discriminate, _) = reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "the exact-variant guard must confirm: {discriminate:?}"
    );
}

/// #3731 review: a qualified scrutinee sharing the owner's bare name
/// (`other_crate::expect_response`) never confirms the local owner —
/// reveal cannot resolve the qualified path's identity, so the
/// observation stays unverified.
#[test]
fn guarded_result_match_on_qualified_scrutinee_stays_unverified() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        "expect_response",
    );
    let test = test_with_assertions(
        "guards_a_qualified_same_named_callee",
        vec![guarded_oracle(
            "match other_crate::expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let (_, discriminate, _) = reveal_evidence(&probe, &[(&test, RelationReason::SameTestFile)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "a qualified scrutinee must not bind the owner: {discriminate:?}"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "the qualified-path observation stays unverified: {discriminate:?}"
    );
}

// --- #3731 observation authority (RIPR-SPEC-0175): Ok-arm observation ---

/// A return-value probe whose changed value is the SUCCESS payload is
/// not confirmed by a guarded-routing match with no Ok arm: the success
/// value flows into a trivial catch-all, so the test never observes a
/// change to it and the fact reports `ok_value_observed: Some(false)`.
#[test]
fn return_value_probe_routing_form_without_ok_arm_stays_unconfirmed() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "Ok(build_response(expected_id, trimmed.trim()))",
        "expect_response",
    );
    let test = test_with_assertions(
        "routes_the_result",
        vec![guarded_oracle(
            "match expect_response(..) { Err(..) => ParseError::InvalidData, _ => .. }",
            OracleStrength::Strong,
            false,
        )],
    );
    let (_, discriminate, related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "a routing form never observes the Ok payload: {discriminate:?}"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "the unobserved success value stays unverified: {discriminate:?}"
    );
    assert_eq!(
        related.len(),
        1,
        "association survives; confirmation does not"
    );
}

/// A payload-ignoring Ok arm (`Ok(_) => {}`) does not confirm a
/// success-payload return-value probe either: the synthesized text
/// keeps its `Ok(..) => ..` template (output-contract stability), so
/// the unobserving decision rides the fact's `ok_value_observed`.
#[test]
fn return_value_probe_payload_ignoring_ok_arm_stays_unconfirmed() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "Ok(build_response(expected_id, trimmed.trim()))",
        "expect_response",
    );
    let test = test_with_assertions(
        "ignores_the_payload",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
            OracleStrength::Strong,
            false,
        )],
    );
    let (_, discriminate, _) = reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "an Ok arm that ignores the payload never discriminates it: {discriminate:?}"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "the ignored payload stays unverified: {discriminate:?}"
    );
}

/// Positive control: the same probe against an OBSERVING Ok arm
/// (`Ok(v) => assert_eq!(v, 3)`) confirms through the producer-owned
/// binding — the fact reports `ok_value_observed: Some(true)`.
#[test]
fn return_value_probe_observing_ok_arm_confirms() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "Ok(build_response(expected_id, trimmed.trim()))",
        "expect_response",
    );
    let test = test_with_assertions(
        "asserts_the_payload",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
            OracleStrength::Strong,
            true,
        )],
    );
    let (_, discriminate, _) = reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "an observing Ok arm discriminates the success payload: {discriminate:?}"
    );
}

/// ErrorPath probes keep the existing behavior: the Err guard is the
/// discriminator there, so a non-observing Ok arm never blocks the
/// variant-gated confirmation.
#[test]
fn error_path_probe_is_independent_of_ok_arm_observation() {
    let probe = owned_probe(
        ProbeFamily::ErrorPath,
        "return Err(ParseError::InvalidData);",
        "expect_response",
    );
    let test = test_with_assertions(
        "pins_the_error_variant",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => ParseError::InvalidData }",
            OracleStrength::Strong,
            false,
        )],
    );
    let (_, discriminate, _) = reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "the Err guard discriminates regardless of the Ok arm: {discriminate:?}"
    );
}

/// A return-value probe on an exact Err CONSTRUCTION also keeps the
/// Err-guard discriminator (the pin names the changed variant): the
/// Ok-arm observation requirement applies only to success-payload
/// probes — the shape the guarded-routing positive fixture pins.
#[test]
fn return_value_probe_on_err_construction_is_independent_of_ok_arm_observation() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "return Err(ParseError::InvalidData);",
        "expect_response",
    );
    let test = test_with_assertions(
        "routes_the_error",
        vec![guarded_oracle(
            "match expect_response(..) { Err(..) => ParseError::InvalidData, _ => .. }",
            OracleStrength::Strong,
            false,
        )],
    );
    let (_, discriminate, _) = reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "the exact-variant pin discriminates the Err construction: {discriminate:?}"
    );
}

// --- #3731 review round 4 (F11): foreign same-name import defeat ---

/// The related test's file importing the owner callee's bare name from
/// a FOREIGN path (`use other_crate::expect_response;`) makes the bare
/// scrutinee binding ambiguous — the owner confirmation is refused and
/// the observation stays unverified.
#[test]
fn foreign_same_name_import_defeats_owner_confirmation() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        "expect_response",
    );
    let test = test_with_assertions(
        "guards_an_imported_same_named_callee",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let test_source = "use other_crate::expect_response;\n";
    let crate_names = std::collections::BTreeSet::new();
    let (_, discriminate, _, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[(&test, RelationReason::DirectOwnerCall)],
        &[],
        &|_test, callee| file_imports_foreign_callee_name(test_source, callee, &crate_names),
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "a foreign same-name import must defeat the owner binding: {discriminate:?}"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "the ambiguous binding leaves observation unverified: {discriminate:?}"
    );
}

/// Positive control: the same harness WITHOUT the import confirms —
/// and an OWN-CRATE import (the normal integration-test binding) does
/// not defeat, because it binds the owner's own export.
#[test]
fn no_import_or_own_crate_import_keeps_owner_confirmation() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        "expect_response",
    );
    let test = test_with_assertions(
        "guards_the_owner_directly",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let without_import = "";
    let own_crate_import = "use guarded_result_match::{ParseError, expect_response};\n";
    let own_crate_names: std::collections::BTreeSet<String> = ["guarded_result_match"]
        .into_iter()
        .map(str::to_string)
        .collect();

    let (_, discriminate, _, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[(&test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, callee| file_imports_foreign_callee_name(without_import, callee, &own_crate_names),
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "no import means no ambiguity: {discriminate:?}"
    );

    let (_, own_crate, _, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[(&test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, callee| file_imports_foreign_callee_name(own_crate_import, callee, &own_crate_names),
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_eq!(
        own_crate.state,
        StageState::Yes,
        "an own-crate import binds the owner's own export and must not defeat: {own_crate:?}"
    );
}

/// An aliased foreign import (`use other_crate::expect_response as
/// respond;`) binds the ALIAS, not the bare name, so the bare
/// scrutinee is unambiguous and the confirmation stands.
#[test]
fn aliased_foreign_import_does_not_defeat_owner_confirmation() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        "expect_response",
    );
    let test = test_with_assertions(
        "guards_the_owner_with_an_unrelated_alias_import",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let aliased_import = "use other_crate::expect_response as respond;\n";
    let crate_names = std::collections::BTreeSet::new();
    let (_, discriminate, _, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[(&test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, callee| file_imports_foreign_callee_name(aliased_import, callee, &crate_names),
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "an aliased import binds the alias, not the bare name: {discriminate:?}"
    );
}

/// F22 (#3731 review): a foreign import NESTED inside a test module —
/// the historical `mod tests { use other_crate::expect_response; .. }`
/// harness shape — defeats the owner confirmation too. Pre-fix the
/// scan read file-level `use` statements only, so the nested import
/// bypassed the defeat.
#[test]
fn nested_module_foreign_import_defeats_owner_confirmation() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        "expect_response",
    );
    let test = test_with_assertions(
        "guards_an_imported_same_named_callee_from_a_test_module",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let test_source = "mod tests {\n    use other_crate::expect_response;\n\n    #[test]\n    fn guards_the_result() {}\n}\n";
    let crate_names = std::collections::BTreeSet::new();
    let (_, discriminate, _, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[(&test, RelationReason::DirectOwnerCall)],
        &[],
        &|_test, callee| file_imports_foreign_callee_name(test_source, callee, &crate_names),
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "a module-nested foreign same-name import must defeat the owner binding: {discriminate:?}"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "the ambiguous binding leaves observation unverified: {discriminate:?}"
    );
}

/// F22 direct-scan controls on the same function: a nested import is
/// found at any depth, a function-local import counts, and text
/// without the keyword does not.
#[test]
fn foreign_callee_import_scan_covers_nested_and_local_use_declarations() {
    let crate_names = std::collections::BTreeSet::new();
    let nested = "mod tests {\n    use other_crate::expect_response;\n}\n";
    assert!(
        file_imports_foreign_callee_name(nested, "expect_response", &crate_names),
        "a module-nested foreign import must defeat"
    );
    let brace_list = "mod tests {\n    use other_crate::{setup, expect_response};\n}\n";
    assert!(
        file_imports_foreign_callee_name(brace_list, "expect_response", &crate_names),
        "a module-nested brace-list import must defeat"
    );
    let function_local = "fn t() {\n    use other_crate::expect_response;\n}\n";
    assert!(
        file_imports_foreign_callee_name(function_local, "expect_response", &crate_names),
        "a function-local foreign import must defeat"
    );
    let own_path = "mod tests {\n    use crate::expect_response;\n}\n";
    assert!(
        !file_imports_foreign_callee_name(own_path, "expect_response", &crate_names),
        "an own-crate nested import binds the owner and must not defeat"
    );
}

/// The run-scoped memo answers every (file, callee) query exactly as a
/// fresh scan of that file does, on the first (scanning) query and on
/// every later (cached) one, so sharing it across probes cannot change
/// a defeat.
#[test]
fn shared_file_use_statements_match_a_fresh_scan_for_every_callee() {
    let crate_names: std::collections::BTreeSet<String> =
        ["own_crate"].into_iter().map(str::to_string).collect();
    let files = [
        (
            "tests/foreign.rs",
            "// use comment_crate::setup;\nuse other_crate::{setup, expect_response};\n",
        ),
        (
            "tests/own.rs",
            "use own_crate::expect_response;\nfn t() {\n    use other_crate::teardown;\n}\n",
        ),
        (
            "tests/none.rs",
            "fn t() {\n    let text = \"use other_crate::expect_response;\";\n}\n",
        ),
    ];
    let callees = ["expect_response", "setup", "teardown", "absent", ""];
    let memo = FileUseStatements::default();
    for round in 0..2 {
        for (file, source) in files {
            for callee in callees {
                assert_eq!(
                    memo.imports_foreign_callee_name(
                        std::path::Path::new(file),
                        source,
                        callee,
                        &crate_names,
                    ),
                    file_imports_foreign_callee_name(source, callee, &crate_names),
                    "round {round}: {file} / {callee:?}"
                );
            }
        }
    }
    // The fixture exercises both answers, so agreement is not vacuous.
    assert!(memo.imports_foreign_callee_name(
        std::path::Path::new("tests/foreign.rs"),
        files[0].1,
        "setup",
        &crate_names,
    ));
    assert!(!memo.imports_foreign_callee_name(
        std::path::Path::new("tests/own.rs"),
        files[1].1,
        "expect_response",
        &crate_names,
    ));
}

/// F23 (#3731 review): the analyzed crate's own names include the
/// `[lib]` target name, and hyphenated package names normalize to
/// underscores in crate identifiers — an import through the
/// underscore form of a hyphenated package name binds the owner's own
/// export and must NOT defeat, while a foreign first segment still
/// does.
#[test]
fn own_lib_target_and_hyphen_normalized_names_do_not_defeat() {
    // Package `foo-bar` (hyphenated) whose lib target is `foo_bar`:
    // the integration-test binding `use foo_bar::expect_response;` is
    // the owner's own export on both spellings.
    let hyphenated_and_lib_names: std::collections::BTreeSet<String> = ["foo-bar", "foo_bar"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let import = "use foo_bar::expect_response;\n";
    assert!(
        !file_imports_foreign_callee_name(import, "expect_response", &hyphenated_and_lib_names),
        "an import through the crate's own lib-target name must not defeat"
    );
    // The normalization direction too: a raw hyphenated manifest name
    // admits its underscore crate identifier.
    let hyphenated_only: std::collections::BTreeSet<String> =
        ["foo-bar"].into_iter().map(str::to_string).collect();
    assert!(
        !file_imports_foreign_callee_name(import, "expect_response", &hyphenated_only),
        "a hyphenated own package name must admit its underscore identifier"
    );
    // A foreign first segment still defeats.
    let foreign_names: std::collections::BTreeSet<String> = ["unrelated_crate"]
        .into_iter()
        .map(str::to_string)
        .collect();
    assert!(
        file_imports_foreign_callee_name(import, "expect_response", &foreign_names),
        "a foreign first segment must still defeat"
    );
}

/// #7985: the shared gate (also read by the owner-pin callers) treats a
/// macro that may define the name as a rebind; an unrelated macro is not.
#[test]
fn foreign_glob_defeats_bare_callee_without_own_import() {
    let demo: std::collections::BTreeSet<String> =
        ["demo"].into_iter().map(str::to_string).collect();
    let glob = "use foreign_parser::*;\n";
    assert!(file_foreign_glob_defeats_bare_callee_name(
        glob,
        "parse_num",
        &demo
    ));
    let named = "use foreign_parser::parse_num;\n";
    assert!(!file_foreign_glob_defeats_bare_callee_name(
        named,
        "parse_num",
        &demo
    ));
    let own = "use foreign_parser::*;\nuse demo::parse_num;\n";
    assert!(!file_foreign_glob_defeats_bare_callee_name(
        own,
        "parse_num",
        &demo
    ));
    let own_glob = "use demo::*;\n";
    assert!(!file_foreign_glob_defeats_bare_callee_name(
        own_glob,
        "parse_num",
        &demo
    ));
    let renamed = "use foreign_parser::*;\nuse demo::parse_num as original;\n";
    assert!(file_foreign_glob_defeats_bare_callee_name(
        renamed,
        "parse_num",
        &demo
    ));
}

#[test]
fn macro_defined_same_name_is_a_foreign_rebind_for_every_gate_caller() {
    let crate_names = std::collections::BTreeSet::new();
    let defines = "macro_rules! fake {\n    () => { fn expect_response() {} };\n}\nfake!();\n";
    assert!(file_imports_foreign_callee_name(
        defines,
        "expect_response",
        &crate_names
    ));
    let unrelated = defines.replace("fn expect_response", "fn other_name");
    assert!(!file_imports_foreign_callee_name(
        &unrelated,
        "expect_response",
        &crate_names
    ));
}

/// #3731 review (G1): the cross-package same-name defeat threads
/// through the same per-test path as the import defeat — when the
/// test's own package defines the callee's name while the changed
/// owner lives in another package, the bare binding is ambiguous and
/// the confirmation is refused; without the defeat it stands.
#[test]
fn cross_package_same_name_defeat_blocks_owner_confirmation() {
    let probe = owned_probe(
        ProbeFamily::ReturnValue,
        "if trimmed != Some(expected_id.trim()).as_str() {",
        "expect_response",
    );
    let test = test_with_assertions(
        "guards_a_same_named_local_function",
        vec![guarded_oracle(
            "match expect_response(..) { Ok(..) => .., Err(..) => Some(ParseError::InvalidData { .. }) }",
            OracleStrength::Strong,
            true,
        )],
    );
    let (_, defeated, _, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[(&test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, _| false,
        &|_, _| true,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_eq!(
        defeated.state,
        StageState::Weak,
        "a same-named function in the test's own package must defeat the \
             bare binding: {defeated:?}"
    );
    assert!(
        defeated.summary.contains("observation_unverified"),
        "the ambiguous binding leaves observation unverified: {defeated:?}"
    );

    let (_, confirmed, _, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[(&test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_eq!(
        confirmed.state,
        StageState::Yes,
        "without a same-named local definition the confirmation stands: {confirmed:?}"
    );
}

// --- RIPR-SPEC-0093 arm-blind downgrade ---

/// A MatchArm probe whose expression has no extractable tokens (e.g. `None`
/// is filtered) and whose single related test has an ExactValue oracle for a
/// DIFFERENT arm must emit weakly_exposed with observation_unverified.
#[test]
fn match_arm_probe_without_token_match_downgrades_discriminate_to_weak() {
    // probe expression "None => 0," — None is filtered, 0 is not alpha
    let probe = probe(ProbeFamily::MatchArm, "None => 0,");
    let test = test_with_assertions(
        "some_arm_returns_incremented_value",
        vec![oracle(
            "assert_eq!(reason(Some(5)), 6);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(observe.state, StageState::Yes, "observe must still fire");
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "discriminate must be downgraded to Weak (observation_unverified)"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "summary must name the reason: got `{}`",
        discriminate.summary
    );
}

/// RIPR-SPEC-0040 builder override (#6613): the related test and its
/// assertion for the retry builder shapes, with the assertion on body
/// line 2 (file line 3).
fn builder_override_test(statement: &str, assertion: &str) -> TestSummary {
    test_with_body_assertions(
        "override_sets_attempts",
        &format!("fn override_sets_attempts() {{\n    {statement}\n    {assertion}\n}}"),
        vec![OracleFact {
            line: 3,
            ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
        }],
    )
}

fn builder_override_probe(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        owner: Some(SymbolId(
            "src/settings.rs::impl RetryBuilder::new".to_string(),
        )),
        ..probe(family, expression)
    }
}

/// RIPR-SPEC-0040 builder override (#6613): a struct literal, or one of
/// its field initializers, whose only confirming token is a field the
/// test overwrites on the owner's result (`.attempts(5)`) before reading
/// it does not reach the assertion, so the exact-value oracle cannot
/// read `exposed`.
#[test]
fn struct_literal_field_overridden_by_test_is_unverified() {
    let test = builder_override_test(
        "let retry = RetryBuilder::new().attempts(5).build();",
        "assert_eq!(retry.attempts, 5);",
    );
    for probe in [
        builder_override_probe(
            ProbeFamily::ReturnValue,
            "RetryBuilder { attempts: 4, delay_ms: 100 }",
        ),
        builder_override_probe(ProbeFamily::FieldConstruction, "attempts: 4"),
    ] {
        let (observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
        assert_eq!(observe.state, StageState::Yes, "{}", probe.expression);
        assert_eq!(discriminate.state, StageState::Weak, "{}", probe.expression);
        assert_eq!(discriminate.summary, BUILDER_OVERRIDE_UNOBSERVED_SUMMARY);
        assert!(discriminate.summary.contains("(observation_unverified)"));
    }
}

/// #10916: the diff moved one initializer of a returned struct literal.
/// An assertion on an untouched field (`url`, `retries`) observes nothing
/// the diff changed, so it cannot confirm the literal; one on the changed
/// field still can.
#[test]
fn untouched_field_assertion_does_not_confirm_a_partly_changed_literal() {
    let mut probe = builder_override_probe(
        ProbeFamily::ReturnValue,
        "RetryBuilder { attempts: 4, delay_ms: 100 }",
    );
    probe.before = Some("RetryBuilder { attempts: 3, delay_ms: 100 }".to_string());
    let untouched = builder_override_test(
        "let retry = RetryBuilder::new().build();",
        "assert_eq!(retry.delay_ms, 100);",
    );
    let (_, discriminate, _) =
        reveal_evidence(&probe, &[(&untouched, RelationReason::DirectOwnerCall)]);
    assert_ne!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
    let changed = builder_override_test(
        "let retry = RetryBuilder::new().build();",
        "assert_eq!(retry.attempts, 4);",
    );
    let (_, discriminate, _) =
        reveal_evidence(&probe, &[(&changed, RelationReason::DirectOwnerCall)]);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
    // Control: with no `before`, every field stays in play.
    probe.before = None;
    let (_, discriminate, _) =
        reveal_evidence(&probe, &[(&untouched, RelationReason::DirectOwnerCall)]);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
}

/// Controls for the builder override: reading the default with no
/// setter, a setter on another field, a discarded setter result, and a
/// setter inside an argument all still observe the changed literal.
#[test]
fn struct_literal_default_field_read_stays_exposed() {
    for (statement, assertion) in [
        (
            "let retry = RetryBuilder::new().build();",
            "assert_eq!(retry.attempts, 3);",
        ),
        (
            "let retry = RetryBuilder::new().delay_ms(5).build();",
            "assert_eq!(retry.attempts, 3);",
        ),
        (
            "let builder = RetryBuilder::new(); builder.with_attempts(5); let retry = builder.build();",
            "assert_eq!(retry.attempts, 3);",
        ),
        (
            "let retry = RetryBuilder::new().with_other(other.attempts(5)).build();",
            "assert_eq!(retry.attempts, 3);",
        ),
    ] {
        let test = builder_override_test(statement, assertion);
        for probe in [
            builder_override_probe(
                ProbeFamily::ReturnValue,
                "RetryBuilder { attempts: 4, delay_ms: 100 }",
            ),
            builder_override_probe(ProbeFamily::FieldConstruction, "attempts: 4"),
        ] {
            let (_observe, discriminate, _related) =
                reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
            assert_eq!(
                discriminate.state,
                StageState::Yes,
                "{statement} / {}: {}",
                probe.expression,
                discriminate.summary
            );
        }
    }
}

/// A MatchArm probe whose expression DOES have a token that appears in the
/// assertion text (token_match) must stay exposed (StageState::Yes).
#[test]
fn match_arm_probe_with_token_match_keeps_discriminate_yes() {
    // probe expression "Status::Idle => 0," — Idle and Status are extractable
    let probe = probe(ProbeFamily::MatchArm, "Status::Idle => 0,");
    let test = test_with_assertions(
        "idle_arm_returns_zero",
        vec![oracle(
            "assert_eq!(classify(Status::Idle), 0);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(observe.state, StageState::Yes);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "token_match on Idle must keep discriminate Yes (no over-correction)"
    );
}

/// A ReturnValue probe whose single related test has a family-matching assertion
/// but NO token referencing the changed expression must downgrade to Weak.
/// This inverts the former bug-locking test
/// `non_match_arm_probe_family_match_only_keeps_discriminate_yes`.
#[test]
fn return_value_family_match_only_without_token_downgrades_discriminate_to_weak() {
    // "value + 1" — tokens: ["value"] (len 5). Assertion "assert_eq!(compute(), 42);"
    // has no occurrence of "value", so has_token_match=false.
    let probe = probe(ProbeFamily::ReturnValue, "value + 1");
    let test = test_with_assertions(
        "returns_incremented",
        vec![oracle(
            "assert_eq!(compute(), 42);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "ReturnValue probe with no token_match must downgrade to Weak (observation_unverified)"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "summary must name the reason: got `{}`",
        discriminate.summary
    );
}

/// A ReturnValue probe whose assertion text CONTAINS a token from the probe
/// expression must stay exposed (StageState::Yes) — no over-correction.
#[test]
fn return_value_with_token_match_keeps_discriminate_yes() {
    // "score + 1" — tokens: ["score"] (len 5). Assertion contains "score".
    let probe = probe(ProbeFamily::ReturnValue, "score + 1");
    let test = test_with_assertions(
        "score_incremented",
        vec![oracle(
            "assert_eq!(score(), 6);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "ReturnValue probe with token_match must stay Yes (no over-correction)"
    );
}

/// A FieldConstruction probe whose single assertion has a dot (family_match)
/// but no token referencing the specific changed field must downgrade to Weak.
#[test]
fn field_construction_family_match_only_without_token_downgrades_to_weak() {
    // "priority: 3" — tokens: ["priority"] (len 8). Assertion "assert_eq!(item.id, 3);"
    // does not contain "priority".
    let probe = probe(ProbeFamily::FieldConstruction, "priority: 3");
    let test = test_with_assertions(
        "item_has_id",
        vec![oracle(
            "assert_eq!(item.id, 3);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "FieldConstruction probe with no token_match must downgrade to Weak"
    );
}

/// A FieldConstruction probe whose assertion references the exact changed field
/// must stay exposed (StageState::Yes).
#[test]
fn field_construction_with_token_match_keeps_discriminate_yes() {
    // "priority: 3" — tokens: ["priority"]. Assertion "assert_eq!(item.priority, 3);"
    // contains "priority".
    let probe = probe(ProbeFamily::FieldConstruction, "priority: 3");
    let test = test_with_assertions(
        "item_has_priority",
        vec![oracle(
            "assert_eq!(item.priority, 3);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "FieldConstruction probe with token_match on priority must stay Yes"
    );
}

/// A SideEffect probe whose single PLAIN assertion has neither a token
/// referencing the changed effect NOR an effect-observer kind (no mock,
/// snapshot, or whole-object) must emit observation_unverified. This is the
/// genuinely-blind case: the assertion only fired via the single-assertion
/// escape hatch.
#[test]
fn side_effect_plain_assertion_without_token_or_observer_emits_observation_unverified() {
    // "send_notification(user_id)" — tokens: ["send", "notification", "user"].
    // Assertion "assert!(ran);" contains none of those, and is not a mock,
    // snapshot, or whole-object observer.
    let probe = probe(ProbeFamily::SideEffect, "send_notification(user_id)");
    let test = test_with_assertions(
        "ran",
        vec![oracle(
            "assert!(ran);",
            OracleKind::Unknown,
            OracleStrength::Unknown,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "SideEffect probe with no token and no effect observer must downgrade to Weak"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "plain non-observing assertion must emit observation_unverified: got `{}`",
        discriminate.summary
    );
}

/// REGRESSION LOCK (#1216 second-pass): a SideEffect probe whose single
/// matched assertion is a genuine MOCK EXPECTATION that kind-matches the seam
/// but shares NO token with the probe expression must NOT emit
/// observation_unverified. The mock observes the effect; downgrading it to
/// observation_unverified would be a false weakening. (It may still be Weak
/// via the Medium-strength path, but never via observation_unverified.)
#[test]
fn side_effect_mock_observer_without_token_clears_observation_unverified() {
    // "send_notification(user_id)" — tokens: ["send", "notification", "user"].
    // Assertion "mock.verify();" shares no token but is a MockExpectation,
    // i.e. a genuine effect observer.
    let probe = probe(ProbeFamily::SideEffect, "send_notification(user_id)");
    let test = test_with_assertions(
        "notification_checked",
        vec![oracle(
            "mock.verify();",
            OracleKind::MockExpectation,
            OracleStrength::Medium,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "a genuine mock observer must clear observation_unverified even without a token: got `{}`",
        discriminate.summary
    );
}

/// REGRESSION LOCK (#1216 second-pass): a CallDeletion probe whose single
/// matched assertion is a whole-object equality (a genuine effect observer)
/// sharing no token must NOT emit observation_unverified. Whole-object
/// equality captures the resulting persisted state, so it observes the
/// effect even without naming the changed call token.
#[test]
fn call_deletion_whole_object_observer_without_token_clears_observation_unverified() {
    // "persist_audit(record)" — tokens: ["persist", "audit", "record"].
    // Assertion "assert_eq!(store, expected);" shares no token but is a
    // WholeObjectEquality effect observer (Strong).
    let probe = probe(ProbeFamily::CallDeletion, "persist_audit(record)");
    let test = test_with_assertions(
        "store_matches_expected",
        vec![oracle(
            "assert_eq!(store, expected);",
            OracleKind::WholeObjectEquality,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "a whole-object effect observer must clear observation_unverified even without a token: got `{}`",
        discriminate.summary
    );
}

#[test]
fn refused_implicit_kind_preserves_independent_token_confirmation() {
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        let probe = probe(family, "persist_audit(record)");
        let reaching = test_with_assertions("calls_owner", vec![]);
        for (text, expected) in [
            (
                "assert_eq!(persist_audit(record), expected);",
                StageState::Yes,
            ),
            ("assert_eq!(parsed, expected);", StageState::Weak),
        ] {
            let observer = test_with_assertions(
                "refused_implicit",
                vec![oracle(
                    text,
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            let (_, discriminate, _, _) = reveal_evidence_with_expression(
                &probe,
                &probe.expression,
                &[
                    (&reaching, RelationReason::DirectOwnerCall),
                    (&observer, RelationReason::SameTestFile),
                ],
                &[],
                &|_, _| false,
                &|_, _| false,
                &ReturnOracleAdmission {
                    only_untouched_parts_read: &|_, _| false,
                    recording_double_observed: &|_, _| false,
                    expected_operand_value: &|_, _| None,
                    call_cannot_store: &|_, _, _, _| None,
                    captured_log_exact_membership_confirms: &|_, _| false,
                    removed_exit_entered: &|_| false,
                    self_copy_comparison_admitted: &|_, _| false,
                    constructor_starts_empty: &|_, _, _| false,
                    owner_may_exit_before_probe: false,
                    owner_returns_value: true,
                    record_field_line: None,
                    owner_argument_names: &[],
                    getter_reads_key: &|_, _, _| None,
                    collection_argument_observed: &|_, _| false,
                    pushed_literal_observed: &|_, _| false,
                    assigned_field_observed: &|_, _| false,
                    written_field_missed: &|_, _| false,
                    out_parameter_read: &|_, _| None,
                    assertion_has_known_implicit_observer: &|_, _| Some(false),
                    owner_return_pin_required: false,
                    returned_closure_pin_required: false,
                    owner_is_free_function: false,
                    changed_line_reach: LineReach::Always,
                    chain_entry_calless: &[],
                    owner_return_pin: &|_, _| false,
                    agreeing_tuple_token_withhold: &|_, _| false,
                    tolerance_pins: &|_| Vec::new(),
                    fixture_receiver_pin: &|_, _| false,
                    wrapper_return_pin: &|_, _| false,
                    reached_tail_pin: &|_, _| false,
                    call_leaves_before_probe: &|_, _| false,
                    assertion_admitted: &|_, _| true,
                    sibling_exclusion_admitted: &|_, _| true,
                    equality_twin: &|_, _| None,
                    // The observer sibling may reach the owner (#9167).
                    proximity_may_reach_owner: &|_| true,
                    proximity_calls_owner_reaching: &|_| false,
                    assertion_pins_other_function: &|_, _| false,
                    assertion_reads_other_receiver_method: &|_, _| false,
                    parse_result_unobserved: &|_, _| false,
                    closed_constant_call: &|_, _, _| false,
                    arm_float_change: None,
                    owner_parameters: &[],
                    arm_result_variants_shared: &[],
                    owner_value_helper_ignores_argument: &|_, _| false,
                    asserted_operand_collapses_change: &|_, _| false,
                    asserted_operand_separates_change: &|_, _| false,
                    expected_reaches_owner: &|_, _| false,
                    equality_may_hold_on_both: &|_, _| false,
                    effect_state_carried: &|_, _| EffectObservation::Possible,
                    reach_only: &|_| false,
                    setter_writes_field: &|_, _, _| false,
                    getter_reads_field: &|_, _, _| false,
                    callee_bodies: &|_| Vec::new(),
                },
                None,
            );
            assert_eq!(discriminate.state, expected, "{}", discriminate.summary);
        }
    }
}

#[test]
fn sibling_effect_kind_cannot_confirm_beside_owner_caller() {
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        let probe = probe(family, "persist_audit(record)");
        let reaching = test_with_assertions("calls_owner", vec![]);
        let sibling = test_with_assertions(
            "parser_only",
            vec![oracle(
                "assert_eq!(parsed, expected);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        for reason in [RelationReason::SameTestFile, RelationReason::SameModule] {
            // The sibling may reach the owner (#9167).
            let (_, discriminate, related) = reveal_evidence_proximity_reach(
                &probe,
                &[
                    (&reaching, RelationReason::DirectOwnerCall),
                    (&sibling, reason),
                ],
                &|_| true,
            );
            assert_eq!(
                discriminate.state,
                StageState::Weak,
                "{}",
                discriminate.summary
            );
            assert!(related.iter().any(
                |r| r.name == "parser_only" && r.oracle_kind == OracleKind::WholeObjectEquality
            ));
        }
        // A dispatch witness belongs only to the test that carries it.
        let observer = test_with_assertions("implicit_observer", sibling.assertions.clone());
        let (_, implicit, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&observer, RelationReason::SameTestFile),
                (&sibling, RelationReason::SameTestFile),
            ],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                only_untouched_parts_read: &|_, _| false,
                recording_double_observed: &|_, _| false,
                expected_operand_value: &|_, _| None,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
                removed_exit_entered: &|_| false,
                self_copy_comparison_admitted: &|_, _| false,
                constructor_starts_empty: &|_, _, _| false,
                owner_may_exit_before_probe: false,
                owner_returns_value: true,
                record_field_line: None,
                owner_argument_names: &[],
                getter_reads_key: &|_, _, _| None,
                collection_argument_observed: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                written_field_missed: &|_, _| false,
                returned_closure_pin_required: false,
                out_parameter_read: &|_, _| None,
                owner_return_pin_required: false,
                owner_is_free_function: false,
                changed_line_reach: LineReach::Always,
                chain_entry_calless: &[],
                owner_return_pin: &|_, _| false,
                agreeing_tuple_token_withhold: &|_, _| false,
                tolerance_pins: &|_| Vec::new(),
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                call_leaves_before_probe: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|test, _| {
                    (test.name == "implicit_observer").then_some(true)
                },
                sibling_exclusion_admitted: &|_, _| true,
                equality_twin: &|_, _| None,
                proximity_may_reach_owner: &|_| true,
                proximity_calls_owner_reaching: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                assertion_reads_other_receiver_method: &|_, _| false,
                parse_result_unobserved: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                arm_float_change: None,
                owner_parameters: &[],
                arm_result_variants_shared: &[],
                owner_value_helper_ignores_argument: &|_, _| false,
                asserted_operand_collapses_change: &|_, _| false,
                asserted_operand_separates_change: &|_, _| false,
                expected_reaches_owner: &|_, _| false,
                equality_may_hold_on_both: &|_, _| false,
                effect_state_carried: &|_, _| EffectObservation::Possible,
                reach_only: &|_| false,
                setter_writes_field: &|_, _, _| false,
                getter_reads_field: &|_, _, _| false,
                callee_bodies: &|_| Vec::new(),
            },
            None,
        );
        assert_eq!(implicit.state, StageState::Yes);
        // A solitary proximity observer retains the prior reading.
        let (_, alone, _) = reveal_evidence(&probe, &[(&sibling, RelationReason::SameTestFile)]);
        assert_eq!(alone.state, StageState::Yes);
        // Direct/helper relations confirm without a shared token.
        for reason in [
            RelationReason::DirectOwnerCall,
            RelationReason::HelperOwnerCall,
        ] {
            let (_, direct, _) = reveal_evidence(
                &probe,
                &[
                    (&reaching, RelationReason::DirectOwnerCall),
                    (&sibling, reason),
                ],
            );
            assert_eq!(direct.state, StageState::Yes);
        }
        // Actual token confirmation remains independent of kind.
        let token = test_with_assertions(
            "effect_named",
            vec![oracle(
                "assert_eq!(persist_audit(record), expected);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (_, confirmed, _) = reveal_evidence_proximity_reach(
            &probe,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&token, RelationReason::SameTestFile),
            ],
            &|_| true,
        );
        assert_eq!(confirmed.state, StageState::Yes);
        // The established opaque-macro allowance remains explicit.
        let mut opaque = sibling.clone();
        opaque.body = "fixture_setup!();".into();
        let (_, allowed, _) = reveal_evidence(
            &probe,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&opaque, RelationReason::SameTestFile),
            ],
        );
        assert_eq!(allowed.state, StageState::Yes);
    }
}

/// RIPR-SPEC-0094 Part D (#7046 review): when the effect carrier refuses
/// a whole-object equality, the effect-observer branch withholds the
/// confirmation; a token match still confirms on its own.
#[test]
fn a_refused_effect_carrier_withholds_only_the_whole_object_observer() {
    let probe = probe(ProbeFamily::CallDeletion, "persist_audit(record)");
    let reveal = |kind: OracleKind, text: &str, carried: bool| {
        let test = test_with_assertions(
            "store_matches_expected",
            vec![oracle(text, kind, OracleStrength::Strong)],
        );
        let carried = move |_: &TestSummary, _: &OracleFact| {
            if carried {
                EffectObservation::Possible
            } else {
                EffectObservation::Unconfirmed
            }
        };
        reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[(&test, RelationReason::DirectOwnerCall)],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                only_untouched_parts_read: &|_, _| false,
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                owner_is_free_function: false,
                changed_line_reach: LineReach::Always,
                chain_entry_calless: &[],
                owner_return_pin: &|_, _| false,
                agreeing_tuple_token_withhold: &|_, _| false,
                tolerance_pins: &|_| Vec::new(),
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                call_leaves_before_probe: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                equality_twin: &|_, _| None,
                proximity_may_reach_owner: &|_| false,
                proximity_calls_owner_reaching: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                assertion_reads_other_receiver_method: &|_, _| false,
                parse_result_unobserved: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                arm_float_change: None,
                owner_parameters: &[],
                arm_result_variants_shared: &[],
                owner_value_helper_ignores_argument: &|_, _| false,
                asserted_operand_collapses_change: &|_, _| false,
                asserted_operand_separates_change: &|_, _| false,
                expected_reaches_owner: &|_, _| false,
                equality_may_hold_on_both: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &carried,
                reach_only: &|_| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                written_field_missed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                callee_bodies: &|_| Vec::new(),
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
                removed_exit_entered: &|_| false,
                self_copy_comparison_admitted: &|_, _| false,
            },
            None,
        )
        .1
        .summary
    };
    let whole = "assert_eq!(store, expected);";
    assert!(
        !reveal(OracleKind::WholeObjectEquality, whole, true).contains("observation_unverified")
    );
    assert!(
        reveal(OracleKind::WholeObjectEquality, whole, false).contains("observation_unverified")
    );
    // A token match confirms without the effect-observer branch.
    assert!(
        !reveal(
            OracleKind::WholeObjectEquality,
            "assert_eq!(persist_audit(record), expected);",
            false,
        )
        .contains("observation_unverified")
    );
}

/// A VALUE family (ReturnValue) must NOT treat a mock/whole-object as an
/// observation confirmation — only a token_match confirms value families.
/// This guards against the effect-family relaxation leaking into value
/// families (the point of #1200/#1216: an ExactValue/whole-object oracle
/// does not kind-match a value seam's specific sub-expression).
#[test]
fn return_value_whole_object_without_token_still_emits_observation_unverified() {
    // "base * SCALE" — tokens: ["base", "SCALE"]. Assertion
    // "assert_eq!(result, expected);" is WholeObjectEquality but shares no
    // token; for a VALUE family this must NOT clear observation_unverified.
    let probe = probe(ProbeFamily::ReturnValue, "base * SCALE");
    let test = test_with_assertions(
        "result_matches_expected",
        vec![oracle(
            "assert_eq!(result, expected);",
            OracleKind::WholeObjectEquality,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "ReturnValue (value family) with no token must stay observation_unverified"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "value family must not be cleared by an effect-observer kind: got `{}`",
        discriminate.summary
    );
}

/// A SideEffect probe whose assertion references a specific token from the
/// changed expression must not be downgraded by observation_unverified.
#[test]
fn side_effect_with_token_match_keeps_discriminate_not_unverified() {
    // "emit_payment_event(tx)" — tokens: ["emit_payment_event", "tx"] but
    // only "emit_payment_event" (len > 3, well, len 17) would match.
    // Assertion "mock.expect_emit_payment_event();" contains "emit_payment_event".
    let probe = probe(ProbeFamily::SideEffect, "emit_payment_event(tx)");
    let test = test_with_assertions(
        "payment_event_emitted",
        vec![oracle(
            "mock.expect_emit_payment_event();",
            OracleKind::MockExpectation,
            OracleStrength::Medium,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    // MockExpectation yields OracleStrength::Medium → StageState::Weak via
    // the existing Medium oracle path, NOT via observation_unverified.
    // The key invariant: observation_unverified must NOT fire when there IS
    // a token_match — so the summary must not contain "observation_unverified".
    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "token-matched SideEffect must not emit observation_unverified: got `{}`",
        discriminate.summary
    );
}

/// A CallDeletion probe whose single assertion fires family_match via
/// `text.contains("assert")` but contains no token from the changed call
/// expression must downgrade to Weak.
#[test]
fn call_deletion_family_match_only_without_token_downgrades_to_weak() {
    // "log_audit_event(record)" — tokens: ["audit", "event", "record"] (all len > 3).
    // Assertion "assert!(result.is_ok());" does not contain any of those.
    let probe = probe(ProbeFamily::CallDeletion, "log_audit_event(record)");
    let test = test_with_assertions(
        "result_ok",
        vec![oracle(
            "assert!(result.is_ok());",
            OracleKind::BroadError,
            OracleStrength::Weak,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "CallDeletion probe with no token_match must downgrade to Weak"
    );
}

/// A CallDeletion probe whose assertion text contains the full call token
/// must not be downgraded by observation_unverified.
#[test]
fn call_deletion_with_token_match_does_not_emit_observation_unverified() {
    // "log_audit_event(record)" — tokens: ["log_audit_event", "record"].
    // Assertion "assert!(log_audit_event());" contains
    // "log_audit_event" as a whole-word match (#2397: the word-boundary
    // check correctly distinguishes `log_audit_event` from a different
    // identifier like `log_audit_event_was_called`).
    let probe = probe(ProbeFamily::CallDeletion, "log_audit_event(record)");
    let test = test_with_assertions(
        "audit_event_logged",
        vec![oracle(
            "assert!(log_audit_event());",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "token-matched CallDeletion must not emit observation_unverified: got `{}`",
        discriminate.summary
    );
}

/// MatchArm: type-blind token match — `Mode::Warm` assertion must NOT clear
/// observation_unverified for a `Mode::Frozen` probe (Part B regression lock).
#[test]
fn match_arm_sibling_qualifier_does_not_clear_observation_unverified() {
    // probe expression "Mode::Frozen => -1," — tokens: ["Mode", "Frozen"].
    // Assertion "assert_eq!(classify(Mode::Warm), 1);" contains "Mode" (len 4)
    // but NOT "Frozen" (the variant token). With variant-scoped token_match,
    // "Mode" alone must not clear observation_unverified.
    let probe = probe(ProbeFamily::MatchArm, "Mode::Frozen => -1,");
    let test = test_with_assertions(
        "warm_arm_returns_one",
        vec![oracle(
            "assert_eq!(classify(Mode::Warm), 1);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "Mode::Warm assertion must not confirm Mode::Frozen arm (sibling-qualifier hole)"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "summary must name the reason: got `{}`",
        discriminate.summary
    );
}

/// #11552: a same-file test that makes an unindexed call (`.unwrap()`)
/// may run the owner by name, so it kept the arm confirmation #6297
/// withholds. Its assertion pinning a different indexed function's result
/// (`tb.reduce(..)`) is that function's variant, not the owner's.
#[test]
fn match_arm_proximity_test_pinning_another_function_cannot_confirm() {
    let probe = probe(
        ProbeFamily::MatchArm,
        "Reduction::Over(extra) => extra < 10,",
    );
    let reaching = test_with_assertions(
        "consume_small",
        vec![oracle(
            "assert!(consume(5));",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let sibling = test_with_assertions(
        "reduce_over",
        vec![oracle(
            "assert_eq!(reduce(107), Reduction::Over(7));",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let related = [
        (&reaching, RelationReason::DirectOwnerCall),
        (&sibling, RelationReason::SameTestFile),
    ];
    let (_, may_reach, _) =
        reveal_evidence_proximity_reach_pinning(&probe, &related, &|_| true, &|_, assertion| {
            assertion.text.contains("reduce(")
        });
    assert_eq!(may_reach.state, StageState::Weak, "{}", may_reach.summary);
    assert_eq!(may_reach.summary, PROXIMITY_CONFIRMATION_WITHHELD);

    // Without the pin the unindexed-call allowance still confirms.
    let (_, unpinned, _) =
        reveal_evidence_proximity_reach_pinning(&probe, &related, &|_| true, &|_, _| false);
    assert_eq!(unpinned.state, StageState::Yes, "{}", unpinned.summary);
}

/// #6297: a same-file test that names the arm's variant through another
/// function cannot confirm the arm while a test that calls the owner is
/// related, so editing that same-file test cannot move the verdict.
#[test]
fn match_arm_proximity_test_cannot_confirm_beside_reaching_test() {
    let probe = probe(ProbeFamily::MatchArm, "Unit::Fortnight => 1_209_600,");
    let reaching = test_with_assertions(
        "seconds_total",
        vec![oracle(
            "assert_eq!(total, 1_814_400);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let token_matches = |assertion: &str| {
        test_with_assertions(
            "from_str_fortnight",
            vec![oracle(
                assertion,
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        )
    };
    let naming =
        token_matches(r#"assert!(matches!(Unit::from_str("fortnight"), Ok(Unit::Fortnight)));"#);
    let not_naming = token_matches(
        r#"assert_eq!(Unit::from_str("fortnight").map(|u| u == Unit::Week), Ok(false));"#,
    );

    let (_, with_token, _) = reveal_evidence(
        &probe,
        &[
            (&reaching, RelationReason::DirectOwnerCall),
            (&naming, RelationReason::SameTestFile),
        ],
    );
    let (_, without_token, _) = reveal_evidence(
        &probe,
        &[
            (&reaching, RelationReason::DirectOwnerCall),
            (&not_naming, RelationReason::SameTestFile),
        ],
    );

    assert_eq!(with_token.state, StageState::Weak, "{}", with_token.summary);
    assert_eq!(with_token.state, without_token.state);
    assert_eq!(with_token.summary, without_token.summary);
    // The summary must not claim that no assertion names the arm while the
    // same-file test names `Unit::Fortnight`; it says why that test cannot
    // confirm. Without a proximity test the generic summary stays.
    assert_eq!(with_token.summary, PROXIMITY_CONFIRMATION_WITHHELD);
    let (_, reaching_only, _) =
        reveal_evidence(&probe, &[(&reaching, RelationReason::DirectOwnerCall)]);
    assert_eq!(reaching_only.state, StageState::Weak);
    assert_ne!(reaching_only.summary, PROXIMITY_CONFIRMATION_WITHHELD);

    // Alone, the same-file test still confirms: proximity keeps crediting
    // when no related test reaches the owner by a call.
    let (_, alone, _) = reveal_evidence(&probe, &[(&naming, RelationReason::SameTestFile)]);
    assert_eq!(alone.state, StageState::Yes, "{}", alone.summary);

    // A seam callee call runs the callee, not the owner, so it does not
    // withhold the same-file confirmation either.
    let (_, beside_seam, _) = reveal_evidence(
        &probe,
        &[
            (&reaching, RelationReason::SeamCalleeCall),
            (&naming, RelationReason::SameTestFile),
        ],
    );
    assert_eq!(
        beside_seam.state,
        StageState::Yes,
        "{}",
        beside_seam.summary
    );

    // A same-file test that may run the owner (it calls a public wrapper
    // of `seconds`) keeps confirming beside the reaching test.
    let (_, may_reach, _, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[
            (&reaching, RelationReason::DirectOwnerCall),
            (&naming, RelationReason::SameTestFile),
        ],
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|test| test.name == "from_str_fortnight",
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_eq!(may_reach.state, StageState::Yes, "{}", may_reach.summary);
}

/// #7063: an exact error variant is shared by every function returning
/// that enum, so a same-file pin of another function's
/// `Err(PayError::Limit)` cannot confirm this owner's
/// `return Err(PayError::Limit)` while a test that calls the owner is
/// related. Alone, the same-file test still confirms, as for #6297.
#[test]
fn error_variant_proximity_test_cannot_confirm_beside_reaching_test() {
    let reaching = test_with_assertions(
        "a_small_deposit_is_accepted",
        vec![oracle(
            "assert_eq!(deposit_cap(100), Ok(100));",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let other_owner = test_with_assertions(
        "a_large_refund_hits_the_limit",
        vec![oracle(
            "assert!(matches!(refund(20_000), Err(PayError::Limit)));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    for (family, expression) in [
        (ProbeFamily::ErrorPath, "return Err(PayError::Limit);"),
        (
            ProbeFamily::ErrorPath,
            "return Err::<i64, PayError>(PayError::Limit);",
        ),
        (
            ProbeFamily::ReturnValue,
            "return Err::<i64, PayError>(PayError::Limit);",
        ),
        (
            ProbeFamily::ErrorPath,
            "let v = amount.checked_mul(2).ok_or(PayError::Limit)?;",
        ),
    ] {
        let probe = probe(family, expression);
        let (_, beside, _) = reveal_evidence(
            &probe,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&other_owner, RelationReason::SameTestFile),
            ],
        );
        assert_ne!(
            beside.state,
            StageState::Yes,
            "{expression}: {}",
            beside.summary
        );
        assert_eq!(
            beside.summary, PROXIMITY_VARIANT_CONFIRMATION_WITHHELD,
            "{expression}"
        );
        let (_, alone, _) =
            reveal_evidence(&probe, &[(&other_owner, RelationReason::SameTestFile)]);
        assert_eq!(
            alone.state,
            StageState::Yes,
            "{expression}: {}",
            alone.summary
        );

        // A same-file test that may run the owner keeps confirming.
        let (_, may_reach, _, _) = reveal_evidence_with_expression(
            &probe,
            &probe.expression,
            &[
                (&reaching, RelationReason::DirectOwnerCall),
                (&other_owner, RelationReason::SameTestFile),
            ],
            &[],
            &|_, _| false,
            &|_, _| false,
            &ReturnOracleAdmission {
                only_untouched_parts_read: &|_, _| false,
                recording_double_observed: &|_, _| false,
                owner_return_pin_required: false,
                returned_closure_pin_required: false,
                owner_is_free_function: false,
                changed_line_reach: LineReach::Always,
                chain_entry_calless: &[],
                owner_return_pin: &|_, _| false,
                agreeing_tuple_token_withhold: &|_, _| false,
                tolerance_pins: &|_| Vec::new(),
                fixture_receiver_pin: &|_, _| false,
                wrapper_return_pin: &|_, _| false,
                reached_tail_pin: &|_, _| false,
                call_leaves_before_probe: &|_, _| false,
                assertion_admitted: &|_, _| true,
                assertion_has_known_implicit_observer: &|_, _| None,
                sibling_exclusion_admitted: &|_, _| true,
                equality_twin: &|_, _| None,
                proximity_may_reach_owner: &|test| test.name == "a_large_refund_hits_the_limit",
                proximity_calls_owner_reaching: &|_| false,
                assertion_pins_other_function: &|_, _| false,
                assertion_reads_other_receiver_method: &|_, _| false,
                parse_result_unobserved: &|_, _| false,
                closed_constant_call: &|_, _, _| false,
                arm_float_change: None,
                owner_parameters: &[],
                arm_result_variants_shared: &[],
                owner_value_helper_ignores_argument: &|_, _| false,
                asserted_operand_collapses_change: &|_, _| false,
                asserted_operand_separates_change: &|_, _| false,
                expected_reaches_owner: &|_, _| false,
                equality_may_hold_on_both: &|_, _| false,
                expected_operand_value: &|_, _| None,
                effect_state_carried: &|_, _| EffectObservation::Possible,
                reach_only: &|_| false,
                setter_writes_field: &|_, _, _| true,
                collection_argument_observed: &|_, _| false,
                pushed_literal_observed: &|_, _| false,
                assigned_field_observed: &|_, _| false,
                written_field_missed: &|_, _| false,
                out_parameter_read: &|_, _| None,
                getter_reads_field: &|_, _, _| false,
                callee_bodies: &|_| Vec::new(),
                getter_reads_key: &|_, _, _| None,
                owner_argument_names: &[],
                owner_returns_value: true,
                record_field_line: None,
                owner_may_exit_before_probe: false,
                constructor_starts_empty: &|_, _, _| false,
                call_cannot_store: &|_, _, _, _| None,
                captured_log_exact_membership_confirms: &|_, _| false,
                removed_exit_entered: &|_| false,
                self_copy_comparison_admitted: &|_, _| false,
            },
            None,
        );
        assert_eq!(
            may_reach.state,
            StageState::Yes,
            "{expression}: {}",
            may_reach.summary
        );
    }

    // A change confined to the payload line of a multiline turbofish
    // leaves only `PayError::Limit,` in the probe expression; the guard
    // reads the enclosing constructor from the analysis expression.
    let payload_probe = probe(ProbeFamily::ErrorPath, "PayError::Limit,");
    let (_, payload_beside, _, _) = reveal_evidence_with_expression(
        &payload_probe,
        "return Err::<i64, PayError>(\n    PayError::Limit,\n);",
        &[
            (&reaching, RelationReason::DirectOwnerCall),
            (&other_owner, RelationReason::SameTestFile),
        ],
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    assert_ne!(
        payload_beside.state,
        StageState::Yes,
        "{}",
        payload_beside.summary
    );
    assert_eq!(
        payload_beside.summary,
        PROXIMITY_VARIANT_CONFIRMATION_WITHHELD
    );

    // A custom `MyErr::<E>(E::X)` constructor names no `Result::Err`
    // variant, so the guard does not apply to it.
    let custom_probe = probe(
        ProbeFamily::ReturnValue,
        "return MyErr::<PayError>(PayError::Limit);",
    );
    let (_, custom_beside, _) = reveal_evidence(
        &custom_probe,
        &[
            (&reaching, RelationReason::DirectOwnerCall),
            (&other_owner, RelationReason::SameTestFile),
        ],
    );
    assert_ne!(
        custom_beside.summary,
        PROXIMITY_VARIANT_CONFIRMATION_WITHHELD
    );

    // A return value that names no error variant keeps the #4486
    // same-file credit beside a reaching test.
    let ok_probe = probe(ProbeFamily::ReturnValue, "return Ok(amount + 1);");
    let same_file_ok = test_with_assertions(
        "refund_adds_one",
        vec![oracle(
            "assert_eq!(refund(1), Ok(amount + 1));",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_, ok_beside, _) = reveal_evidence_proximity_reach(
        &ok_probe,
        &[
            (&reaching, RelationReason::DirectOwnerCall),
            (&same_file_ok, RelationReason::SameTestFile),
        ],
        &|_| true,
    );
    assert_ne!(ok_beside.summary, PROXIMITY_VARIANT_CONFIRMATION_WITHHELD);
    assert_eq!(ok_beside.state, StageState::Yes, "{}", ok_beside.summary);
}

/// #18943: a same-file test that may reach the owner through an unindexed call
/// still credits strength, but its shared constant name (`MIB`) does not
/// confirm that the assertion observes the owner's result beside a test that
/// calls the owner. A lower-case shared name keeps the #4486 credit, and the
/// owner-calling test keeps its own.
#[test]
fn proximity_test_constant_token_cannot_confirm_a_return_value_beside_a_reaching_test() {
    let probe = probe(ProbeFamily::ReturnValue, "self.0 >= MIB");
    let smoke = test_with_assertions("smoke", Vec::new());
    let constant = test_with_assertions(
        "mib_constant",
        vec![oracle(
            "assert_eq!(units.len() as u64 * MIB, 2_097_152);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_, beside, _) = reveal_evidence_proximity_reach(
        &probe,
        &[
            (&smoke, RelationReason::DirectOwnerCall),
            (&constant, RelationReason::SameTestFile),
        ],
        &|_| true,
    );
    assert_ne!(beside.state, StageState::Yes, "{}", beside.summary);
    assert_eq!(beside.summary, PROXIMITY_TOKEN_CONFIRMATION_WITHHELD);
    // With no owner-calling test the established reading is unchanged.
    let (_, alone, _) = reveal_evidence_proximity_reach(
        &probe,
        &[(&constant, RelationReason::SameTestFile)],
        &|_| true,
    );
    assert_eq!(alone.state, StageState::Yes, "{}", alone.summary);
    // The owner-calling test's own constant assertion keeps its credit.
    let (_, called, _) = reveal_evidence(&probe, &[(&constant, RelationReason::DirectOwnerCall)]);
    assert_eq!(called.state, StageState::Yes, "{}", called.summary);
}

/// #18943: the withholding is narrow. A qualified spelling of the constant is
/// still the constant; a lower-case shared name, an opaque-macro body on
/// either side keep their established credit.
#[test]
fn proximity_constant_token_withholding_covers_qualified_names_and_keeps_its_exemptions() {
    let probe = probe(ProbeFamily::ReturnValue, "self.0 >= MIB");
    let smoke = test_with_assertions("smoke", Vec::new());
    let strong = |text: &str| vec![oracle(text, OracleKind::ExactValue, OracleStrength::Strong)];
    for text in [
        "assert_eq!(units.len() as u64 * Self::MIB, 2_097_152);",
        "assert_eq!(units.len() as u64 * Size::MIB, 2_097_152);",
    ] {
        let constant = test_with_assertions("mib_constant", strong(text));
        let (_, beside, _) = reveal_evidence_proximity_reach(
            &probe,
            &[
                (&smoke, RelationReason::DirectOwnerCall),
                (&constant, RelationReason::SameTestFile),
            ],
            &|_| true,
        );
        assert_ne!(beside.state, StageState::Yes, "{text}: {}", beside.summary);
        assert_eq!(beside.summary, PROXIMITY_TOKEN_CONFIRMATION_WITHHELD);
    }
    // A lower-case shared token is not constant-like: same-file credit as before.
    let lower_probe = probe_named_lower();
    let lower = test_with_assertions(
        "lower",
        strong("assert_eq!(units.len() as u64 * limit, 2);"),
    );
    let (_, lower_beside, _) = reveal_evidence_proximity_reach(
        &lower_probe,
        &[
            (&smoke, RelationReason::DirectOwnerCall),
            (&lower, RelationReason::SameTestFile),
        ],
        &|_| true,
    );
    assert_eq!(
        lower_beside.state,
        StageState::Yes,
        "{}",
        lower_beside.summary
    );
    // An opaque macro in the proximity test's body may expand to an owner call.
    let constant_assertion = "assert_eq!(units.len() as u64 * MIB, 2_097_152);";
    let opaque = test_with_body_assertions(
        "opaque_constant",
        "run_cases!(units);",
        strong(constant_assertion),
    );
    let (_, opaque_beside, _) = reveal_evidence_proximity_reach(
        &probe,
        &[
            (&smoke, RelationReason::DirectOwnerCall),
            (&opaque, RelationReason::SameTestFile),
        ],
        &|_| true,
    );
    assert_eq!(
        opaque_beside.state,
        StageState::Yes,
        "{}",
        opaque_beside.summary
    );
    // So may an opaque macro in the owner-reaching test.
    let macro_reaching =
        test_with_body_assertions("macro_reaching", "check_owner!(4);", Vec::new());
    let constant = test_with_assertions("mib_constant", strong(constant_assertion));
    let (_, macro_beside, _) = reveal_evidence_proximity_reach(
        &probe,
        &[
            (&macro_reaching, RelationReason::DirectOwnerCall),
            (&constant, RelationReason::SameTestFile),
        ],
        &|_| true,
    );
    assert_eq!(
        macro_beside.state,
        StageState::Yes,
        "{}",
        macro_beside.summary
    );
}

/// #19151: the repo reading of the constant-name withholding. Only an
/// assertion whose shared names are all constant-like is refused; the owner's
/// own parameters do not confirm, any other shared name keeps the credit, and
/// an assertion sharing nothing is not this rule's to refuse.
#[test]
fn assertion_shares_only_constant_names_reads_the_shared_names() {
    let parameters = vec!["count".to_string()];
    let shares = |expression: &str, assertion: &str| {
        assertion_shares_only_constant_names(expression, assertion, &parameters)
    };
    assert!(shares(
        "self.0 >= MIB",
        "assert_eq!(units.len() as u64 * MIB, 2_097_152);"
    ));
    assert!(shares(
        "Size(count * MIB)",
        "assert_eq!(count * Self::MIB, 2_097_152);"
    ));
    // A shared type name is not constant-like and keeps the credit, as in
    // `ripr check` (#18943: a documented limit).
    assert!(!shares(
        "Size(count * MIB)",
        "assert_eq!(count * Size::MIB, 2_097_152);"
    ));
    // A non-constant name the owner does not bind confirms.
    assert!(!shares(
        "self.limit >= MIB",
        "assert_eq!(units.limit * MIB, 2_097_152);"
    ));
    // Nothing shared: not a constant-name tie.
    assert!(!shares("self.0 >= MIB", "assert_eq!(units.len(), 2);"));
    // A constant of one or two characters is the same tie (#19151 review).
    assert!(shares(
        "Size(count * MB)",
        "assert_eq!(units.len() as u64 * MB, 2_097_152);"
    ));
    // A short lower-case name is not a constant and is not read at all.
    assert!(!shares("Size(count * kb)", "assert_eq!(kb * 2, 2048);"));
}

/// #19539: the compared operands are read for an assertion macro written with
/// the standard-library path or another delimiter, never the message.
#[test]
fn return_confirmation_operands_read_path_and_delimiter_spellings() {
    let operands = |text: &str| return_confirmation_operands(text);
    for text in [
        "assert_eq!(a, b, \"Size\");",
        "std::assert_eq!(a, b, \"Size\");",
        "core::assert_eq!(a, b, \"Size\");",
        "::std::assert_eq!(a, b, \"Size\");",
        "assert_eq![a, b, \"Size\"];",
        "assert_eq!{a, b, \"Size\"}",
        "std::assert_eq! [a, b, \"Size\"];",
    ] {
        let read = operands(text).unwrap_or_default();
        assert!(
            read.contains('a') && read.contains('b') && !read.contains("Size"),
            "{text} read {read:?}"
        );
    }
    // A macro under another path, or a non-assertion, is not read.
    for text in [
        "other::assert_eq!(a, b);",
        "my_assert_eq!(a, b);",
        "std::println!(\"{}\", a);",
        "std::assert_eq(a, b);",
        "let x = std::assert_eq!(a, b);",
    ] {
        assert_eq!(operands(text), None, "{text}");
    }
    let parameters = vec!["count".to_string()];
    // The message is not an operand: only `MIB` is shared.
    assert!(assertion_shares_only_constant_names(
        "Size(count * MIB)",
        "std::assert_eq!(units.len() as u64 * MIB, 2_097_152, \"Size conversion\");",
        &parameters
    ));
    // An operand that names the type still keeps the credit.
    assert!(!assertion_shares_only_constant_names(
        "Size(count * MIB)",
        "std::assert_eq!(Size(units.len() as u64 * MIB).0, 2_097_152);",
        &parameters
    ));
    // A constant named only in the message or format arguments is still the
    // constant tie (#19539); a type name there is not an operand tie.
    for text in [
        "assert_eq!(units.len(), 2, \"MIB units\");",
        "std::assert_eq!(units.len(), 2, \"MIB units\");",
        "assert_eq![units.len(), 2, \"MIB units\"];",
        "assert_eq!{units.len(), 2, \"MIB units\"}",
        "std::assert_eq!(units.len(), 2, \"{}\", MIB);",
        "std::assert!(units.len() > 0, \"MIB units\");",
        "core::assert_ne!(units.len(), 0, \"MIB\");",
        "std::assert_eq!(units.len(), 2, \"Size MIB\");",
    ] {
        assert!(
            assertion_shares_only_constant_names("Size(count * MIB)", text, &parameters),
            "{text}"
        );
    }
    // The type named only in the message, with no constant, ties nothing.
    assert!(!assertion_shares_only_constant_names(
        "Size(count * MIB)",
        "std::assert_eq!(units.len(), 2, \"Size\");",
        &parameters
    ));
}

fn probe_named_lower() -> Probe {
    probe(ProbeFamily::ReturnValue, "self.0 >= limit")
}

/// #9167: beside a test that calls the owner, a same-file test that cannot
/// reach the owner supplies no observation or oracle for any value
/// family; one that may reach it, or an opaque-macro body, keeps crediting.
#[test]
fn unrelated_proximity_test_supplies_no_oracle_beside_a_reaching_test() {
    let reaching = test_with_assertions("make_smoke", Vec::new());
    let unrelated = test_with_assertions(
        "other_test",
        vec![oracle(
            "assert_eq!(other(1), 2);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    for family in [
        ProbeFamily::ReturnValue,
        ProbeFamily::FieldConstruction,
        ProbeFamily::Predicate,
    ] {
        let probe = probe(family, "input + 2");
        let related = [
            (&reaching, RelationReason::DirectOwnerCall),
            (&unrelated, RelationReason::SameTestFile),
        ];
        let (observe, discriminate, rows) =
            reveal_evidence_proximity_reach(&probe, &related, &|_| false);
        assert_eq!(observe.state, StageState::No, "{}", observe.summary);
        assert_ne!(discriminate.state, StageState::Yes);
        assert!(
            rows.iter().any(
                |row| row.name == "other_test" && row.miss == Some(RelatedTestMiss::NoCallPath)
            ),
            "the unrelated assertion stays visible and uncredited: {rows:?}"
        );
        let (observe, _, _) = reveal_evidence_proximity_reach(&probe, &related, &|_| true);
        assert_eq!(observe.state, StageState::Yes, "{}", observe.summary);
        // Without a reaching test the proximity oracle keeps its reading.
        let (observe, _, _) = reveal_evidence_proximity_reach(
            &probe,
            &[(&unrelated, RelationReason::SameTestFile)],
            &|_| false,
        );
        assert_eq!(observe.state, StageState::Yes, "{}", observe.summary);
    }
    let ret_probe = probe(ProbeFamily::ReturnValue, "input + 2");
    let strong = || {
        vec![oracle(
            "assert_eq!(other(1), 2);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )]
    };
    // An opaque macro in the proximity test's body may expand to an owner
    // call, so it keeps crediting.
    let opaque = test_with_body_assertions("opaque", "run_cases!(other, 1);", strong());
    let (observe, _, _) = reveal_evidence_proximity_reach(
        &ret_probe,
        &[
            (&reaching, RelationReason::DirectOwnerCall),
            (&opaque, RelationReason::SameTestFile),
        ],
        &|_| false,
    );
    assert_eq!(observe.state, StageState::Yes, "{}", observe.summary);
    // An owner-reaching test whose assertion sits in an unreadable macro
    // may carry the oracle itself, so a sibling's oracle stays credited.
    let macro_reaching =
        test_with_body_assertions("macro_reaching", "assert_rate!(owner(4), 12);", Vec::new());
    let unrelated_sibling = test_with_assertions("unrelated_sibling", strong());
    let (observe, _, _) = reveal_evidence_proximity_reach(
        &ret_probe,
        &[
            (&macro_reaching, RelationReason::DirectOwnerCall),
            (&unrelated_sibling, RelationReason::SameTestFile),
        ],
        &|_| false,
    );
    assert_eq!(observe.state, StageState::Yes, "{}", observe.summary);
    // The same rule covers a same-module relation.
    let module_test = test_with_assertions("module_test", strong());
    let related = [
        (&reaching, RelationReason::DirectOwnerCall),
        (&module_test, RelationReason::SameModule),
    ];
    let (observe, _, _) = reveal_evidence_proximity_reach(&ret_probe, &related, &|_| false);
    assert_eq!(observe.state, StageState::No, "{}", observe.summary);
    // Shared-variant probes keep their own confirmation-withheld path:
    // the proximity strength is still credited (not `no_call_path`).
    let arm = probe(ProbeFamily::MatchArm, "Mode::Frozen => -1,");
    let (_, _, rows) = reveal_evidence_proximity_reach(
        &arm,
        &[
            (&reaching, RelationReason::DirectOwnerCall),
            (&unrelated, RelationReason::SameTestFile),
        ],
        &|_| false,
    );
    assert!(
        rows.iter()
            .all(|row| row.miss != Some(RelatedTestMiss::NoCallPath)),
        "{rows:?}"
    );
}

/// MatchArm: assertion containing the specific VARIANT token confirms the arm.
#[test]
fn match_arm_variant_token_match_keeps_discriminate_yes() {
    // probe expression "Mode::Frozen => -1," — variant "Frozen" appears in assertion.
    let probe = probe(ProbeFamily::MatchArm, "Mode::Frozen => -1,");
    let test = test_with_assertions(
        "frozen_arm_returns_minus_one",
        vec![oracle(
            "assert_eq!(classify(Mode::Frozen), -1);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "Frozen variant in assertion must confirm observation (no over-correction)"
    );
}

// --- Predicate must NOT be affected; ErrorPath now requires token/variant confirmation ---

/// Predicate probes do not require token confirmation and must not be
/// affected by the observation_unverified logic. The exemption covers
/// assertions that read a runtime value (`value` here); a constant of
/// another pure function is dropped before matching (#15476, next test).
#[test]
fn predicate_probe_family_match_only_keeps_discriminate_yes() {
    let probe = probe(ProbeFamily::Predicate, "x > 0");
    let test = test_with_assertions(
        "check_positive",
        vec![oracle(
            "assert!(value >= 3);",
            OracleKind::RelationalCheck,
            OracleStrength::Weak,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    // RelationalCheck → OracleStrength::Weak → StageState::Weak, but NOT
    // via observation_unverified.
    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "Predicate probe must not emit observation_unverified: got `{}`",
        discriminate.summary
    );
}

/// #15476: the token-confirmation exemption above does not let a
/// constant credit a predicate. An unconditional assertion that compares
/// only a closed pure function's call on literal arguments
/// (`assert_eq!(label(0), "zero")`) is dropped like `assert!(true)`, so a
/// test that merely calls the owner observes nothing. The same assertion
/// keeps its credit when the callee is not vouched closed.
#[test]
fn predicate_probe_credits_no_constant_of_another_pure_function() {
    let probe = probe(ProbeFamily::Predicate, "total > 200");
    let test = test_with_body_assertions(
        "smoke",
        "fn smoke() {\n    let _ = discount(50);\n    assert_eq!(label(0), \"zero\");\n}",
        vec![OracleFact {
            line: 3,
            ..oracle(
                "assert_eq!(label(0), \"zero\");",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )
        }],
    );
    let related = [(&test, RelationReason::DirectOwnerCall)];
    let (observe, discriminate, rows) =
        reveal_evidence_closed_constant(&probe, &related, &|_, _, path| path == "label");
    assert_eq!(observe.state, StageState::No, "{}", observe.summary);
    assert_eq!(
        discriminate.state,
        StageState::No,
        "{}",
        discriminate.summary
    );
    assert_eq!(
        rows.first().and_then(|row| row.miss),
        Some(RelatedTestMiss::AssertionNotObserving)
    );
    let (observe, discriminate, _) =
        reveal_evidence_closed_constant(&probe, &related, &|_, _, _| false);
    assert_eq!(observe.state, StageState::Yes);
    assert_eq!(discriminate.state, StageState::Yes);
}

/// #15476: only a test tied to the owner by a reach relation drops a
/// closed constant. The same test related only by file or module
/// proximity, or only by name, keeps its earlier reading even when the
/// callee is vouched closed.
#[test]
fn closed_constant_drop_needs_a_reach_relation() {
    let probe = probe(ProbeFamily::Predicate, "total > 200");
    let test = test_with_body_assertions(
        "smoke",
        "fn smoke() {\n    let _ = discount(50);\n    assert_eq!(label(0), \"zero\");\n}",
        vec![OracleFact {
            line: 3,
            ..oracle(
                "assert_eq!(label(0), \"zero\");",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )
        }],
    );
    for reason in [RelationReason::SameTestFile, RelationReason::SameModule] {
        let (observe, _, _) =
            reveal_evidence_closed_constant(&probe, &[(&test, reason)], &|_, _, path| {
                path == "label"
            });
        assert_eq!(observe.state, StageState::Yes, "{reason:?}");
    }
}

// --- RIPR-SPEC-0107: ErrorPath now requires variant/token confirmation ---

/// RIPR-SPEC-0107 Control A (REPRO): an ErrorPath probe with ONLY a broad
/// `is_err()` oracle and a sibling `ExactValue` result (no variant-pinning
/// oracle) must downgrade to `weakly_exposed` via `observation_unverified`.
/// This is the fake-clean being fixed: the sibling oracle cannot confirm the
/// changed error variant is specifically observed.
#[test]
fn error_path_broad_oracle_only_downgrades_discriminate_to_weak() {
    let probe = probe(ProbeFamily::ErrorPath, "Err(AuthError::RevokedToken)");
    let test = test_with_assertions(
        "revoked_token_fails",
        vec![oracle(
            "assert!(result.is_err());",
            OracleKind::BroadError,
            OracleStrength::Weak,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "ErrorPath probe with only a broad is_err() oracle must downgrade to Weak (observation_unverified)"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "broad is_err() must emit observation_unverified for ErrorPath: got `{}`",
        discriminate.summary
    );
}

/// RIPR-SPEC-0107 Control A continued: an ErrorPath probe with a sibling
/// `ExactValue` oracle (no variant token in assertion) must also downgrade.
/// An `assert_eq!(validate_or_default(""), "guest")` oracle credits the
/// happy-path return value, not the error variant — it must NOT promote
/// the error_path seam to `exposed`.
#[test]
fn error_path_sibling_exact_value_oracle_downgrades_discriminate_to_weak() {
    let probe = probe(ProbeFamily::ErrorPath, "Err(ParseError::TooLong(len))");
    let test = test_with_assertions(
        "default_value_returned",
        vec![oracle(
            "assert_eq!(validate_or_default(\"\"), \"guest\");",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "ErrorPath probe with a sibling ExactValue oracle (no variant token) must downgrade to Weak"
    );
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "sibling ExactValue oracle must emit observation_unverified for ErrorPath: got `{}`",
        discriminate.summary
    );
}

/// RIPR-SPEC-0107 Control B (MUST-NOT-OVER-CORRECT): an ErrorPath probe
/// backed by a real variant-pinning oracle (`assert_eq!(err, ParseError::TooLong(12))`)
/// must STAY `exposed`. The RIPR-SPEC-0106/#1252 variant-credit path sets
/// `has_token_match=true` for a genuine `ExactErrorVariant` oracle whose
/// text contains the probe's specific variant token, clearing
/// `observation_unverified`.
#[test]
fn error_path_exact_variant_oracle_keeps_discriminate_yes() {
    // Probe: Err(ParseError::TooLong(len)) — variant token "TooLong".
    // Assertion: assert_eq!(err, ParseError::TooLong(12)) — contains "TooLong".
    // #7063: the change replaced the variant (`Empty` -> `TooLong`), so a
    // variant pin sees it; a payload-only change needs the whole-value pin
    // (`a_payload_change_needs_the_whole_value_owner_pin`).
    let probe = Probe {
        before: Some("Err(ParseError::Empty)".to_string()),
        ..probe(ProbeFamily::ErrorPath, "Err(ParseError::TooLong(len))")
    };
    let test = test_with_assertions(
        "too_long_error_pinned",
        vec![oracle(
            "assert_eq!(err, ParseError::TooLong(12));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "ErrorPath probe with a genuine variant-pinning ExactErrorVariant oracle must stay exposed (no over-correction)"
    );
    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "variant-confirmed oracle must NOT emit observation_unverified: got `{}`",
        discriminate.summary
    );
    // Repo mode has no old text: the change may sit only in the payload,
    // so the same equality confirms through the owner-return pin alone.
    let unknown_before = Probe {
        before: None,
        ..probe.clone()
    };
    assert_eq!(
        discriminate_with_owner_pin(&unknown_before, &unknown_before.expression, &test, true).state,
        StageState::Yes
    );
    assert_ne!(
        discriminate_with_owner_pin(&unknown_before, &unknown_before.expression, &test, false)
            .state,
        StageState::Yes
    );
}

/// PR #6786 review blocker: an `exact_value` `assert!(matches!(e,
/// Sibling))` (the line-level fact inside a match arm) shares only the
/// enum qualifier with a changed `Err(PayError::Insufficient)`. It must
/// not confirm the changed error path for any variant-carrying family;
/// the exact-variant spelling of the same assertion still does.
#[test]
fn sibling_variant_exact_value_pin_cannot_confirm_a_changed_error_variant() {
    let sibling = test_with_assertions(
        "limit_is_pinned",
        vec![oracle(
            "assert!(matches!(e, PayError::Limit))",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let exact = test_with_assertions(
        "insufficient_is_pinned",
        vec![oracle(
            "assert!(matches!(e, PayError::Insufficient))",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    for family in [
        ProbeFamily::ErrorPath,
        ProbeFamily::ReturnValue,
        ProbeFamily::FieldConstruction,
    ] {
        let probe = probe(family.clone(), "return Err(PayError::Insufficient);");
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&sibling, RelationReason::DirectOwnerCall)]);
        assert_ne!(
            discriminate.state,
            StageState::Yes,
            "{family:?}: a PayError::Limit pin must not discriminate PayError::Insufficient: {}",
            discriminate.summary
        );
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&exact, RelationReason::DirectOwnerCall)]);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{family:?}: the exact-variant pin stays the positive control: {}",
            discriminate.summary
        );
    }
}

/// #6695 fallback (`error_path_variant_path` → `question_mark_error_variant`
/// through `changed_error_variant`): an `ok_or_else(|| Variant)?` line has
/// no `Err(` construction, so without the fallback it carried no variant
/// identity and a sibling `ExactErrorVariant` pin confirmed it through
/// the shared `CodeError` qualifier.
#[test]
fn ok_or_question_mark_line_carries_its_variant_into_the_sibling_gate() {
    const LINE: &str = "let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;";
    assert_eq!(
        error_path_variant_path(LINE).as_deref(),
        Some("CodeError::NotDigit")
    );
    assert_eq!(
        error_path_variant_path("let d = digit(c).ok_or(CodeError::NotDigit)?;").as_deref(),
        Some("CodeError::NotDigit")
    );
    assert_eq!(
        error_path_variant_path("let d = digit(c).ok_or(CodeError::NotDigit);"),
        None
    );
    let probe = probe(ProbeFamily::ErrorPath, LINE);
    let sibling = test_with_assertions(
        "too_long_is_pinned",
        vec![oracle(
            "assert_eq!(err, CodeError::TooLong);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&sibling, RelationReason::DirectOwnerCall)]);
    assert_ne!(
        discriminate.state,
        StageState::Yes,
        "a CodeError::TooLong pin must not discriminate the ok_or NotDigit line: {}",
        discriminate.summary
    );
    let exact = test_with_assertions(
        "not_digit_is_pinned",
        vec![oracle(
            "assert_eq!(err, CodeError::NotDigit);",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&exact, RelationReason::DirectOwnerCall)]);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "the exact NotDigit pin stays the positive control: {}",
        discriminate.summary
    );
}

#[test]
fn names_only_sibling_variants_requires_a_sibling_path_and_no_changed_path() {
    let check = |text| names_only_sibling_variants(text, "PayError", "Insufficient");
    assert!(check("assert!(matches!(e, PayError::Limit))"));
    assert!(check("assert_eq!(e, crate::PayError :: Limit)"));
    // The changed variant named through the qualifier is never a sibling pin.
    assert!(!check("assert!(matches!(e, PayError::Insufficient))"));
    assert!(!check(
        "assert!(matches!(e, PayError::Limit | PayError::Insufficient))"
    ));
    // No qualified path: not decided by this gate.
    assert!(!check("assert_eq!(withdraw(1, 2).is_err(), true)"));
    assert!(!check("assert!(matches!(e, Limit))"));
    // A longer identifier sharing the qualifier's suffix is not the enum.
    assert!(!check("assert!(matches!(e, OtherPayError::Limit))"));
    // Message text is masked.
    assert!(!check("assert!(e.is_err(), \"PayError::Limit expected\")"));
}

#[test]
fn error_path_parser_context_cannot_replace_emitted_probe_variant() {
    // #7063: the change replaced the variant (`Empty` -> `TooLong`), so a
    // variant pin sees it; a payload-only change needs the whole-value pin
    // (`a_payload_change_needs_the_whole_value_owner_pin`).
    let probe = Probe {
        before: Some("Err(ParseError::Empty)".to_string()),
        ..probe(ProbeFamily::ErrorPath, "Err(ParseError::TooLong(len))")
    };
    let test = test_with_assertions(
        "too_long_is_exact",
        vec![oracle(
            "assert_eq!(err, ParseError::TooLong(12));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );

    let (_observe, discriminate, _related, _) = reveal_evidence_with_expression(
        &probe,
        "Err(ParseError::SiblingVariant)",
        &[(&test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters: &[],
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: &|_, _| false,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: &|_, _| None,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "the emitted exact variant remains authoritative when parser context resolves a sibling"
    );
    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "variant fallback must preserve exact-error confirmation: got `{}`",
        discriminate.summary
    );
    // With no old text the emitted variant confirms only through the
    // owner-return pin.
    let unknown_before = Probe {
        before: None,
        ..probe.clone()
    };
    assert_eq!(
        discriminate_with_owner_pin(
            &unknown_before,
            "Err(ParseError::SiblingVariant)",
            &test,
            true
        )
        .state,
        StageState::Yes
    );
    assert_ne!(
        discriminate_with_owner_pin(
            &unknown_before,
            "Err(ParseError::SiblingVariant)",
            &test,
            false
        )
        .state,
        StageState::Yes
    );
}

/// RIPR-SPEC-0107 Control B continued: `matches!(err, ParseError::TooLong(_))`
/// also pins the variant token and must keep the seam `exposed`.
#[test]
fn error_path_matches_variant_oracle_keeps_discriminate_yes() {
    // #7063: the change replaced the variant (`Empty` -> `TooLong`), so a
    // variant pin sees it; a payload-only change needs the whole-value pin
    // (`a_payload_change_needs_the_whole_value_owner_pin`).
    let probe = Probe {
        before: Some("Err(ParseError::Empty)".to_string()),
        ..probe(ProbeFamily::ErrorPath, "Err(ParseError::TooLong(len))")
    };
    let test = test_with_assertions(
        "too_long_error_matches",
        vec![oracle(
            "assert!(matches!(err, ParseError::TooLong(_)));",
            OracleKind::ExactErrorVariant,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);

    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "ErrorPath probe with a matches! variant oracle must stay exposed"
    );
    // #7063: the same `matches!` cannot see a change confined to the
    // payload (`TooLong(len - 1)` -> `TooLong(len)`).
    let payload_only = Probe {
        before: Some("Err(ParseError::TooLong(len - 1))".to_string()),
        ..probe.clone()
    };
    let (_observe, payload_discriminate, _related) =
        reveal_evidence(&payload_only, &[(&test, RelationReason::DirectOwnerCall)]);
    assert_ne!(
        payload_discriminate.state,
        StageState::Yes,
        "a variant-only matches! must not confirm a payload-only change"
    );
}

/// RIPR-SPEC-0107 Control C (CROSS-SURFACE / IS-EFFECT-FAMILY guard):
/// `is_effect_family` must return false for `ErrorPath`, ensuring that a
/// mock/snapshot cannot clear `observation_unverified` for an error seam.
/// Only a genuine variant-pinning oracle may confirm it.
#[test]
fn error_path_is_not_effect_family() {
    assert!(
        !is_effect_family(&ProbeFamily::ErrorPath),
        "ErrorPath must not be classified as an effect family (mocks must not clear observation_unverified)"
    );
}

// ── Short-token word-boundary matching (#2397) ───────────────────────────

#[test]
fn whole_word_match_accepts_short_token_in_field_access() {
    assert!(contains_as_whole_word("assert_eq!(result.id, 42)", "id"));
}

#[test]
fn whole_word_match_accepts_short_token_in_equality() {
    assert!(contains_as_whole_word("assert!(id == 42)", "id"));
}

#[test]
fn whole_word_match_rejects_short_token_as_substring() {
    // The anti-substring property: `id` must NOT match inside `provider`
    // or `middle`. This is what the old `> 3` gate tried to protect
    // against — word-boundary matching achieves it without filtering by
    // length.
    assert!(!contains_as_whole_word("provider", "id"));
    assert!(!contains_as_whole_word("middle", "id"));
    assert!(!contains_as_whole_word("candidate", "id"));
}

#[test]
fn whole_word_match_accepts_long_token() {
    // Long tokens that matched under the old gate still match.
    assert!(contains_as_whole_word(
        "assert_eq!(priority, high)",
        "priority"
    ));
}

#[test]
fn whole_word_match_rejects_empty_token() {
    assert!(!contains_as_whole_word("anything", ""));
}

#[test]
fn whole_word_match_steps_past_non_ascii_token_without_panicking() {
    // A rejected first occurrence of a token that starts with a
    // multibyte char (`new_заказ`) must advance by that char's width,
    // not one byte, or the next `find` slices inside the char.
    assert!(!contains_as_whole_word(
        "assert_eq!(total(new_заказ), 3);",
        "заказ"
    ));
    assert!(contains_as_whole_word("new_заказ + заказ", "заказ"));
}

#[test]
fn mutating_collection_a_while_asserting_b_stays_unverified() {
    let probe = probe(ProbeFamily::SideEffect, "items.push(5)");
    for (name, assertions) in [
        (
            "wrong_collection",
            vec![oracle(
                "assert_eq!(other, expected);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        ),
        (
            "expected_side_token",
            vec![oracle(
                "assert_eq!(other, items);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        ),
        (
            "return_only",
            vec![oracle(
                "assert_eq!(result, 5);",
                OracleKind::ExactValue,
                OracleStrength::Strong,
            )],
        ),
        (
            "callee_name_string",
            vec![oracle(
                "assert!(label.contains(\"record_items\"));",
                OracleKind::RelationalCheck,
                OracleStrength::Weak,
            )],
        ),
        (
            "unrelated_mock",
            vec![oracle(
                "mock.verify();",
                OracleKind::MockExpectation,
                OracleStrength::Medium,
            )],
        ),
    ] {
        let test = test_with_assertions(name, assertions);
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{name} must stay weakly discriminating"
        );
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "{name} must not confirm a different observer: got `{}`",
            discriminate.summary
        );
    }
}

/// #8051 / #8141 review: in every recognized form, an assertion
/// expecting the written collection empty caps both effect families at
/// weak and leaves the observation unconfirmed when the owner may
/// leave before the changed push. Without an earlier exit the push
/// ran, so the canonical form keeps its strength, and a non-empty
/// expectation is never capped. The owner-wide flag is the accepted
/// boundary: the cap cannot read which path one test took, so a test
/// that bypasses the exit and empties the collection again is capped
/// with it (recorded in RIPR-SPEC-0228).
#[test]
fn empty_collection_expectations_cap_effect_families_only_after_an_early_exit() {
    let forms = [
        "assert_eq!(items, vec![]);",
        "assert_eq!(vec![], items);",
        "assert_eq!(items, Vec::new());",
        "assert_eq!(items, Vec::<Entry>::new());",
        "assert_eq!(&items, &[]);",
        "assert_eq!(items.len(), 0);",
        "assert_eq!(0, items.len());",
        "assert!(items.is_empty());",
    ];
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        for text in forms {
            let probe = probe(family.clone(), "items.push(5)");
            // The harness labels the assertion strong whole-object
            // evidence, so only a cap can move the result to weak.
            let test = test_with_assertions(
                "leaves_items_empty",
                vec![oracle(
                    text,
                    OracleKind::WholeObjectEquality,
                    OracleStrength::Strong,
                )],
            );
            let (discriminate, strength) = reveal_evidence_with_exit(&probe, &test, true);
            assert_eq!(
                discriminate.state,
                StageState::Weak,
                "{text} against {family:?} must not read exposed after a skippable push"
            );
            assert_eq!(strength, OracleStrength::Weak, "{text} against {family:?}");
            assert!(
                discriminate.summary.contains("observation_unverified"),
                "{text} against {family:?} must not confirm a skipped push: got `{}`",
                discriminate.summary
            );
            // Without an earlier exit the push ran, and the canonical
            // form keeps its strength.
            if text == "assert_eq!(items, vec![]);" {
                let (discriminate, strength) = reveal_evidence_with_exit(&probe, &test, false);
                assert_eq!(
                    discriminate.state,
                    StageState::Yes,
                    "{text} against {family:?} must stay exposed when the push cannot be skipped"
                );
                assert_eq!(
                    strength,
                    OracleStrength::Strong,
                    "{text} against {family:?}"
                );
            }
        }
        // The cap is about the empty expectation, not about the
        // early-exit owner: a non-empty equality is never capped.
        let probe = probe(family.clone(), "items.push(5)");
        let seeded = test_with_assertions(
            "logs_the_beat",
            vec![oracle(
                "assert_eq!(items, vec![5]);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (discriminate, strength) = reveal_evidence_with_exit(&probe, &seeded, true);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "a non-empty expectation against {family:?} must stay exposed"
        );
        assert_eq!(
            strength,
            OracleStrength::Strong,
            "a non-empty expectation against {family:?}"
        );
    }
}

#[test]
fn seeded_collection_expectations_cap_effect_families_only_after_an_early_exit() {
    for family in [ProbeFamily::SideEffect, ProbeFamily::CallDeletion] {
        let probe = probe(family.clone(), "items.push(5)");
        let seeded = test_with_body_assertions(
            "keeps_seeded_items",
            "let mut items = vec![9];\n    record(&mut items);\n    assert_eq!(items, vec![9]);",
            vec![oracle(
                "assert_eq!(items, vec![9]);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (discriminate, strength) = reveal_evidence_with_exit(&probe, &seeded, true);
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "a seeded expectation against {family:?} must not read exposed after a skippable push"
        );
        assert_eq!(strength, OracleStrength::Weak, "{family:?}");
        assert!(
            discriminate.summary.contains("observation_unverified"),
            "a seeded expectation against {family:?} must not confirm a skipped push: got `{}`",
            discriminate.summary
        );
        // Without an earlier exit the push ran and the same seeded
        // expectation keeps its strength.
        let (discriminate, strength) = reveal_evidence_with_exit(&probe, &seeded, false);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "a seeded expectation against {family:?} must stay exposed when the push cannot be skipped"
        );
        assert_eq!(strength, OracleStrength::Strong, "{family:?}");
        // An expectation that includes the pushed value discriminates
        // the push even when the owner may exit early.
        let appended = test_with_assertions(
            "logs_seed_and_push",
            vec![oracle(
                "assert_eq!(items, vec![9, 5]);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (discriminate, strength) = reveal_evidence_with_exit(&probe, &appended, true);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "an expectation holding the pushed value against {family:?} must stay exposed"
        );
        assert_eq!(strength, OracleStrength::Strong, "{family:?}");
        // An expectation that differs from the seeded state
        // discriminates the push: the skipped push leaves vec![8].
        let differing = test_with_body_assertions(
            "expects_more_than_the_seed",
            "let mut items = vec![8];\n    record(&mut items);\n    assert_eq!(items, vec![9]);",
            vec![oracle(
                "assert_eq!(items, vec![9]);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (discriminate, strength) = reveal_evidence_with_exit(&probe, &differing, true);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "an expectation differing from the seed against {family:?} must stay exposed"
        );
        assert_eq!(strength, OracleStrength::Strong, "{family:?}");
        // Without a spelled-out seed construction, an expectation
        // that merely looks seeded keeps its credit.
        let unseeded = test_with_assertions(
            "expects_the_pushed_value",
            vec![oracle(
                "assert_eq!(items, vec![9]);",
                OracleKind::WholeObjectEquality,
                OracleStrength::Strong,
            )],
        );
        let (discriminate, strength) = reveal_evidence_with_exit(&probe, &unseeded, true);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "an expectation with no seeded construction against {family:?} must stay exposed"
        );
        assert_eq!(strength, OracleStrength::Strong, "{family:?}");
    }
}

#[test]
fn asserting_affected_collection_retains_confirmation_in_either_order() {
    let probe = probe(ProbeFamily::SideEffect, "items.push(5)");
    let actual = oracle(
        "assert_eq!(items, expected);",
        OracleKind::WholeObjectEquality,
        OracleStrength::Strong,
    );
    let wrong = oracle(
        "assert_eq!(other, expected);",
        OracleKind::WholeObjectEquality,
        OracleStrength::Strong,
    );
    for (name, assertions) in [
        ("actual_only", vec![actual.clone()]),
        ("wrong_then_actual", vec![wrong.clone(), actual.clone()]),
        ("actual_then_wrong", vec![actual.clone(), wrong.clone()]),
    ] {
        let test = test_with_assertions(name, assertions);
        let (_observe, discriminate, _related) =
            reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
        assert!(
            !discriminate.summary.contains("observation_unverified"),
            "{name} must retain the actual collection observer: got `{}`",
            discriminate.summary
        );
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{name} must keep strong discrimination"
        );
    }

    let removed = test_with_assertions("removed_actual", vec![wrong]);
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&removed, RelationReason::DirectOwnerCall)]);
    assert!(
        discriminate.summary.contains("observation_unverified"),
        "removing the actual observer must fail closed: got `{}`",
        discriminate.summary
    );
}

#[test]
fn sibling_effect_whole_object_without_collection_identity_still_confirms() {
    // Preserve delivered CallDeletion whole-object observer behavior.
    let cache = probe(
        ProbeFamily::CallDeletion,
        "cache.insert(\"result_key\", result)",
    );
    let cache_test = test_with_assertions(
        "store_result_inserts_result_key_with_value",
        vec![oracle(
            "assert_eq!(cache.inserted, vec![\"result_key=42\".to_string()]);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&cache, &[(&cache_test, RelationReason::DirectOwnerCall)]);
    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "delivered cache.insert confirmation must stay on Part C: got `{}`",
        discriminate.summary
    );

    let probe = probe(ProbeFamily::CallDeletion, "persist_audit(record)");
    let test = test_with_assertions(
        "store_matches_expected",
        vec![oracle(
            "assert_eq!(store, expected);",
            OracleKind::WholeObjectEquality,
            OracleStrength::Strong,
        )],
    );
    let (_observe, discriminate, _related) =
        reveal_evidence(&probe, &[(&test, RelationReason::DirectOwnerCall)]);
    assert!(
        !discriminate.summary.contains("observation_unverified"),
        "non-collection effect observers stay on the existing Part C path: got `{}`",
        discriminate.summary
    );
}

/// RIPR-SPEC-0240: a name-only relation stops counting once a
/// reach-bearing relation exists, so its refused assertion cannot decide
/// whether a gap is withheld; alone, it still counts.
#[test]
fn name_only_relations_stop_crediting_beside_a_reach_bearing_one() {
    let direct = test_with_assertions("direct", Vec::new());
    let named = test_with_assertions("named", Vec::new());
    let mixed = [
        (&direct, RelationReason::DirectOwnerCall),
        (&named, RelationReason::OwnerNamedTest),
    ];
    let credits = oracle_crediting_relations(&mixed);
    assert!(credits(RelationReason::DirectOwnerCall));
    assert!(!credits(RelationReason::OwnerNamedTest));
    assert!(!credits(RelationReason::WeakTokenSubstring));

    let name_only = [(&named, RelationReason::OwnerNamedTest)];
    let credits = oracle_crediting_relations(&name_only);
    assert!(credits(RelationReason::OwnerNamedTest));
    // #9169: a token-in-the-name relation never credits, even alone.
    assert!(!credits(RelationReason::WeakTokenSubstring));

    let proximity_only = [
        (&direct, RelationReason::SameTestFile),
        (&named, RelationReason::OwnerNamedTest),
    ];
    let credits = oracle_crediting_relations(&proximity_only);
    assert!(credits(RelationReason::OwnerNamedTest));
}

/// Runs reveal for a `tax(subtotal)` return-value probe with the owner's
/// parameter list and a caller set, and returns the discriminate stage
/// plus the first related row's strength.
fn tax_reveal(
    expression: &str,
    test: &TestSummary,
    owner_parameters: &[String],
    reaches: &dyn Fn(Option<&str>, &str) -> bool,
) -> (StageEvidence, OracleStrength) {
    tax_reveal_with_operand(expression, test, owner_parameters, reaches, &|_, _| None)
}

/// [`tax_reveal`] with an expected-operand binding/constant answer.
fn tax_reveal_with_operand(
    expression: &str,
    test: &TestSummary,
    owner_parameters: &[String],
    reaches: &dyn Fn(Option<&str>, &str) -> bool,
    operand_value: &dyn Fn(&TestSummary, &str) -> Option<String>,
) -> (StageEvidence, OracleStrength) {
    let probe = owned_probe(ProbeFamily::ReturnValue, expression, "tax");
    let (_, discriminate, related, _) = reveal_evidence_with_expression(
        &probe,
        &probe.expression,
        &[(test, RelationReason::DirectOwnerCall)],
        &[],
        &|_, _| false,
        &|_, _| false,
        &ReturnOracleAdmission {
            only_untouched_parts_read: &|_, _| false,
            recording_double_observed: &|_, _| false,
            owner_return_pin_required: false,
            returned_closure_pin_required: false,
            owner_is_free_function: false,
            changed_line_reach: LineReach::Always,
            chain_entry_calless: &[],
            owner_return_pin: &|_, _| false,
            agreeing_tuple_token_withhold: &|_, _| false,
            tolerance_pins: &|_| Vec::new(),
            fixture_receiver_pin: &|_, _| false,
            wrapper_return_pin: &|_, _| false,
            reached_tail_pin: &|_, _| false,
            call_leaves_before_probe: &|_, _| false,
            assertion_admitted: &|_, _| true,
            assertion_has_known_implicit_observer: &|_, _| None,
            sibling_exclusion_admitted: &|_, _| true,
            equality_twin: &|_, _| None,
            proximity_may_reach_owner: &|_| false,
            proximity_calls_owner_reaching: &|_| false,
            assertion_pins_other_function: &|_, _| false,
            assertion_reads_other_receiver_method: &|_, _| false,
            parse_result_unobserved: &|_, _| false,
            closed_constant_call: &|_, _, _| false,
            arm_float_change: None,
            owner_parameters,
            arm_result_variants_shared: &[],
            owner_value_helper_ignores_argument: &|_, _| false,
            asserted_operand_collapses_change: &|_, _| false,
            asserted_operand_separates_change: &|_, _| false,
            expected_reaches_owner: reaches,
            equality_may_hold_on_both: &|_, _| false,
            expected_operand_value: operand_value,
            effect_state_carried: &|_, _| EffectObservation::Possible,
            reach_only: &|_| false,
            setter_writes_field: &|_, _, _| true,
            collection_argument_observed: &|_, _| false,
            pushed_literal_observed: &|_, _| false,
            assigned_field_observed: &|_, _| false,
            written_field_missed: &|_, _| false,
            out_parameter_read: &|_, _| None,
            getter_reads_field: &|_, _, _| false,
            callee_bodies: &|_| Vec::new(),
            getter_reads_key: &|_, _, _| None,
            owner_argument_names: &[],
            owner_returns_value: true,
            record_field_line: None,
            owner_may_exit_before_probe: false,
            constructor_starts_empty: &|_, _, _| false,
            call_cannot_store: &|_, _, _, _| None,
            captured_log_exact_membership_confirms: &|_, _| false,
            removed_exit_entered: &|_| false,
            self_copy_comparison_admitted: &|_, _| false,
        },
        None,
    );
    let strength = related
        .first()
        .map_or(OracleStrength::None, |row| row.oracle_strength.clone());
    (discriminate, strength)
}

fn exact(text: &str) -> OracleFact {
    oracle(text, OracleKind::ExactValue, OracleStrength::Strong)
}

/// #5830: `subtotal` names `tax`'s parameter. A test of the unrelated
/// `subtotal` function shares the word, not the binding, so it cannot
/// confirm that it observes `tax`'s return value.
#[test]
fn owner_parameter_name_confirms_only_in_an_assertion_calling_the_owner() {
    let params = vec!["subtotal".to_string()];
    let unrelated = test_with_assertions(
        "subtotal_multiplies",
        vec![exact("assert_eq!(subtotal(3, 5), 15);")],
    );
    let (discriminate, _) = tax_reveal("subtotal * 8 / 1000", &unrelated, &params, &|_, _| false);
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "{}",
        discriminate.summary
    );

    let calling = test_with_assertions(
        "tax_of_subtotal",
        vec![exact("assert_eq!(tax(subtotal), 24);")],
    );
    let (discriminate, _) = tax_reveal("subtotal * 8 / 1000", &calling, &params, &|_, _| false);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );

    // A test `let` bound from an owner call holds the owner's result,
    // so naming it confirms whatever the binding is called.
    let bound = test_with_body_assertions(
        "bound_tax",
        "let subtotal = tax(300);\nassert_eq!(subtotal, 24);",
        vec![exact("assert_eq!(subtotal, 24);")],
    );
    let (discriminate, _) = tax_reveal("subtotal * 8 / 1000", &bound, &params, &|_, _| false);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );

    // Without the parameter list the old token rule still confirms, which
    // is what the first case relied on before #5830.
    let (discriminate, _) = tax_reveal("subtotal * 8 / 1000", &unrelated, &[], &|_, _| false);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
}

/// #5830: a numeric literal in the changed expression matches any test
/// input of the same number; only an assertion calling the owner counts.
#[test]
fn numeric_literal_token_confirms_only_in_an_assertion_calling_the_owner() {
    let unrelated = test_with_assertions(
        "subtotal_multiplies",
        vec![exact("assert_eq!(subtotal(3, 100), 300);")],
    );
    let (discriminate, _) = tax_reveal("amount * 8 / 100", &unrelated, &[], &|_, _| false);
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "{}",
        discriminate.summary
    );

    let calling = test_with_assertions("tax_of_100", vec![exact("assert_eq!(tax(100), 8);")]);
    let (discriminate, _) = tax_reveal("amount * 8 / 100", &calling, &[], &|_, _| false);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
}

/// #18046: only the folded value of a literal-only arithmetic expression
/// spells its result through a digit token; any other digit token of an
/// arithmetic value is an operand.
#[test]
fn literal_value_tokens_name_the_expression_value_not_its_operands() {
    let tokens = literal_value_tokens;
    assert_eq!(tokens("8 * 100"), vec!["800".to_string()]);
    assert_eq!(tokens("return 8 * 100;"), vec!["800".to_string()]);
    assert_eq!(tokens("total: 8 * 100,"), vec!["800".to_string()]);
    assert!(tokens("100 - dist(a, b) * 90 / len").is_empty());
    assert!(tokens("return 100 - n;").is_empty());
    assert!(tokens("total: qty * 100,").is_empty());
    assert!(tokens("Self::MAX").is_empty());
}

#[test]
fn only_arithmetic_values_withhold_their_operand_literals() {
    assert!(is_arithmetic_value("100 - dist(a, b) * 90 / len"));
    assert!(is_arithmetic_value("return qty * 100;"));
    // A continuation line of a multi-line expression.
    assert!(is_arithmetic_value("* 100 / len"));
    assert!(!is_arithmetic_value("x > 101"));
    assert!(!is_arithmetic_value("n + 1 == 100"));
    assert!(!is_arithmetic_value("Some(100)"));
    assert!(!is_arithmetic_value("Ok(100)"));
    assert!(!is_arithmetic_value("(100, 200)"));
    assert!(!is_arithmetic_value("x => 100,"));
    assert!(!is_arithmetic_value("y: 100,"));
    assert!(!is_arithmetic_value("-100"));
    // Operators inside strings and comments do not compute the value.
    assert!(!is_arithmetic_value("format!(\"{} - {}\", a, 100)"));
    assert!(!is_arithmetic_value("100 // a - b"));
}

/// #18046 end to end: an owner-bound assertion whose expected value equals
/// an operand literal of a changed arithmetic value does not confirm; the
/// value a literal-only expression folds to, a bare or wrapped literal, a
/// comparison's boundary literal and an input passed to the owner still do.
#[test]
fn an_operand_literal_confirms_only_as_an_owner_input_never_as_the_expected_value() {
    let state = |expression: &str, assertion: &str| {
        let test = test_with_assertions("owner_pin", vec![exact(assertion)]);
        let (discriminate, _) = tax_reveal(expression, &test, &[], &|_, _| false);
        discriminate.state
    };
    let tail = "100 - amount * 90 / len";
    assert_eq!(state(tail, "assert_eq!(100, tax(0));"), StageState::Weak);
    assert_eq!(state(tail, "assert_eq!(tax(0), 100);"), StageState::Weak);
    // The changed value spells `100` itself.
    assert_eq!(state("100", "assert_eq!(100, tax(0));"), StageState::Yes);
    assert_eq!(
        state("Some(100)", "assert_eq!(tax(0), Some(100));"),
        StageState::Yes
    );
    assert_eq!(
        state("amount > 101", "assert!(!tax(101));"),
        StageState::Yes
    );
    // The fold's value confirms; its operand does not.
    assert_eq!(
        state("8 * 100", "assert_eq!(tax(1), 800);"),
        StageState::Yes
    );
    assert_eq!(
        state("8 * 100", "assert_eq!(tax(1), 100);"),
        StageState::Weak
    );
    // #5830: an operand passed as the owner's input keeps its credit.
    assert_eq!(
        state("amount * 8 / 100", "assert_eq!(tax(100), 8);"),
        StageState::Yes
    );
}

#[test]
fn discarded_owner_result_cannot_confirm_an_unrelated_wildcard_assertion() {
    let assertion = "assert_eq!(matches!(Some(100), Some(_)), true);";
    let discarded = test_with_body_assertions(
        "discarded_tax",
        &format!("let _ = tax(100); {assertion}"),
        vec![exact(assertion)],
    );
    let (discriminate, _) = tax_reveal("amount * 8 / 100", &discarded, &[], &|_, _| false);
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "{}",
        discriminate.summary
    );
    assert!(discriminate.summary.contains("observation_unverified"));

    // A named underscore binding can carry a real owner result. A
    // discarded call's type annotation cannot shadow that result either.
    // The first case pins through the owner-scoped digit token alone, so its
    // changed value is the bare `100` it spells: an operand `100` of
    // `amount * 8 / 100` no longer confirms as an expected value (#18046).
    for (expression, body, assertion) in [
        (
            "100",
            "let _amount = tax(1250); assert_eq!(_amount, 100);",
            "assert_eq!(_amount, 100);",
        ),
        (
            "amount * 8 / 100",
            "let amount = tax(1250); let _: amount = tax(2500); assert_eq!(amount, 100);",
            "assert_eq!(amount, 100);",
        ),
    ] {
        let bound = test_with_body_assertions("bound_tax", body, vec![exact(assertion)]);
        let (discriminate, _) = tax_reveal(expression, &bound, &[], &|_, _| false);
        assert_eq!(
            discriminate.state,
            StageState::Yes,
            "{}",
            discriminate.summary
        );
    }
}

/// RIPR-SPEC-0035 / #5830: the expected side `subtotal + tax(subtotal)`
/// calls the owner and the actual side `invoice(..)` reaches it, so both
/// sides move together and the equality pins nothing about `tax`.
#[test]
fn self_computed_expected_value_is_weak_and_unconfirmed() {
    let params = vec!["subtotal".to_string()];
    let test = test_with_assertions(
        "invoice_adds_tax",
        vec![exact(
            "assert_eq!(invoice(3, 100), subtotal + tax(subtotal));",
        )],
    );
    let (discriminate, strength) = tax_reveal("subtotal * 8 / 1000", &test, &params, &|_, name| {
        name == "invoice"
    });
    assert_eq!(strength, OracleStrength::Weak);
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "{}",
        discriminate.summary
    );

    // The same assertion against an `invoice` that never calls `tax`
    // compares tax with an independent value and keeps its credit.
    let (discriminate, strength) = tax_reveal("subtotal * 8 / 1000", &test, &params, &|_, _| false);
    assert_eq!(strength, OracleStrength::Strong);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
}

/// #13037: `assert_eq!(RATE, RATE.clone())` names the changed constant,
/// so before this rule its token confirmed observation at full strength,
/// yet it compares a value with a copy of itself, which passes for any
/// value with reflexive equality. Neither side calls the owner, so the #5830 self-computed
/// reading does not apply. The row is capped at weak and observation
/// stays unconfirmed. The control calls the owner and compares its return
/// value with an independent literal (`assert_eq!(tax(subtotal), 800)`). It
/// is confirmed by the #5830 rule (an owner parameter named inside an
/// assertion that calls the owner), so it keeps its credit by observing the
/// owner's own return, not by naming the changed constant: a sink-level
/// identity cap (#12010) leaves it standing, where a bare
/// `assert_eq!(RATE, 8)` pin would be capped too (#20014).
#[test]
fn comparison_with_own_copy_is_weak_and_unconfirmed() {
    let params = vec!["subtotal".to_string()];
    for text in [
        "assert_eq!(RATE, RATE.clone());",
        "assert_eq!(&RATE.to_owned(), &RATE);",
    ] {
        let test = test_with_assertions("rate_is_itself", vec![exact(text)]);
        let (discriminate, strength) = tax_reveal("subtotal * RATE", &test, &params, &|_, _| false);
        assert_eq!(strength, OracleStrength::Weak, "{text}");
        assert_eq!(
            discriminate.state,
            StageState::Weak,
            "{text}: {}",
            discriminate.summary
        );
    }
    let test = test_with_assertions(
        "tax_is_pinned",
        vec![exact("assert_eq!(tax(subtotal), 800);")],
    );
    let (discriminate, strength) = tax_reveal("subtotal * RATE", &test, &params, &|_, _| false);
    assert_eq!(strength, OracleStrength::Strong);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
    assert!(compares_value_with_its_own_copy(
        "assert_eq!(b.0, b.0.clone());"
    ));
    assert!(compares_value_with_its_own_copy(
        "assert!(&v.to_vec() == &v);"
    ));
    assert!(!compares_value_with_its_own_copy(
        "assert_eq!(b.0, c.0.clone());"
    ));
    assert!(!compares_value_with_its_own_copy(
        "assert_eq!(b.0.len(), 1);"
    ));
    // Review of #16154: only a stable place read is a self-comparison.
    // A call runs twice and may observe state; literals keep their
    // spaces; an index or operator is not a place.
    assert!(compares_value_with_its_own_copy(
        "assert_eq!(cfg . limits.max, &cfg.limits.max.to_owned());"
    ));
    for distinct in [
        "assert_eq!(counter.next(), counter.next().clone());",
        "assert_eq!(render(\"a b\"), render(\"ab\").clone());",
        "assert_eq!(render(\"ab\"), render(\"ab\").clone());",
        "assert_eq!(v[0], v[0].clone());",
        "assert_eq!(a + b, (a + b).clone());",
        "assert_eq!(b.0.len(), b.0.clone().len());",
        "assert_eq!(&mut x, &mut x.clone());",
        "assert_eq![b.0, c.0.clone()];",
    ] {
        assert!(!compares_value_with_its_own_copy(distinct), "{distinct}");
    }
    // Devin review of #16154: other macro delimiters and spaced copy
    // calls are the same self-comparison.
    for same in [
        "assert_eq![b.0, b.0.clone()];",
        "assert_eq!{b.0, b.0.clone()};",
        "debug_assert_eq![b.0, b.0.clone()]",
        "assert_eq!(b.0, b.0.clone ());",
        "assert_eq!(b.0, b.0 .clone());",
    ] {
        assert!(compares_value_with_its_own_copy(same), "{same}");
    }
    // A self-comparison beside an independent pin in the same test does
    // not cost that pin its credit: the discriminator stage reads the
    // strongest row. (The helper's `strength` is the first row's.)
    let test = test_with_assertions(
        "rate_is_itself_and_tax_pinned",
        vec![
            exact("assert_eq!(RATE, RATE.clone());"),
            exact("assert_eq!(tax(subtotal), 800);"),
        ],
    );
    let (discriminate, first_row) = tax_reveal("subtotal * RATE", &test, &params, &|_, _| false);
    assert_eq!(first_row, OracleStrength::Weak);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
}

#[test]
fn expected_operand_holding_an_owner_value_is_weak_and_unconfirmed() {
    // RIPR-SPEC-0035: `RATE` is the changed token, so the assertion
    // matches the probe; `EXPECTED` holds `tax(RATE)` through a constant,
    // so the equality compares the owner with itself.
    let params = vec!["subtotal".to_string()];
    let test = test_with_assertions(
        "tax_matches_the_table",
        vec![exact("assert_eq!(tax(RATE), EXPECTED);")],
    );
    let value = |_: &TestSummary, operand: &str| {
        (operand.trim() == "EXPECTED").then(|| "tax(RATE)".to_string())
    };
    let (discriminate, strength) =
        tax_reveal_with_operand("subtotal * RATE", &test, &params, &|_, _| false, &value);
    assert_eq!(strength, OracleStrength::Weak);
    assert_eq!(
        discriminate.state,
        StageState::Weak,
        "{}",
        discriminate.summary
    );
    // An independent expected value keeps its credit.
    let (discriminate, strength) = tax_reveal("subtotal * RATE", &test, &params, &|_, _| false);
    assert_eq!(strength, OracleStrength::Strong);
    assert_eq!(
        discriminate.state,
        StageState::Yes,
        "{}",
        discriminate.summary
    );
    let held = |value: &'static str| {
        move |operand: &str| (operand.trim() == "EXPECTED").then(|| value.to_string())
    };
    // Only the side that does not call the owner is asked about, and
    // both sides calling the owner is the existing rule's.
    assert!(expected_operand_bound_to_owner(
        "assert!(EXPECTED == tax(RATE));",
        "tax",
        false,
        &held("tax(RATE)")
    ));
    assert!(expected_operand_bound_to_owner(
        "assert_eq!(tax(4), EXPECTED);",
        "tax",
        false,
        &held("crate::tax(2)")
    ));
    assert!(!expected_operand_bound_to_owner(
        "assert_eq!(tax(RATE), tax(RATE));",
        "tax",
        false,
        &|_| Some("tax(RATE)".to_string())
    ));
    assert!(!expected_operand_bound_to_owner(
        "assert_eq!(EXPECTED, OTHER);",
        "tax",
        false,
        &|_| Some("tax(RATE)".to_string())
    ));
    // A value that differs outside its owner calls, or never calls the
    // owner (a struct literal, a macro, a field), still pins the owner,
    // as the same value written in place would.
    for value in [
        "tax(RATE) * 2",
        "v.tax()",
        "Other::tax(RATE)",
        "Expected { tax: 3 }",
        "tax!(RATE)",
        "fixture.tax",
        "12",
    ] {
        assert!(
            !expected_operand_bound_to_owner(
                "assert_eq!(cart.tax(), EXPECTED);",
                "tax",
                false,
                &held(value)
            ),
            "{value}"
        );
    }
    assert!(!expected_operand_bound_to_owner(
        "assert_eq!(tax(RATE), EXPECTED);",
        "tax",
        false,
        &|_| None
    ));
}

// #9329: a receiver call of the owner's name is not a call of a free
// owner (`expected.to_string()` beside a free `to_string(..)`), but it
// still is for a method owner.
#[test]
fn a_receiver_call_of_a_free_owners_name_is_not_a_call_of_the_owner() {
    let reaches = |_: Option<&str>, name: &str| name == "to_string_as";
    let text = "assert_eq!(expected.to_string(), b.to_string_as(si));";
    assert!(expected_computed_through_owner(
        text,
        "to_string",
        false,
        &reaches
    ));
    assert!(!expected_computed_through_owner(
        text,
        "to_string",
        true,
        &reaches
    ));
    assert!(!expected_operand_bound_to_owner(
        "assert_eq!(expected.to_string(), got);",
        "to_string",
        true,
        &|_| Some("x.to_string()".to_string())
    ));
    // A direct call of the free owner still counts.
    assert!(expected_computed_through_owner(
        "assert_eq!(to_string(1, true), b.to_string_as(si));",
        "to_string",
        true,
        &reaches
    ));
}

#[test]
fn expected_computed_through_owner_reads_either_side_and_masks_strings() {
    let reaches = |_: Option<&str>, name: &str| name == "invoice";
    assert!(expected_computed_through_owner(
        "assert_eq!(sub + tax(sub), invoice(3, 100));",
        "tax",
        false,
        &reaches
    ));
    assert!(expected_computed_through_owner(
        "assert_eq!(cart.invoice(3), tax(300) + 300);",
        "tax",
        false,
        &reaches
    ));
    // A literal expected value is independent of the owner.
    assert!(!expected_computed_through_owner(
        "assert_eq!(tax(300), 24);",
        "tax",
        false,
        &reaches
    ));
    // `tax(` inside a message string is not a call.
    assert!(!expected_computed_through_owner(
        "assert_eq!(invoice(3, 100), 324, \"tax(sub)\");",
        "tax",
        false,
        &reaches
    ));
    // The same owner call on both sides holds whatever it returns.
    assert!(expected_computed_through_owner(
        "assert_eq!(tax(250), tax(250));",
        "tax",
        false,
        &|_: Option<&str>, _: &str| false
    ));
    // Different owner-dependent expressions can pin the owner's value:
    // this passes only when `tax(250)` is 8.
    assert!(!expected_computed_through_owner(
        "assert_eq!(tax(250) * 2, tax(250) + 8);",
        "tax",
        false,
        &|_: Option<&str>, _: &str| false
    ));
    // Reordering, grouping and a path prefix leave the sides equal.
    for text in [
        "assert_eq!(tax(250) * 2, 2 * tax(250));",
        "assert_eq!((tax(250)), tax(250));",
        "assert_eq!(crate::tax(250), tax(250u64));",
        "assert_eq!(tax(250) /* same */, tax(250));",
    ] {
        assert!(
            expected_computed_through_owner(text, "tax", false, &|_: Option<&str>, _: &str| {
                false
            }),
            "{text}"
        );
    }
    // Different code around the owner keeps strength.
    assert!(!expected_computed_through_owner(
        "assert_eq!(tax(250) + base, tax(250) + other);",
        "tax",
        false,
        &|_: Option<&str>, _: &str| false
    ));
    // Inequality is never strong in the first place.
    assert!(!expected_computed_through_owner(
        "assert_ne!(invoice(3, 100), tax(300));",
        "tax",
        false,
        &reaches
    ));
    // RIPR-SPEC-0197: `assert!(a == b)` and an Err-return guard twin
    // compare the same operands an `assert_eq!` would.
    for text in [
        "assert!(sub + tax(sub) == invoice(3, 100));",
        "if invoice(3, 100) != sub + tax(sub) { return Err(..) }",
        // An `assert_eq!` spelled in a message, comment or guard body
        // does not switch the reader away from the compared operands.
        "assert!(tax(300) == invoice(3, 100) - 300, \"assert_eq! equivalent\");",
        "if tax(300) != invoice(3, 100) - 300 {\n    // was assert_eq!(tax(300), 24)\n    return Err(..)\n}",
    ] {
        assert!(
            expected_computed_through_owner(text, "tax", false, &reaches),
            "{text}"
        );
    }
    for text in [
        "assert!(tax(300) == 24);",
        "if tax(300) != 24 { return Err(..) }",
        "assert!(tax(300) >= invoice(3, 100));",
    ] {
        assert!(
            !expected_computed_through_owner(text, "tax", false, &reaches),
            "{text}"
        );
    }
    assert_eq!(constructed_field_name("storage,"), Some("storage"));
    assert_eq!(
        constructed_field_name("total_cents: shipping + subtotal,"),
        Some("total_cents")
    );
    assert_eq!(constructed_field_name("Storage::Local"), None);
    assert_eq!(
        called_names("a.tax(1) + vec![x] + Tax::new::<u8>(2) + taxes (3)"),
        vec!["tax", "new", "taxes"]
    );
}

/// #14562: the field rule applies only to an owner that returns a plain
/// named record it builds.
#[test]
fn only_an_owner_returning_a_built_record_takes_the_field_rule() {
    for body in [
        "fn opts(n: u32) -> Opts {\n    Opts {\n        big: n >= 10,\n    }\n}",
        "fn new(n: u32) -> Self {\n    Self { big: n >= 10 }\n}",
        "fn opts(n: u32) -> crate::cfg::Opts where u32: Copy {\n    let o = Opts { big: n >= 10 };\n    o\n}",
    ] {
        assert!(owner_returns_record(body), "{body}");
    }
    for body in [
        "fn is_big(n: u32) -> bool {\n    let o = Opts { big: n >= 10 };\n    o.big\n}",
        "fn all(n: u32) -> Vec<Opts> {\n    vec![Opts { big: n >= 10 }]\n}",
        "fn opts(n: u32) -> Option<Opts> {\n    Some(Opts { big: n >= 10 })\n}",
        "fn opts(n: u32) -> &Opts {\n    todo!()\n}",
        "fn render(n: u32) -> String {\n    Cfg { verbose: n > 1 }.render()\n}",
        "fn opts(n: u32) -> Opts {\n    build(n >= 10)\n}",
        "fn set(&mut self, n: u32) {\n    self.o = Opts { big: n >= 10 };\n}",
    ] {
        assert!(!owner_returns_record(body), "{body}");
    }
}

/// #14562: only a line that is exactly `name: <predicate>` (optional
/// comma) names the record field a predicate sets.
#[test]
fn only_a_field_initializer_line_names_the_predicate_record_field() {
    assert_eq!(
        predicate_initialized_field("        big: n >= 10,", "n >= 10"),
        Some("big")
    );
    assert_eq!(
        predicate_initialized_field(
            "verbose: flag == \"-v\" || flag == \"--verbose\"",
            "flag == \"-v\" || flag == \"--verbose\""
        ),
        Some("verbose")
    );
    for (line, expression) in [
        ("big: n >= 10 && strict,", "n >= 10"),
        ("let big: bool = n >= 10;", "n >= 10"),
        ("Kind::Big => n >= 10,", "n >= 10"),
        ("n >= 10", "n >= 10"),
        ("0: n >= 10,", "n >= 10"),
        ("std::big: n >= 10,", "n >= 10"),
        ("big: n >= 10,", "n > 10"),
    ] {
        assert_eq!(
            predicate_initialized_field(line, expression),
            None,
            "{line}"
        );
    }
}

/// #5830 review: a type-qualified expected-side call (`Money::new(8)`)
/// reaches the owner only through that type's function. A same-named
/// `Invoice::new` that calls the owner leaves a genuine pin strong.
#[test]
fn a_type_qualified_expected_call_reaches_only_through_its_own_type() {
    let reaches =
        |ty: Option<&str>, name: &str| name == "new" && ty.is_none_or(|ty| ty == "Invoice");
    assert!(!expected_computed_through_owner(
        "assert_eq!(tax(100), Money::new(8));",
        "tax",
        false,
        &reaches
    ));
    assert!(expected_computed_through_owner(
        "assert_eq!(tax(100), Invoice::new(100).tax);",
        "tax",
        false,
        &reaches
    ));
    // A method or `Self::` call names no type, so it matches by name.
    assert!(expected_computed_through_owner(
        "assert_eq!(tax(100), cart.new(100));",
        "tax",
        false,
        &reaches
    ));
    assert_eq!(
        called_paths("Money::new(8) + crate::fees::Invoice::new(1) + Self::new(2) + new(3)"),
        vec![
            (Some("Money".to_string()), "new".to_string()),
            (Some("Invoice".to_string()), "new".to_string()),
            (None, "new".to_string()),
            (None, "new".to_string()),
        ]
    );
}

/// #7062: a non-ASCII module or function name used to abort
/// `called_paths` (`rfind(..) + 1` inside `ó`) or be read as the
/// ASCII tail (`dulo`). ASCII paths are the no-change control.
#[test]
fn called_paths_reads_non_ascii_identifiers_on_char_boundaries() {
    assert_eq!(
        called_paths("crate::módulo::render(2)"),
        vec![(None, "render".to_string())]
    );
    assert_eq!(
        called_names("módulo(2) + función(1)"),
        vec!["módulo".to_string(), "función".to_string()]
    );
    assert_eq!(
        called_paths("Módulo::new(8)"),
        vec![(Some("Módulo".to_string()), "new".to_string())]
    );
    assert_eq!(
        called_paths("crate::a::render(2) + Money::new(8)"),
        vec![
            (None, "render".to_string()),
            (Some("Money".to_string()), "new".to_string()),
        ]
    );
}

/// An unrelated `let` before the binding's own `let` must not stop the
/// initializer scan (#7683 review).
#[test]
fn binding_initializer_scan_skips_unrelated_lets() {
    let body = "let x = 1; let mut other = Inventory::seeded(); let mut stock = Ledger::seeded();";
    assert!(owner_call_binding_init_names_impl_type(
        body, "stock", "Ledger"
    ));
    assert!(!owner_call_binding_init_names_impl_type(
        body,
        "stock",
        "Inventory"
    ));
    assert!(owner_call_binding_init_names_impl_type(
        body,
        "other",
        "Inventory"
    ));
}

/// #14089: a char-predicate scan found a multibyte char and the next
/// slice started one byte later, inside it.
#[test]
fn a_macro_or_receiver_named_with_a_multibyte_mark_fails_closed() {
    // `क्` ends in U+094D, a virama: it continues an identifier but is not
    // alphanumeric, and is three bytes wide.
    // A nested macro that is not `vec!`/`format!` may write the binding.
    assert!(!plain_assertion_or_unrelated(
        "assert!(क्!(order.items))",
        "order"
    ));
    assert!(plain_assertion_or_unrelated(
        "assert_eq!(order.items, vec![1])",
        "order"
    ));
    // A call on another receiver counts, whatever its spelling.
    assert!(owner_called_on_other_receiver(
        "fn t() { क्.add(1); }",
        "order",
        "add"
    ));
    // A mark inside the receiver keeps it whole: `क्order` is not `order`.
    assert!(owner_called_on_other_receiver(
        "fn t() { क्order.add(1); }",
        "order",
        "add"
    ));
    assert!(!owner_called_on_other_receiver(
        "fn t() { order.add(1); }",
        "order",
        "add"
    ));
}

#[test]
fn whole_field_compares_helpers_in_both_operand_orders() {
    for (setup, other, expected) in [
        ("", "make_bag(20).items", false),
        ("", "unresolved(20)", false),
        ("", "make_bag::<u32>(20).items", false),
        ("let d = make_bag(20).items;", "d", false),
        ("let\n d = make_bag(20).items;", "d", false),
        ("", "vec![20]", true),
        ("", "&[20][..]", true),
        ("let d = vec![20];", "d", true),
        (
            "let d = make_bag(20).items; { let d = vec![20]; let _ = d; }",
            "d",
            false,
        ),
        ("let n = 20;", "&[n][..]", true),
        ("let n = 20; let d = [n];", "&d[..]", true),
        ("", "&[make_bag(20).items[0]][..]", false),
        ("", "expected().items", true),
        ("", r#"expected_msg("add")"#, true),
    ] {
        for (left, right) in [("c.items", other), (other, "c.items")] {
            let assertion = format!("assert_eq!({left}, {right});");
            let body =
                format!("fn t() {{\nlet mut c = Bag::new();\nc.add(20);\n{setup}\n{assertion}\n}}");
            let test = TestSummary {
                start_line: 1,
                ..test_with_body_assertions(
                    "t",
                    &body,
                    vec![OracleFact {
                        line: 5 + setup.matches('\n').count(),
                        ..oracle(&assertion, OracleKind::ExactValue, OracleStrength::Strong)
                    }],
                )
            };
            let bodies = |name: &str| {
                if name == "expected_msg" {
                    return vec!["vec![20]".to_owned()];
                }
                TWIN_LIB
                    .iter()
                    .filter(|(known, _)| *known == name)
                    .map(|(_, body)| (*body).to_owned())
                    .collect()
            };
            assert_eq!(
                field_collection_observer_confirms(
                    "items",
                    false,
                    true,
                    None,
                    OwnerCall::from_symbol("src/lib.rs::impl Bag::add"),
                    &test,
                    &test.assertions[0],
                    &|_, _, _| false,
                    &bodies,
                ),
                expected,
                "{setup} {assertion}"
            );
        }
    }
}

/// #19097: a helper that runs the owner hides inside a struct-literal field
/// initialiser, a turbofish wrapper call or a whole-receiver comparison; the
/// compared side still moves with the changed write. Literal-only wrappers
/// and helpers that never reach the owner stay independent.
#[test]
fn compared_side_wrapping_an_owner_helper_is_owner_dependent() -> Result<(), String> {
    for (setup, left, other, dependent) in [
        (
            "",
            "c.items",
            "Bag { items: make_bag(20).items }.items",
            true,
        ),
        ("", "c.items", "Wrapper { v: make_bag(20).items }.v", true),
        (
            "",
            "c.items",
            "Wrapper::<u32> { v: make_bag(20).items }.v",
            true,
        ),
        (
            "",
            "c.items",
            "Ok::<_, ()>(make_bag(20)).unwrap().items",
            true,
        ),
        (
            "",
            "c.items",
            "Result::<_, ()>::Ok(make_bag(20)).unwrap().items",
            true,
        ),
        (
            "",
            "c.items",
            "Ok::<Vec<u32>, ()>(make_bag(20).items).unwrap()",
            true,
        ),
        ("", "c", "Bag { items: make_bag(20).items }", true),
        ("", "&c", "&Bag { items: make_bag(20).items }", true),
        ("let d = Bag { items: make_bag(20).items };", "c", "d", true),
        ("let mut d = Bag::new(); d.add(20);", "c", "d", true),
        ("", "c.items", "Bag { items: vec![21] }.items", false),
        ("", "c.items", "Wrapper { v: vec![21] }.v", false),
        ("", "c.items", "Ok::<_, ()>(vec![21]).unwrap()", false),
        ("", "c.items", "Bag { items: free_items(21) }.items", false),
        ("", "c", "Bag { items: vec![21] }", false),
        ("", "&c", "&Bag { items: vec![21] }", false),
        // #19093: a count read on the owner-fed side against a helper-fed
        // expected value inside a block, `if` or `match`.
        ("", "c.items.len()", "{ make_bag(20).items.len() }", true),
        (
            "",
            "c.items.len()",
            "(if true { make_bag(20).items.len() } else { 0 })",
            true,
        ),
        (
            "",
            "c.items.len()",
            "(match 1 { _ => make_bag(20).items.len() })",
            true,
        ),
        ("", "c.items.len()", "1", false),
        ("", "c.items.len()", "vec![21].len()", false),
        ("", "make_bag(20).items.len()", "c.items.len()", true),
        // #19657: restored credit when the compared side does not follow the
        // owner-running crate helper.
        (
            "    use crate::other::make_bag;\n",
            "c.items",
            "make_bag(20).items",
            false,
        ),
        (
            "    fn make_bag(x: u32) -> Bag { raw_bag(x) }\n",
            "c.items",
            "make_bag(20).items",
            false,
        ),
        (
            "    let make_bag = |x: u32| raw_bag(x);\n",
            "c.items",
            "make_bag(20).items",
            false,
        ),
        ("", "c.items", "cond_bag(20).items", false),
        (
            "    let mut d = Bag::new();\n    d.add(20);\n    d.items[0] = 20 + 1;\n",
            "c.items",
            "d.items",
            false,
        ),
        // #19097 / #19582 refusals must stay.
        (
            "    fn make_bag(x: u32) -> Bag { let mut b = Bag::new(); b.add(x); b }\n",
            "c.items",
            "make_bag(20).items",
            true,
        ),
        ("", "c.items", "other::make_bag(20).items", true),
        ("", "c.items", "cond_bag(200).items", true),
        // #19657 review: shadow/import credit only for sole top-level bindings
        // in scope before the compared call.
        (
            "    { use crate::other::make_bag; let _ = make_bag(1); }\n",
            "c.items",
            "make_bag(20).items",
            true,
        ),
        (
            "    use crate::mk2 as make_bag;\n",
            "c.items",
            "make_bag(20).items",
            true,
        ),
        (
            "    { let make_bag = |x: u32| raw_bag(x); let _ = make_bag(1); }\n",
            "c.items",
            "make_bag(20).items",
            true,
        ),
        (
            "    let mk = |x: u32| raw_bag(x);\n    let mk = |x: u32| make_bag(x);\n",
            "c.items",
            "mk(20).items",
            true,
        ),
    ] {
        for (first, second) in [(left, other), (other, left)] {
            let assertion = format!("assert_eq!({first}, {second});");
            let body =
                format!("fn t() {{\nlet mut c = Bag::new();\nc.add(20);\n{setup}\n{assertion}\n}}");
            let test = TestSummary {
                start_line: 1,
                ..test_with_body_assertions(
                    "t",
                    &body,
                    vec![OracleFact {
                        line: 5,
                        ..oracle(&assertion, OracleKind::ExactValue, OracleStrength::Strong)
                    }],
                )
            };
            let bodies = |name: &str| {
                if name == "free_items" {
                    return vec!["fn free_items(x: u32) -> Vec<u32> { vec![x] }".to_owned()];
                }
                TWIN_LIB
                    .iter()
                    .filter(|(known, _)| *known == name)
                    .map(|(_, body)| (*body).to_owned())
                    .collect()
            };
            let reads = assertion_field_collection_reads(&assertion, "items", true, true);
            let owner =
                OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
            assert_eq!(
                field_collection_compared_side_owner_dependent(
                    "items",
                    &reads,
                    owner,
                    &test,
                    &test.assertions[0],
                    &|_, _, _| false,
                    &bodies,
                ),
                dependent,
                "{setup} {assertion}"
            );
        }
    }
    let bodies = |name: &str| {
        TWIN_LIB
            .iter()
            .filter(|(known, _)| *known == name)
            .map(|(_, body)| (*body).to_owned())
            .collect()
    };
    let assertion = "assert_eq!(c.items, make_bag(20).items);";
    let body = format!(
        "fn t() {{\nlet mut c = Bag::new();\nc.add(20);\n{assertion}\n    let make_bag = |x: u32| raw_bag(x);\n}}"
    );
    let test = TestSummary {
        start_line: 1,
        ..test_with_body_assertions(
            "t",
            &body,
            vec![OracleFact {
                line: 4,
                ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
            }],
        )
    };
    let reads = assertion_field_collection_reads(assertion, "items", true, true);
    let owner = OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
    assert!(
        field_collection_compared_side_owner_dependent(
            "items",
            &reads,
            owner,
            &test,
            &test.assertions[0],
            &|_, _, _| false,
            &bodies,
        ),
        "closure declared after the compared call must not shadow the crate helper"
    );
    Ok(())
}

/// #19093 / #19658: a helper-fed `.len()` comparison is withheld wherever it
/// sits in the test; a later assertion keeps its own verdict.
#[test]
fn a_len_helper_compare_before_a_later_assertion_is_withheld() -> Result<(), String> {
    let bodies = |name: &str| {
        TWIN_LIB
            .iter()
            .filter(|(known, _)| *known == name)
            .map(|(_, body)| (*body).to_owned())
            .collect()
    };
    let owner = OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
    let judge = |body: &str, assertions: Vec<OracleFact>, assertion: &OracleFact| {
        let reads = assertion_field_collection_reads(&assertion.text, "items", true, true);
        field_collection_compared_side_owner_dependent(
            "items",
            &reads,
            owner,
            &TestSummary {
                start_line: 1,
                ..test_with_body_assertions("t", body, assertions)
            },
            assertion,
            &|_, _, _| false,
            &bodies,
        )
    };
    let early = OracleFact {
        line: 4,
        ..oracle(
            "assert_eq!(c.items.len(), make_bag(20).items.len());",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )
    };
    let later = OracleFact {
        line: 5,
        ..oracle(
            "assert_eq!(c.items.len(), 1);",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )
    };
    let body = "fn t() {\nlet mut c = Bag::new();\nc.add(20);\nassert_eq!(c.items.len(), make_bag(20).items.len());\nassert_eq!(c.items.len(), 1);\n}";
    assert!(
        judge(body, vec![early.clone(), later.clone()], &early),
        "a later assertion does not lift the helper-fed compare"
    );
    assert!(
        !judge(body, vec![early, later.clone()], &later),
        "the later literal pin keeps its own verdict"
    );
    let block = OracleFact {
        line: 5,
        ..oracle(
            "assert_eq!(c.items.len(), { make_bag(20).items.len() });",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        )
    };
    let last_body = "fn t() {\nlet mut c = Bag::new();\nc.add(20);\nassert_eq!(c.items.len(), { make_bag(20).items.len() });\n}";
    assert!(
        judge(last_body, vec![block.clone()], &block),
        "the last assertion withholds a block-wrapped helper length"
    );
    Ok(())
}

/// #19582: a `format!("{:?}", ..)` or `.as_slice()` wrapper carried alike by
/// both operands hides the field read, so the comparison is judged as the
/// unwrapped operands. A wrapper on one side only, another format string, an
/// unreadable format, a literal or helper-free operand and a module-qualified
/// call keep the plain verdict (not dependent).
#[test]
fn identically_wrapped_operands_are_judged_unwrapped() -> Result<(), String> {
    for (setup, assertion, dependent) in [
        (
            "",
            r#"assert_eq!(format!("{:?}", c), format!("{:?}", make_bag(20)));"#,
            true,
        ),
        (
            "",
            r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", make_bag(20).items));"#,
            true,
        ),
        (
            "",
            r#"assert_eq!(format!("{:?}", c), format!("{:?}", Bag { items: make_bag(20).items }));"#,
            true,
        ),
        (
            "",
            r#"assert_eq!(format!("{:#?}", c.items), format!("{:#?}", make_bag(20).items));"#,
            true,
        ),
        (
            "",
            "assert_eq!(c.items.as_slice(), make_bag(20).items.as_slice());",
            true,
        ),
        (
            "",
            r#"assert_eq!(format!("{}", c.items), format!("{}", make_bag(20).items));"#,
            true,
        ),
        (
            "",
            "assert_eq!(make_bag(20).items.as_slice(), c.items.as_slice());",
            true,
        ),
        (
            "let mut d = Bag::new(); d.add(20);",
            r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", d.items));"#,
            true,
        ),
        // #19658: deeper nesting and the lossy readers `.len()`, `[N]` and
        // `.iter().collect::<Vec<_>>()`, carried alike by both sides.
        (
            "",
            r#"assert_eq!(format!("{:?}", format!("{:?}", format!("{:?}", c.items))), format!("{:?}", format!("{:?}", format!("{:?}", make_bag(20).items))));"#,
            true,
        ),
        (
            "",
            "assert_eq!(c.items.len(), make_bag(20).items.len());",
            true,
        ),
        (
            "",
            r#"assert_eq!(format!("{:?}", c.items.len()), format!("{:?}", make_bag(20).items.len()));"#,
            true,
        ),
        ("", "assert_eq!(c.items[0], make_bag(20).items[0]);", true),
        (
            "",
            "assert_eq!(c.items.iter().collect::<Vec<_>>(), make_bag(20).items.iter().collect::<Vec<_>>());",
            true,
        ),
        ("", "assert_eq!(c.items.len(), 1);", false),
        ("", "assert_eq!(c.items.len(), vec![21].len());", false),
        ("", "assert_eq!(c.items[0], 21);", false),
        ("", "assert_eq!(c.items[0], make_bag(20).items[1]);", false),
        (
            "",
            r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", vec![21]));"#,
            false,
        ),
        (
            "",
            r#"assert_eq!(format!("{:?}", c.items), "[21]");"#,
            false,
        ),
        ("", "assert_eq!(c.items.as_slice(), &[21]);", false),
        (
            "",
            "assert_eq!(c.items.as_slice(), vec![21].as_slice());",
            false,
        ),
        // #20422: a view of the whole collection comes off one side alone.
        (
            "",
            "assert_eq!(c.items.as_slice(), make_bag(20).items);",
            true,
        ),
        // Wrapped differently: not read.
        (
            "",
            r#"assert_eq!(format!("{:?}", c.items), format!("{:#?}", make_bag(20).items));"#,
            false,
        ),
        // #20422: an inline format argument is the local it names.
        (
            "",
            r#"assert_eq!(format!("{c:?}"), format!("{:?}", make_bag(20)));"#,
            true,
        ),
        // A module-qualified helper may be another function.
        (
            "",
            r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", other::make_bag(20).items));"#,
            false,
        ),
        (
            "",
            "assert_eq!(c.items.as_slice(), other::make_bag(20).items.as_slice());",
            false,
        ),
        // A helper that never reaches the owner is independent.
        (
            "",
            r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", free_items(21)));"#,
            false,
        ),
    ] {
        let body =
            format!("fn t() {{\nlet mut c = Bag::new();\nc.add(20);\n{setup}\n{assertion}\n}}");
        let test = TestSummary {
            start_line: 1,
            ..test_with_body_assertions(
                "t",
                &body,
                vec![OracleFact {
                    line: 5,
                    ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
                }],
            )
        };
        let bodies = |name: &str| {
            if name == "free_items" {
                return vec!["fn free_items(x: u32) -> Vec<u32> { vec![x] }".to_owned()];
            }
            TWIN_LIB
                .iter()
                .filter(|(known, _)| *known == name)
                .map(|(_, body)| (*body).to_owned())
                .collect()
        };
        let owner =
            OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
        assert_eq!(
            field_collection_wrapped_side_owner_dependent(
                "items",
                FieldReadMode {
                    count_reads: true,
                    append_write: true,
                },
                owner,
                &test,
                &test.assertions[0],
                &|_, _, _| false,
                &bodies,
            ),
            dependent,
            "{setup} {assertion}"
        );
    }
    Ok(())
}

/// #19658 item 1: an identically wrapped helper comparison is withheld
/// wherever it sits; a later assertion does not lift it.
#[test]
fn a_wrapped_comparison_before_a_later_assertion_is_withheld() -> Result<(), String> {
    for (assertion, later) in [
        (
            r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", make_bag(20).items));"#,
            "assert!(!c.items.is_empty());",
        ),
        (
            r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", make_bag(20).items));"#,
            "assert!(true);",
        ),
        (
            "assert_eq!(c.items.as_slice(), make_bag(20).items.as_slice());",
            "assert_eq!(c.items, vec![21]);",
        ),
        (
            "assert_eq!(c.items[0], make_bag(20).items[0]);",
            "assert_eq!(c.items, vec![21]);",
        ),
    ] {
        let body =
            format!("fn t() {{\nlet mut c = Bag::new();\nc.add(20);\n{assertion}\n{later}\n}}");
        let test = TestSummary {
            start_line: 1,
            ..test_with_body_assertions(
                "t",
                &body,
                vec![
                    OracleFact {
                        line: 4,
                        ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
                    },
                    OracleFact {
                        line: 5,
                        ..oracle(later, OracleKind::ExactValue, OracleStrength::Strong)
                    },
                ],
            )
        };
        let bodies = |name: &str| {
            TWIN_LIB
                .iter()
                .filter(|(known, _)| *known == name)
                .map(|(_, body)| (*body).to_owned())
                .collect()
        };
        let owner =
            OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
        assert!(
            field_collection_wrapped_side_owner_dependent(
                "items",
                FieldReadMode {
                    count_reads: true,
                    append_write: true,
                },
                owner,
                &test,
                &test.assertions[0],
                &|_, _, _| false,
                &bodies,
            ),
            "{assertion} then {later}"
        );
    }
    Ok(())
}

/// #19658: the macro-argument and literal-index readers behind the rewrite
/// window.
#[test]
fn macro_arguments_and_literal_indexes_are_read_in_place() {
    for (before, expected) in [
        ("let s = format!(\"    \",", true),
        ("println!(\"  \", 1,", true),
        ("assert_eq!(x,", true),
        ("write!(buf, \"  \",", true),
        ("let s = format!{\"  \",", true),
        ("let s = format!(\"  \", f(1,", false),
        ("let v = vec![1,", false),
        ("let v = consume(1,", false),
        ("format!(\"  \", 1); g(1,", false),
        ("let s = my_format!(\"  \",", false),
    ] {
        assert_eq!(read_only_macro_argument(before), expected, "{before}");
    }
    assert!(binds_by_reference("x; let ref mut first ="));
    assert!(!binds_by_reference("let first ="));
    assert!(!binds_by_reference("let prefix ="));
    assert_eq!(literal_index_rest("[0])"), Some(")"));
    assert_eq!(literal_index_rest("[ 12 ] = 4"), Some(" = 4"));
    assert_eq!(literal_index_rest("[i]"), None);
    assert_eq!(literal_index_rest("[]"), None);
    assert_eq!(literal_index_rest(".len()"), None);
}

/// #19582: only an `assert_eq!` whose operands carry the same admitted wrapper
/// is unwrapped, and a module-qualified call is told from a type-qualified one.
#[test]
fn wrapped_equality_unwrapping_reads_only_matching_wrappers() {
    for (text, expected) in [
        (
            r#"assert_eq!(format!("{:?}", a), format!("{:?}", b));"#,
            Some("assert_eq!(a, b)"),
        ),
        (
            r#"assert_eq!(format!("{}", a.f(1, 2)), format!("{}", b), "msg");"#,
            Some("assert_eq!(a.f(1, 2), b)"),
        ),
        (
            r#"assert_eq!(format!("{:#?}", a), format!("{:#?}", b));"#,
            Some("assert_eq!(a, b)"),
        ),
        (
            r#"assert_eq!(format!("{:#?}", a), format!("{:?}", b));"#,
            None,
        ),
        (
            "assert_eq!(a.as_slice(), b.as_slice());",
            Some("assert_eq!(a, b)"),
        ),
        (
            r#"assert_eq!(format!("{:?}", a.as_slice()), format!("{:?}", b.as_slice()));"#,
            Some("assert_eq!(a, b)"),
        ),
        (
            r#"assert_eq!(format!("{:?}", format!("{:?}", format!("{:?}", a))), format!("{:?}", format!("{:?}", format!("{:?}", b))));"#,
            Some("assert_eq!(a, b)"),
        ),
        ("assert_eq!(a.len(), b.len());", Some("assert_eq!(a, b)")),
        ("assert_eq!(a[0], b[0]);", Some("assert_eq!(a, b)")),
        (
            "assert_eq!(vec![1][0], b[0]);",
            Some("assert_eq!(vec![1], b)"),
        ),
        (
            "assert_eq!(a.iter().collect::<Vec<_>>(), b.iter().collect::<Vec<_>>());",
            Some("assert_eq!(a, b)"),
        ),
        ("assert_eq!(a[0], b[1]);", None),
        ("assert_eq!(a[i], b[i]);", None),
        ("assert_eq!(vec![1], vec![2]);", None),
        ("assert_eq!(a.len(), b);", None),
        (r#"assert_eq!(format!("{:?}", a), "[1]");"#, None),
        // #20422: a view of the whole collection on either side.
        ("assert_eq!(a.as_slice(), b);", Some("assert_eq!(a, b)")),
        (
            "assert_eq!(a.to_vec(), b.to_vec());",
            Some("assert_eq!(a, b)"),
        ),
        ("assert_eq!(&a[..], &b[..]);", Some("assert_eq!(a, b)")),
        ("assert_eq!(&a[..], b);", Some("assert_eq!(a, b)")),
        ("assert_eq!(&a, &b);", None),
        ("assert_eq!(a.to_vec(), vec![1]);", None),
        (
            "assert_eq!(a.contains(&f(1)), b.contains(&f(1)));",
            Some("assert_eq!(a, b)"),
        ),
        ("assert_eq!(a.contains(&1), b.contains(&2));", None),
        ("assert_eq!(a.contains(&1), true);", None),
        (
            r#"assert_eq!(format!("{a:?}"), format!("{b:?}"));"#,
            Some("assert_eq!(a, b)"),
        ),
        (
            r#"assert_eq!(format!("{a:?}"), format!("{:?}", b));"#,
            Some("assert_eq!(a, b)"),
        ),
        (r#"assert_eq!(format!("{a:?}"), format!("{b}"));"#, None),
        (r#"assert_eq!(format!("{a:>4}"), format!("{b:>4}"));"#, None),
        (r#"assert_eq!(format!("{:?}", a), format!("{}", b));"#, None),
        (
            r#"assert_ne!(format!("{:?}", a), format!("{:?}", b));"#,
            None,
        ),
        (
            r#"assert_eq!(format!("{:?} {}", a, 1), format!("{:?} {}", b, 1));"#,
            None,
        ),
        ("assert_eq!(a, b);", None),
    ] {
        assert_eq!(
            unwrap_identically_wrapped_equality(text).as_deref(),
            expected,
            "{text}"
        );
    }
    assert!(has_module_qualified_call("other::make_bag(20).items"));
    assert!(has_module_qualified_call("crate::util::build (1)"));
    assert!(!has_module_qualified_call("Bag::new()"));
    assert!(!has_module_qualified_call("Vec::<u8>::new()"));
    assert!(!has_module_qualified_call(r#"format!("a::b(1)", c.items)"#));
    assert!(!has_module_qualified_call("c.items"));
}

/// #19097: a turbofish generic list is one argument group, so its comma
/// does not split an assertion operand; a `->` inside it does not close it.
#[test]
fn turbofish_generic_commas_do_not_split_arguments() {
    for (text, expected) in [
        (
            "c.items, Ok::<_, ()>(x).unwrap()",
            vec!["c.items", "Ok::<_, ()>(x).unwrap()"],
        ),
        (
            "Result::<_, ()>::Ok(x).unwrap(), c.items",
            vec!["Result::<_, ()>::Ok(x).unwrap()", "c.items"],
        ),
        ("f::<Vec<u8>, ()>(), 1", vec!["f::<Vec<u8>, ()>()", "1"]),
        (
            "g::<fn() -> u8, u8>(), 2",
            vec!["g::<fn() -> u8, u8>()", "2"],
        ),
        ("a < b, c > d", vec!["a < b", "c > d"]),
        (
            "x :: < u8 , u16 > ( ), 3",
            vec!["x :: < u8 , u16 > ( )", "3"],
        ),
    ] {
        assert_eq!(split_top_level_arguments(text), Some(expected), "{text}");
    }
}

/// #18003: judge whether `binding` is independent of the owner `add` at the
/// last line of a test body, with `lib` standing for the crate's functions.
fn twin_independent(lines: &str, binding: &str, lib: &[(&str, &str)], fed: &[&str]) -> bool {
    let body = format!("fn t() {{\n{lines}\n    assert_eq!(c.items, d.items);\n}}");
    let test = TestSummary {
        start_line: 1,
        ..test_with_body_assertions("t", &body, Vec::new())
    };
    let bodies = |name: &str| -> Vec<String> {
        lib.iter()
            .filter(|(fn_name, _)| *fn_name == name)
            .map(|(_, body)| (*body).to_string())
            .collect()
    };
    let owner_fed: std::collections::BTreeMap<&str, Option<&str>> =
        fed.iter().map(|name| (*name, None)).collect();
    TwinIndependence {
        test: &test,
        assertion_text: "assert_eq!(c.items, d.items);",
        owner: "add",
        path: "items",
        read_line: body.lines().count() - 1,
        callee_bodies: &bodies,
        owner_fed: &owner_fed,
        body_cache: std::cell::RefCell::new(std::collections::BTreeMap::new()),
        visiting: std::cell::RefCell::new(Vec::new()),
    }
    .binding_independent(binding, 0)
}

const TWIN_LIB: &[(&str, &str)] = &[
    (
        "make_bag",
        "fn make_bag(x: u32) -> Bag { let mut b = Bag::new(); b.add(x); b }",
    ),
    (
        "other::make_bag",
        "fn make_bag(x: u32) -> Bag { Bag { items: vec![x] } }",
    ),
    (
        "raw_bag",
        "fn raw_bag(x: u32) -> Bag { Bag { items: vec![x] } }",
    ),
    ("mk2", "fn mk2(x: u32) -> Bag { make_bag(x) }"),
    (
        "cond_bag",
        "fn cond_bag(x: i32) -> Bag { if x > 100 { let mut b = Bag::new(); b.add(x); b } else { raw_bag(x as u32) } }",
    ),
    (
        "with",
        "fn with(mut self, x: u32) -> Self { self.add(x); self }",
    ),
    (
        "with_items",
        "fn with_items(items: Vec<u32>) -> Self { Bag { items } }",
    ),
    (
        "expected",
        "fn expected() -> Bag { Bag { items: vec![21] } }",
    ),
    (
        "items_of",
        "fn items_of(x: u32) -> Vec<u32> { make_bag(x).items }",
    ),
    ("via_helper", "fn via_helper() -> Bag { make_bag(1) }"),
    ("deep", "fn deep() -> Bag { via_helper() }"),
    ("new", "fn new() -> Self { Bag { items: Vec::new() } }"),
    ("fill", "fn fill(b: &mut Bag) { b.add(1); }"),
    ("touch", "fn touch(b: &mut Bag) { b.items.clear(); }"),
];

/// #18413: a compared block, `if` or `match` side is read as a whole-object
/// operand by the extractor but builds values ripr does not follow.
#[test]
fn a_block_if_or_match_compared_side_cannot_confirm_an_effect() {
    let blocked = |side: &str| compares_block_expression(&format!("assert_eq!(c.items, {side});"));
    assert!(blocked("{ make_bag(20).items }"));
    assert!(blocked("{ let b = make_bag(20);\nb.items }"));
    assert!(blocked("if true { make_bag(20).items } else { vec![] }"));
    assert!(blocked("match 1 { _ => make_bag(20).items }"));
    assert!(blocked("&{ make_bag(20).items }"));
    assert!(blocked("({ make_bag(20).items })"));
    assert!(blocked("(if true { make_bag(20).items } else { vec![] })"));
    assert!(blocked("(match 1 { _ => make_bag(20).items })"));
    assert!(blocked("(unsafe { make_bag(20).items })"));
    assert!(blocked("(({ make_bag(20).items }))"));
    assert!(blocked(
        "*&(if true { make_bag(20).items } else { vec![] })"
    ));
    assert!(blocked("std::convert::identity({ make_bag(20).items })"));
    assert!(blocked("Vec::from({ make_bag(20).items })"));
    assert!(blocked("vec!{make_bag(20).items}.concat()"));
    // Identifier lookalikes are not keywords.
    assert!(!blocked("iffy"));
    assert!(!blocked("matcher.items"));
    assert!(!blocked("format_it()"));
    assert!(compares_block_expression(
        "assert_eq!({ make_bag(20).items }, c.items);"
    ));
    // Struct literals, literals, paths and calls are not block expressions.
    assert!(!blocked("Bag { items: vec![21] }.items"));
    assert!(!blocked("vec![21]"));
    assert!(!blocked("Vec::from([21])"));
    assert!(!blocked("EXPECTED"));
    assert!(!blocked("expected()"));
    assert!(!compares_block_expression(
        "assert_eq!(c, Bag { items: vec![21] });"
    ));
    // Macros the side splitter does not know, generic commas and `const`
    // blocks still refuse.
    for text in [
        "debug_assert_eq!(c.items, { make_bag(20).items });",
        "pretty_assertions::assert_eq!(c.items, { make_bag(20).items });",
        "assert_eq!(c.items.iter().copied().collect::<HashMap<_, _>>(), { make_bag(20).items });",
        "assert_ne!(c.items, { make_bag(20).items });",
        "assert_eq!(c.items, const { make_bag(20).items });",
        "assert_eq!(c.items, 'a: { make_bag(20).items });",
        "assert_eq!(\n    c.items,\n    {\n        make_bag(20).items\n    }\n);",
    ] {
        assert!(compares_block_expression(text), "{text}");
    }
    // Braces inside strings, comments and format messages are not blocks.
    for text in [
        r#"assert_eq!(c.items, vec![20], "{x} {}", "{");"#,
        "assert_eq!(c.items, vec![20]); // { make_bag(20).items }",
        r#"assert_eq!(c.items, vec![20], "if { match }");"#,
        r##"assert_eq!(c.items, vec![20], r#"{"#);"##,
        "assert_eq!(c.first, Some('{'));",
    ] {
        assert!(!compares_block_expression(text), "{text}");
    }
}

#[test]
fn a_twin_built_without_the_owner_is_independent() {
    let ok = |lines: &str| twin_independent(lines, "d", TWIN_LIB, &["c"]);
    assert!(ok("    let d = Bag { items: vec![20] };"));
    assert!(ok("    let d = Bag::new();"));
    assert!(ok("    let d = Bag::with_items(vec![21]);"));
    // A same-file fixture helper that never reaches the owner.
    assert!(ok("    let d = expected();"));
    // A std constructor no crate function declares.
    assert!(ok("    let d = Bag::from_iter(vec![21]);"));
    // An alias of a literal-built binding is judged through the alias.
    assert!(ok("    let e = Bag { items: vec![21] };\n    let d = e;"));
    // A shadowing `let` replaces an owner-fed earlier one.
    assert!(ok(
        "    let mut d = Bag::new();\n    d.add(20);\n    let d = Bag::with_items(vec![21]);"
    ));
    // A `&mut` borrow handed to a callee that never reaches the owner.
    assert!(ok("    let mut d = Bag::new();\n    touch(&mut d);"));
    // A reassignment to an independent value.
    assert!(ok("    let mut d = make_bag(1);\n    d = Bag::new();"));
}

#[test]
fn twin_reassignments_and_aliases_use_the_binding_visible_at_the_read() {
    let ok = |lines: &str| twin_independent(lines, "d", TWIN_LIB, &["c"]);
    assert!(!ok(
        "let d = make_bag(20); { let mut d = expected(); d = expected(); let _ = d; }"
    ));
    // #18414's twin history fails closed on definitions at mixed block
    // depths, so a closed-block shadow or a shadowed alias source leaves the
    // live value unresolved: an over-narrowing that never credits.
    assert!(!ok(
        "let d = ((expected())); { let (d,) = (make_bag(20),); let _ = d; }"
    ));
    assert!(!ok(
        "let mut d = expected(); { let d = { d = make_bag(20); expected() }; let _ = d; }"
    ));
    assert!(!ok(
        "let d = expected(); { let mut d = Bag::new(); d.add(20); }"
    ));
    assert!(!ok("let mut d = expected(); { d = make_bag(20); }"));
    assert!(!ok("let mut d = make_bag(20); { d = expected(); }"));
    assert!(!ok("let mut d = make_bag(20); if flag { d = expected(); }"));
    assert!(!ok("let e = make_bag(20); let d = e; let e = expected();"));
    assert!(!ok("let e = expected(); let d = e; let e = make_bag(20);"));
}

#[test]
fn a_twin_built_through_the_owner_out_of_sight_is_unresolved() {
    let bad = |lines: &str| !twin_independent(lines, "d", TWIN_LIB, &["c"]);
    assert!(bad("    let d = make_bag(20);"));
    assert!(bad("    let d = Bag::new().with(20);"));
    assert!(bad("    let d = c.clone();"));
    assert!(bad("    let d = c;"));
    // One level deeper than the helper's own body is still seen, two is not.
    assert!(bad("    let d = via_helper();"));
    assert!(bad("    let d = deep();"));
    assert!(bad("    let d = { let mut x = Bag::new(); x };"));
    assert!(bad(
        "    let d = if ready { Bag::new() } else { Bag::new() };"
    ));
    // An alias of an owner-fed or helper-built binding.
    assert!(bad("    let e = make_bag(20);\n    let d = e;"));
    assert!(bad(
        "    let mut e = Bag::new();\n    e.add(20);\n    let d = e;"
    ));
    // A reassignment, not just the last `let`, decides.
    assert!(bad("    let mut d = Bag::new();\n    d = make_bag(20);"));
    // A pattern `let` cannot be traced to its element.
    assert!(bad("    let (d, _k) = (make_bag(20), 1);"));
    assert!(bad("    let d: Bag;"));
    // A `&mut` escape to a callee that reaches the owner, or to none at all.
    assert!(bad("    let mut d = Bag::new();\n    fill(&mut d);"));
    assert!(bad("    let mut d = Bag::new();\n    let r = &mut d;"));
    // An argument that is itself owner-built.
    assert!(bad(
        "    let e = make_bag(1);\n    let d = Bag::with_items(e.items);"
    ));
    // Shadowed the other way round: the live `let` is the helper.
    assert!(bad("    let d = Bag::new();\n    let d = make_bag(1);"));
}

#[test]
fn an_unresolvable_callee_fails_closed() {
    let bad = |lines: &str| !twin_independent(lines, "d", TWIN_LIB, &["c"]);
    // An import alias or any name the crate does not declare is unresolved.
    assert!(bad("    let d = mb(20);"));
    assert!(bad("    let d = external::make(20);"));
    // A local closure called with a `&mut` borrow hides its body.
    assert!(bad(
        "    let mut d = Bag::new();\n    let f = |b: &mut Bag| b.add(20);\n    f(&mut d);"
    ));
    // The owner named as a function pointer.
    assert!(bad(
        "    let mut d = Bag::new();\n    let f = Bag::add;\n    f(&mut d, 20);"
    ));
    assert!(bad(
        "    let d = [20].into_iter().fold(Bag::new(), Bag::with);"
    ));
}

/// #18003 re-review: a crate `new` that builds with `Vec::new()` must not
/// make every call named `new` resolve to itself and read as unresolved.
#[test]
fn a_call_resolves_by_its_path_qualifier_not_its_bare_name() {
    let lib: &[(&str, &str)] = &[
        (
            "Bag::new",
            "fn new() -> Self { Self { items: Vec::new() } }",
        ),
        ("new", "fn new() -> Self { Self { items: Vec::new() } }"),
        (
            "mk",
            "fn mk(v: u32) -> Vec<u32> { let mut o = Vec::new(); o.push(v); o }",
        ),
        ("make", "fn make() -> Bag { Bag::new() }"),
    ];
    let ok = |lines: &str| twin_independent(lines, "d", lib, &["c"]);
    assert!(ok("    let mut d = Bag::new();\n    d.items.push(21);"));
    assert!(ok("    let d = Bag { items: mk(21) };"));
    assert!(ok("    let d = make();"));
    assert!(ok("    let d = Vec::<u32>::new();"));
    assert!(ok("    let d = String::from(\"x\");"));
    // A trait path or method named like the std call still resolves by name.
    let dependent: &[(&str, &str)] = &[
        ("Fill::push", "fn push(&mut self, x: u32) { self.add(x) }"),
        ("push", "fn push(&mut self, x: u32) { self.add(x) }"),
        ("extend", "fn extend(&mut self, x: u32) { self.add(x) }"),
    ];
    assert!(!twin_independent(
        "    let mut d = Bag::new();\n    Fill::push(&mut d, 1);",
        "d",
        dependent,
        &["c"]
    ));
    assert!(!twin_independent(
        "    let mut d = Bag::new();\n    d.extend(1);",
        "d",
        dependent,
        &["c"]
    ));
    // A local named like a longer callee does not hide it (`let dx`).
    assert!(ok("    let dx = 1;\n    let d = make();"));
}

#[test]
fn a_helper_that_names_the_owner_as_a_pointer_is_unresolved() {
    let lib: &[(&str, &str)] = &[
        (
            "feed_ptr",
            "fn feed_ptr(b: &mut Bag, x: u32) { let f = Bag::add; f(b, x); }",
        ),
        (
            "feed_map",
            "fn feed_map(b: &mut Bag) { [1].iter().copied().for_each(|v| Bag::add(b, v)); }",
        ),
    ];
    assert!(!twin_independent(
        "    let mut d = Bag::new();\n    feed_ptr(&mut d, 20);",
        "d",
        lib,
        &["c"]
    ));
    assert!(!twin_independent(
        "    let mut d = Bag::new();\n    feed_map(&mut d);",
        "d",
        lib,
        &["c"]
    ));
}

#[test]
fn a_later_statement_mixing_the_twin_with_an_owner_fed_side_is_dependent() {
    let bad = |lines: &str| !twin_independent(lines, "d", TWIN_LIB, &["c"]);
    assert!(bad(
        "    let mut d = Bag::new();\n    std::mem::swap(&mut d, &mut c);"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d = std::mem::replace(&mut c, Bag::new());"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.items.extend(c.items.iter().copied());"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.items = c.items.clone();"
    ));
    // Struct update from an owner-fed side, and a field fed by it.
    assert!(bad("    let d = Bag { ..c.clone() };"));
    assert!(bad("    let d = Bag { items: c };"));
}

#[test]
fn a_same_named_method_on_another_type_does_not_hide_a_twin() {
    // `Other::add` is not the owner's body, but a callee named like the owner
    // is refused outright rather than resolved by type.
    let lib: &[(&str, &str)] = &[(
        "other_bag",
        "fn other_bag() -> Other { let mut o = Other::new(); o.add(20); o }",
    )];
    assert!(!twin_independent(
        "    let d = other_bag();",
        "d",
        lib,
        &["c"]
    ));
    // A binding of another type built with a literal stays independent.
    assert!(twin_independent(
        "    let d = Other { items: vec![21] };",
        "d",
        lib,
        &["c"]
    ));
}

/// #18003 publisher review: operator overloads, std methods that dispatch to
/// a crate trait impl under another name, and crate macros may all run the
/// owner out of sight.
#[test]
fn operators_dispatched_traits_and_crate_macros_reach_the_owner() {
    let lib: &[(&str, &str)] = &[
        (
            "add_assign",
            "fn add_assign(&mut self, x: u32) { self.add(x); }",
        ),
        (
            "shl",
            "fn shl(mut self, x: u32) -> Bag { self.add(x); self }",
        ),
        (
            "from_iter",
            "fn from_iter<I>(i: I) -> Bag { let mut b = Bag::new(); for x in i { b.add(x); } b }",
        ),
        (
            "from",
            "fn from(x: u32) -> Bag { let mut b = Bag::new(); b.add(x); b }",
        ),
        (
            "via_macro",
            "fn via_macro(x: u32) -> Bag { let mut b = Bag::new(); fill_m!(b, x); b }",
        ),
        (
            "via_op",
            "fn via_op(x: u32) -> Bag { let mut b = Bag::new(); b += x; b }",
        ),
    ];
    let bad = |lines: &str| !twin_independent(lines, "d", lib, &["c"]);
    assert!(bad("    let mut d = Bag::new();\n    d += 20;"));
    assert!(bad("    let d = Bag::new() << 20;"));
    assert!(bad("    let d: Bag = vec![20].into_iter().collect();"));
    assert!(bad("    let d: Bag = 20.into();"));
    assert!(bad("    let d = via_macro(20);"));
    assert!(bad("    let d = via_op(20);"));
    assert!(bad("    let mut d = Bag::new();\n    fill_m!(d, 20);"));
    assert!(bad("    let d = bag![20];"));
    // A std method backed by a crate Clone or Default impl that runs the owner.
    let backed: &[(&str, &str)] = &[
        (
            "clone",
            "fn clone(&self) -> Bag { let mut b = Bag::new(); b.add(20); b }",
        ),
        (
            "default",
            "fn default() -> Bag { let mut b = Bag::new(); b.add(20); b }",
        ),
    ];
    let bad_backed = |lines: &str| !twin_independent(lines, "d", backed, &["c"]);
    assert!(bad_backed(
        "    let e = Bag { items: vec![20] };\n    let d = e.to_owned();"
    ));
    assert!(bad_backed(
        "    let o: Option<Bag> = None;\n    let d = o.unwrap_or_default();"
    ));
    // Without such impls the same shapes stay independent.
    let ok = |lines: &str| twin_independent(lines, "d", &[], &["c"]);
    assert!(ok("    let mut d = Bag::new();\n    d.items.push(20 + 0);"));
    assert!(ok(
        "    let d = Bag { items: vec![20].into_iter().collect() };"
    ));
    assert!(ok("    let d = Bag { items: vec![20] }.clone();"));
    assert!(ok(
        "    let d = Some(Bag { items: vec![20] }).expect(\"ok\");"
    ));
    assert!(ok("    let d = Bag { items: format!(\"x\").into() };"));
    // A binding to a numeric literal feeding the twin.
    assert!(ok("    let x = 20;\n    let d = Bag { items: vec![x] };"));
    assert!(ok("    let x = 20u32;\n    let d = Some(vec![x]);"));
    // A range or a method on a literal is not a literal.
    let owner_lib: &[(&str, &str)] = &[(
        "make_bag",
        "fn make_bag(x: u32) -> Bag { let mut b = Bag::new(); b.add(x); b }",
    )];
    let bad_lib = |lines: &str| !twin_independent(lines, "d", owner_lib, &["c"]);
    assert!(bad_lib(
        "    let n = make_bag(20).items[0];\n    let r = 0..n;\n    let d = Bag { items: vec![r.end] };"
    ));
    assert!(bad_lib(
        "    let n = make_bag(20).items[0];\n    let r = 1.max(n);\n    let d = Bag { items: vec![r] };"
    ));
    assert!(twin_numeric_literal("1_000u64"));
    assert!(twin_numeric_literal("1.5f32"));
    assert!(!twin_numeric_literal("0..n"));
    assert!(!twin_numeric_literal("1.max"));
    assert!(!twin_numeric_literal("20abc"));
}

/// #19377: a helper call written inline in a method argument on the twin is
/// judged for owner independence like the let-bound and `&mut` forms.
#[test]
fn a_helper_call_inline_in_a_twin_method_argument_is_judged() {
    let ok = |lines: &str| twin_independent(lines, "d", TWIN_LIB, &["c"]);
    let bad = |lines: &str| !twin_independent(lines, "d", TWIN_LIB, &["c"]);
    let twin = "    let mut d = Bag { items: vec![] };\n";
    let fresh = "    let mut d = Bag::new();\n";
    for head in [twin, fresh] {
        assert!(bad(&format!(
            "{head}    d.items.extend(make_bag(20).items);"
        )));
        assert!(bad(&format!(
            "{head}    d.items.extend(make_bag::<u32>(20).items);"
        )));
        assert!(bad(&format!("{head}    d.items.extend(items_of(20));")));
        assert!(bad(&format!("{head}    d.items.push(items_of(20)[0]);")));
        assert!(bad(&format!(
            "{head}    d.items.append(&mut make_bag(20).items);"
        )));
        assert!(bad(&format!(
            "    let n = 20;\n{head}    d.items.extend(make_bag(n).items);"
        )));
        assert!(bad(&format!("{head}    d.items.extend(unresolved(20));")));
        // An all-caps static fn pointer is not a constructor.
        assert!(bad(&format!("{head}    d.items.extend(MAKE(20).items);")));
        // A local closure bound to an uppercase name is judged like any
        // local closure.
        assert!(bad(&format!(
            "{head}    let Make = |n: u32| make_bag(n);\n    d.items.extend(Make(20).items);"
        )));
    }
    // The compared side may be a clone of the twin's field.
    assert!(bad(&format!(
        "{twin}    d.items.extend(make_bag(20).items);\n    let _ = d.items.clone();"
    )));
    // Owner-free arguments keep their credit.
    for head in [twin, fresh] {
        assert!(ok(&format!("{head}    d.items.extend(vec![21]);")));
        assert!(ok(&format!("{head}    d.items.push(21);")));
        // A tuple pattern after `let` is not a call.
        assert!(ok(&format!(
            "{head}    d.items.push(21);\n    let (..) = (d.items.len(), 1);"
        )));
        assert!(ok(&format!("{head}    d.items.extend(expected().items);")));
        assert!(ok(&format!("{head}    d.items.extend(Vec::<u32>::new());")));
        assert!(ok(&format!("{head}    d.items.push(Some(21).unwrap());")));
        assert!(ok(&format!(
            "{head}    d.items.push(Line(Sku(\"B\".to_string()), 2));"
        )));
    }
}

/// #19677: a parenthesized callee (`(make_bag)(20)`) runs the helper like
/// the plain call, so it is judged the same way; a name passed as an argument
/// to a call whose result is called (`apply(make_bag)(20)`) is not its callee.
#[test]
fn a_parenthesized_helper_call_in_a_twin_argument_is_judged() {
    let ok = |lines: &str| twin_independent(lines, "d", TWIN_LIB, &["c"]);
    let bad = |lines: &str| !twin_independent(lines, "d", TWIN_LIB, &["c"]);
    let twin = "    let mut d = Bag { items: vec![] };\n";
    let fresh = "    let mut d = Bag::new();\n";
    for head in [twin, fresh] {
        assert!(bad(&format!(
            "{head}    d.items.extend((make_bag)(20).items);"
        )));
        assert!(bad(&format!(
            "{head}    d.items.extend(( make_bag )(20).items);"
        )));
        assert!(bad(&format!(
            "{head}    d.items.extend(((make_bag))(20).items);"
        )));
        assert!(bad(&format!("{head}    d.items.extend((items_of)(20));")));
        // Owner-free parenthesized callees keep their credit.
        assert!(ok(&format!(
            "{head}    d.items.extend((expected)().items);"
        )));
    }
    // The let-bound spelling was already withheld.
    assert!(bad(
        "    let b = (make_bag)(20);\n    let mut d = Bag::new();\n    d.items.extend(b.items);"
    ));
    assert!(twin_parenthesized_call("x.extend((", ")(20)"));
    assert!(twin_parenthesized_call("x.extend((( ", " ))(20)"));
    assert!(twin_parenthesized_call("let b = (", ")(20)"));
    assert!(!twin_parenthesized_call("x.extend(apply(", ")(20)"));
    assert!(!twin_parenthesized_call("x.extend((", ").items"));
    assert!(!twin_parenthesized_call("x.extend(v[0](", ")(20)"));
    // A keyword, `=>`, `->`, a spaced comparison and a prefix `!` group;
    // a turbofish, a macro name and an unspaced `>` call.
    for before in [
        "return (",
        "if (",
        "match (",
        "x => (",
        "-> (",
        "a > (",
        "x.extend(!(",
    ] {
        assert!(twin_parenthesized_call(before, ")(20)"), "{before}");
    }
    for before in ["x.extend(f::<u8>(", "x.extend(vec!(", "x.extend(a>("] {
        assert!(!twin_parenthesized_call(before, ")(20)"), "{before}");
    }
}

/// #18003 queue ejection: a twin whose compared field is wholly replaced
/// after the owner ran (`clear` or an assignment at the declaration's own
/// depth) is judged only by what follows, so it keeps credit; a rewrite in a
/// nested block, or owner work after it, does not.
#[test]
fn a_field_rewritten_after_the_owner_is_judged_from_the_rewrite() {
    let ok = |lines: &str| twin_independent(lines, "d", TWIN_LIB, &["c"]);
    let bad = |lines: &str| !twin_independent(lines, "d", TWIN_LIB, &["c"]);
    assert!(ok(
        "    let mut d = Bag::new();\n    d.add(20);\n    d.items.clear();\n    d.items.push(20);"
    ));
    assert!(ok(
        "    let mut d = Bag::new();\n    d.add(20);\n    d.items.clear(); d.items.push(20);"
    ));
    assert!(ok("    let mut d = make_bag(20);\n    d.items = vec![20];"));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    if ready() { d.items.clear(); }\n    d.items.push(20);"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.items.clear();\n    d.add(20);"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    d.items = make_bag(20).items;"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    d.items = c.items.clone();"
    ));
    // A snapshot taken before the rewrite carries the owner's effect back.
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    let snap = d.items.clone();\n    d.items.clear();\n    d.items.extend(snap);"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    let snap = d.items.clone();\n    let kept = snap;\n    d.items.clear();\n    d.items.extend(kept);"
    ));
    // A snapshot held in another binding's field and assigned back as the
    // rewrite itself.
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    let mut e = Bag::new();\n    e.items = d.items.clone();\n    d.items.clear();\n    d.items = e.items;"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    let mut e = Bag::new();\n    e.items = d.items.clone();\n    d.items = e.items;"
    ));
    // A value declared independently after the rewrite is not a snapshot.
    assert!(ok(
        "    let mut d = Bag::new();\n    d.add(20);\n    d.items.clear();\n    let x = 20;\n    d.items.push(x);"
    ));
    // Owner work without a rewrite stays dependent.
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    d.items.sort();"
    ));
}

/// #18003 review: the live definition of a twin is not simply the textually
/// last `let` or reassignment. One inside an `if`, an inner block or a loop
/// body may not run or may not reach the read, so the owner-built outer
/// definition can still be the compared value.
#[test]
fn a_nested_rebinding_does_not_replace_an_owner_built_twin() {
    let ok = |lines: &str| twin_independent(lines, "d", TWIN_LIB, &["c"]);
    let bad = |lines: &str| !twin_independent(lines, "d", TWIN_LIB, &["c"]);
    assert!(bad("    let d = make_bag(20);"));
    assert!(bad(
        "    let mut d = make_bag(20);\n    if flag() { d = Bag::new(); }"
    ));
    assert!(bad(
        "    let d = make_bag(20);\n    { let d = Bag::new(); let _ = d.items.len(); }"
    ));
    assert!(bad(
        "    let mut d = make_bag(20);\n    for _ in 0..0 { d = Bag::new(); }"
    ));
    // An assignment in a match arm or a closure body cannot be traced.
    assert!(bad(
        "    let mut d = Bag::new();\n    match k { 1 => d = make_bag(20), _ => {} }"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    let mut f = || d = make_bag(20);\n    f();"
    ));
    // A same-depth reassignment still replaces the earlier definition.
    assert!(ok("    let mut d = make_bag(20);\n    d = Bag::new();"));
}

/// #18003 CodeRabbit review: values fed into the twin, turbofish calls,
/// repeat-count `vec!`, shadowed aliases, uppercase snapshots and a crate
/// type named like a std one.
#[test]
fn values_fed_into_a_twin_are_traced() {
    let ok = |lines: &str| twin_independent(lines, "d", TWIN_LIB, &["c"]);
    let bad = |lines: &str| !twin_independent(lines, "d", TWIN_LIB, &["c"]);
    assert!(bad(
        "    let e = make_bag(20);\n    let mut d = Bag::new();\n    d.items.extend(e.items);"
    ));
    assert!(ok(
        "    let e = Bag { items: vec![20] };\n    let mut d = Bag::new();\n    d.items.extend(e.items);"
    ));
    assert!(bad("    let d = make_bag::<u32>(20);"));
    assert!(ok("    let d = Bag { items: Vec::<u32>::new() };"));
    assert!(bad(
        "    let d = Bag { items: vec![20; make_bag(20).items.len()] };"
    ));
    assert!(ok("    let d = Bag { items: vec![20; 1] };"));
    assert!(bad(
        "    let e = make_bag(20);\n    let d = e;\n    let e = Bag::new();"
    ));
    assert!(bad(
        "    let mut d = Bag::new();\n    d.add(20);\n    let Saved = d.items.clone();\n    d.items.clear();\n    d.items.extend(Saved);"
    ));
    let crate_vec: &[(&str, &str)] = &[
        ("Vec::new", "fn new() -> Vec { make_bag(20).items }"),
        (
            "make_bag",
            "fn make_bag(x: u32) -> Bag { let mut b = Bag::new(); b.add(x); b }",
        ),
    ];
    assert!(!twin_independent(
        "    let d = Bag { items: crate::Vec::new() };",
        "d",
        crate_vec,
        &["c"]
    ));
}

/// #19658 item 3: a wrapped expected value bound once to a plain local is
/// read in place, so it is judged like the inline form. A `mut`, shadowed,
/// destructured or differently wrapped local keeps the plain verdict.
#[test]
fn a_bound_wrapped_expected_value_is_read_in_place() -> Result<(), String> {
    for (setup, assertion, dependent) in [
        (
            r#"let exp = format!("{:?}", make_bag(20).items);"#,
            r#"assert_eq!(format!("{:?}", c.items), exp);"#,
            true,
        ),
        (
            r#"let exp: String = format!("{:?}", make_bag(20).items);"#,
            r#"assert_eq!(exp, format!("{:?}", c.items));"#,
            true,
        ),
        (
            "let exp = make_bag(20).items.len();",
            "assert_eq!(c.items.len(), exp);",
            true,
        ),
        // Both sides bound to locals first (#19795 review). Both are read in
        // place, and since #19658 item 1 the `let act = format!(.., c.items)`
        // statement between the owner call and the assertion is a read of
        // `c`, not a possible rewrite, so the refusal fires.
        (
            r#"let act = format!("{:?}", c.items); let exp = format!("{:?}", make_bag(20).items);"#,
            "assert_eq!(act, exp);",
            true,
        ),
        (
            r#"let act = format!("{:?}", c.items); let exp = format!("{:?}", vec![21]);"#,
            "assert_eq!(act, exp);",
            false,
        ),
        (
            r#"let exp = format!("{:?}", vec![21]);"#,
            r#"assert_eq!(format!("{:?}", c.items), exp);"#,
            false,
        ),
        (
            r#"let exp = format!("{:#?}", make_bag(20).items);"#,
            r#"assert_eq!(format!("{:?}", c.items), exp);"#,
            false,
        ),
        (
            r#"let mut exp = format!("{:?}", make_bag(20).items);"#,
            r#"assert_eq!(format!("{:?}", c.items), exp);"#,
            false,
        ),
        (
            r#"let exp = format!("{:?}", vec![21]); let exp = format!("{:?}", make_bag(20).items);"#,
            r#"assert_eq!(format!("{:?}", c.items), exp);"#,
            false,
        ),
        (
            r#"let (exp, _) = (format!("{:?}", make_bag(20).items), 0);"#,
            r#"assert_eq!(format!("{:?}", c.items), exp);"#,
            false,
        ),
    ] {
        let body =
            format!("fn t() {{\nlet mut c = Bag::new();\nc.add(20);\n{setup}\n{assertion}\n}}");
        let test = TestSummary {
            start_line: 1,
            ..test_with_body_assertions(
                "t",
                &body,
                vec![OracleFact {
                    line: 5,
                    ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
                }],
            )
        };
        let bodies = |name: &str| {
            TWIN_LIB
                .iter()
                .filter(|(known, _)| *known == name)
                .map(|(_, body)| (*body).to_owned())
                .collect()
        };
        let owner =
            OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
        assert_eq!(
            field_collection_wrapped_side_owner_dependent(
                "items",
                FieldReadMode {
                    count_reads: true,
                    append_write: true,
                },
                owner,
                &test,
                &test.assertions[0],
                &|_, _, _| false,
                &bodies,
            ),
            dependent,
            "{setup} {assertion}"
        );
    }
    Ok(())
}

/// #19658: a same-file helper's assertion (`fn check(b: &Bag)` called as
/// `check(&c)`) names the helper's parameter, so the owner-fed checks cannot
/// bind it to the receiver the test ran the owner on. A wrapped comparison
/// of the field against anything but literals is withheld there; the same
/// comparison written in the test, or one against literals, keeps the plain
/// verdict.
#[test]
fn a_wrapped_comparison_in_a_test_helper_is_withheld() -> Result<(), String> {
    let owner = OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
    let bodies = |name: &str| {
        TWIN_LIB
            .iter()
            .filter(|(known, _)| *known == name)
            .map(|(_, body)| (*body).to_owned())
            .collect()
    };
    let judge = |assertion: &str, line: usize, body: &str| {
        let test = TestSummary {
            start_line: 1,
            end_line: 5,
            ..test_with_body_assertions(
                "t",
                body,
                vec![OracleFact {
                    line,
                    ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
                }],
            )
        };
        field_collection_wrapped_side_owner_dependent(
            "items",
            FieldReadMode {
                count_reads: true,
                append_write: true,
            },
            owner,
            &test,
            &test.assertions[0],
            &|_, _, _| false,
            &bodies,
        )
    };
    let called = "fn t() {\nlet mut c = Bag::new();\nc.add(20);\ncheck(&c);\n}";
    for (assertion, withheld) in [
        (
            r#"assert_eq!(format!("{:?}", b.items), format!("{:?}", make_bag(20).items));"#,
            true,
        ),
        (
            r#"assert_eq!(format!("{:?}", b.items), format!("{:?}", exp.items));"#,
            true,
        ),
        (
            r#"assert_eq!(b.items.as_slice(), make_bag(20).items.as_slice());"#,
            true,
        ),
        (
            r#"assert_eq!(format!("{:?}", make_bag(20).items), format!("{:?}", b.items));"#,
            true,
        ),
        (
            r#"assert_eq!(format!("{:?}", b.items), format!("{:?}", vec![21]));"#,
            false,
        ),
        (
            r#"assert_eq!(format!("{:?}", b.items), format!("{:?}", [21u32, 0x2]));"#,
            false,
        ),
        (
            r#"assert_eq!(format!("{:?}", b.items), format!("{:?}", vec!["a", "b"]));"#,
            false,
        ),
    ] {
        assert_eq!(judge(assertion, 9, called), withheld, "{assertion}");
    }
    // Written in the test itself, the literal comparison keeps its credit.
    let inline = r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", vec![21]));"#;
    let body = format!("fn t() {{\nlet mut c = Bag::new();\nc.add(20);\n{inline}\n}}");
    assert!(!judge(inline, 4, &body));
    // A test whose span is off but whose body holds the assertion text is
    // not read as a helper assertion.
    let wrapped = r#"assert_eq!(format!("{:?}", d.items), format!("{:?}", other(20)));"#;
    let body = format!("fn t() {{\nlet d = Bag::new();\n{wrapped}\n}}");
    assert!(!judge(wrapped, 9, &body));
    Ok(())
}

/// #20020: a wrapped field comparison against literals on a receiver the
/// owner never ran on (`other`, built from a struct literal while `c` ran
/// `add`) passes on both versions, so it is withheld like the plain form.
/// The same holds inside a same-file helper called with that receiver,
/// while a helper called with the owner-fed receiver keeps its credit.
#[test]
fn a_wrapped_literal_comparison_on_an_unrun_receiver_is_withheld() -> Result<(), String> {
    let owner = OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
    let helper_body =
        r#"fn check(b: &Bag) { assert_eq!(format!("{:?}", b.items), format!("{:?}", vec![20])); }"#;
    let bodies = |name: &str| {
        if name == "check" {
            return vec![helper_body.to_owned()];
        }
        TWIN_LIB
            .iter()
            .filter(|(known, _)| *known == name)
            .map(|(_, body)| (*body).to_owned())
            .collect()
    };
    let judge = |assertion: &str, line: usize, body: &str, end_line: usize| {
        let test = TestSummary {
            start_line: 1,
            end_line,
            ..test_with_body_assertions(
                "t",
                body,
                vec![OracleFact {
                    line,
                    ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
                }],
            )
        };
        field_collection_wrapped_side_owner_dependent(
            "items",
            FieldReadMode {
                count_reads: true,
                append_write: true,
            },
            owner,
            &test,
            &test.assertions[0],
            &|_, _, _| false,
            &bodies,
        )
    };
    // In the test itself: `other` never ran the owner.
    for assertion in [
        r#"assert_eq!(format!("{:?}", other.items), format!("{:?}", vec![20]));"#,
        r#"assert_eq!(format!("{:?}", vec![20]), format!("{:?}", other.items));"#,
        "assert_eq!(other.items.as_slice(), vec![20].as_slice());",
    ] {
        let body = format!(
            "fn t() {{\nlet mut c = Bag::new();\nc.add(20);\nlet other = Bag {{ items: vec![20] }};\n{assertion}\n}}"
        );
        assert!(judge(assertion, 5, &body, 6), "{assertion}");
    }
    // Controls in the test itself keep their credit.
    for (setup, assertion) in [
        (
            "let mut other = Bag::new(); other.add(20);",
            r#"assert_eq!(format!("{:?}", other.items), format!("{:?}", vec![20]));"#,
        ),
        (
            "let other = Bag { items: vec![20] };",
            r#"assert_eq!(format!("{:?}", c.items), format!("{:?}", vec![20]));"#,
        ),
        (
            "let other = Bag { items: vec![20] };",
            r#"assert_eq!(format!("{:?}", other.items), format!("{:?}", make_bag(20).items));"#,
        ),
    ] {
        let body =
            format!("fn t() {{\nlet mut c = Bag::new();\nc.add(20);\n{setup}\n{assertion}\n}}");
        assert!(!judge(assertion, 5, &body, 6), "{setup} {assertion}");
    }
    // Inside a helper: the argument the test passes decides.
    let helper_assertion = r#"assert_eq!(format!("{:?}", b.items), format!("{:?}", vec![20]));"#;
    let with_other = "fn t() {\nlet mut c = Bag::new();\nc.add(20);\nlet other = Bag { items: vec![20] };\ncheck(&other);\n}";
    assert!(judge(helper_assertion, 9, with_other, 6));
    let with_owner = "fn t() {\nlet mut c = Bag::new();\nc.add(20);\ncheck(&c);\n}";
    assert!(!judge(helper_assertion, 9, with_owner, 5));
    Ok(())
}

/// #20007: a helper's expected side taken from a helper parameter (`want`)
/// reads as literals when every call of that helper in the test passes
/// literals at that position. Any other argument, a rebinding of the
/// parameter, a second helper body or a call the reader cannot place keeps
/// the #19658 withhold.
#[test]
fn a_helper_parameter_fed_only_literals_keeps_the_plain_verdict() -> Result<(), String> {
    let owner = OwnerCall::from_symbol("src/lib.rs::impl Bag::add").ok_or("owner symbol parses")?;
    let assertion = r#"assert_eq!(format!("{:?}", b.items), format!("{:?}", want));"#;
    let check = format!("fn check(b: &Bag, want: &[u32]) {{\n    {assertion}\n}}");
    let flipped = format!("fn check(want: &[u32], b: &Bag) {{\n    {assertion}\n}}");
    let rebinding = format!(
        "fn check(b: &Bag, want: &[u32]) {{\n    let want = &make_bag(20).items;\n    {assertion}\n}}"
    );
    let pattern_bound = format!(
        "fn check(b: &Bag, want: &[u32]) {{\n    if let Some(want) = other(b) {{\n        {assertion}\n    }}\n}}"
    );
    let arm_bound = format!(
        "fn check(b: &Bag, want: &[u32]) {{\n    match other(b) {{\n        want => {{ {assertion} }}\n    }}\n}}"
    );
    let tuple_bound = format!(
        "fn check(b: &Bag, want: &[u32]) {{\n    let (_, want) = (1, other(b));\n    {assertion}\n}}"
    );
    let labelled = format!("fn check(b: &Bag, want: &[u32], label: &str) {{\n    {assertion}\n}}");
    let other_check = "fn check(b: &Bag) -> bool { b.items.is_empty() }".to_owned();
    let judge = |helpers: &[&str], body: &str| {
        let bodies = |name: &str| -> Vec<String> {
            if name == "check" {
                return helpers.iter().map(|helper| (*helper).to_owned()).collect();
            }
            TWIN_LIB
                .iter()
                .filter(|(known, _)| *known == name)
                .map(|(_, body)| (*body).to_owned())
                .collect()
        };
        let test = TestSummary {
            start_line: 1,
            end_line: 5,
            ..test_with_body_assertions(
                "t",
                body,
                vec![OracleFact {
                    line: 9,
                    ..oracle(assertion, OracleKind::ExactValue, OracleStrength::Strong)
                }],
            )
        };
        field_collection_wrapped_side_owner_dependent(
            "items",
            FieldReadMode {
                count_reads: true,
                append_write: true,
            },
            owner,
            &test,
            &test.assertions[0],
            &|_, _, _| false,
            &bodies,
        )
    };
    let test = |calls: &str| format!("fn t() {{\nlet c = make_bag(21);\n{calls}\n}}");
    for (helpers, calls, withheld) in [
        (vec![check.as_str()], "check(&c, &[21]);", false),
        (vec![check.as_str()], "check(&c, &vec![21]);", false),
        (
            vec![check.as_str()],
            "check(&c, &[21]);\ncheck(&c, &[21u32, 0x2],);",
            false,
        ),
        (vec![flipped.as_str()], "check(&[21], &c);", false),
        // A non-literal argument may be a value that ran the owner.
        (
            vec![check.as_str()],
            "check(&c, &make_bag(20).items);",
            true,
        ),
        (
            vec![check.as_str()],
            "let exp = vec![21];\ncheck(&c, &exp);",
            true,
        ),
        (
            vec![check.as_str()],
            "check(&c, &[21]);\ncheck(&c, &make_bag(20).items);",
            true,
        ),
        // The argument at the parameter's position decides, not any literal.
        (vec![flipped.as_str()], "check(&c, &[21]);", true),
        // The helper rebinds the parameter before the assertion.
        (vec![rebinding.as_str()], "check(&c, &[21]);", true),
        // Any other binding form that may shadow the parameter (#20015).
        (vec![pattern_bound.as_str()], "check(&c, &[21]);", true),
        (vec![arm_bound.as_str()], "check(&c, &[21]);", true),
        (vec![tuple_bound.as_str()], "check(&c, &[21]);", true),
        // Two bodies under the helper's name: ripr cannot tell which runs.
        (
            vec![check.as_str(), check.as_str()],
            "check(&c, &[21]);",
            true,
        ),
        // A method call is not the free helper call.
        (vec![check.as_str()], "c.check(&c, &[21]);", true),
        // A call with a different argument count is not read.
        (vec![check.as_str()], "check(&c, &[21], 3);", true),
        // A masked string or char argument is still an argument (#20015).
        (
            vec![labelled.as_str()],
            r#"check(&c, &[21], "case");"#,
            false,
        ),
        (
            vec![labelled.as_str()],
            r#"check(&c, &[21], "case",);"#,
            false,
        ),
        // Two different bodies under the name, one without the assertion.
        (
            vec![check.as_str(), other_check.as_str()],
            "check(&c, &[21]);",
            true,
        ),
        // Any other use of the helper name may pass other arguments.
        (
            vec![check.as_str()],
            "check(&c, &[21]);\nself::check(&c, &make_bag(20).items);",
            true,
        ),
        (
            vec![check.as_str()],
            "check(&c, &[21]);\ncheck::<u32>(&c, &make_bag(20).items);",
            true,
        ),
        (
            vec![check.as_str()],
            "check(&c, &[21]);\nlet f = check;\nf(&c, &make_bag(20).items);",
            true,
        ),
    ] {
        assert_eq!(judge(&helpers, &test(calls)), withheld, "{calls}");
    }
    Ok(())
}

/// #17514: the character in front of a path can be wider than one byte.
#[test]
fn a_module_qualified_call_is_read_after_a_wide_character() {
    assert!(has_module_qualified_call("\u{2028}other::make_bag(1)"));
    assert!(!has_module_qualified_call("\u{2028}Bag::new(1)"));
}
