#![cfg(not(ripr_lib_test_skip = "analysis::classify::effect_carrier"))]
use super::*;
use crate::analysis::facts::SourceText;
use crate::analysis::rust_index::summarize_file;
use crate::domain::{DeltaKind, OracleStrength, ProbeId, SourceLocation, SymbolId};
use std::path::{Path, PathBuf};

const LIB: &str = "src/lib.rs";

/// The verdict-corpus `ledger-receive-refresh-low-stock` subject after its
/// diff: `receive` gained `self.refresh_low_stock(sku);`, which writes only
/// `self.low_stock`, read only by `is_low`.
const LEDGER: &str = r#"use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Received { sku: String, qty: u32 },
    Shipped { sku: String, qty: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub sku: String,
    pub qty: u32,
    pub remaining: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inventory {
    stock: BTreeMap<String, u32>,
    log: Vec<Event>,
    shipped_total: u64,
    low_stock: BTreeSet<String>,
    low_threshold: u32,
}

impl Inventory {
    pub fn new(low_threshold: u32) -> Self {
        Self {
            low_threshold,
            ..Self::default()
        }
    }

    pub fn receive(&mut self, sku: &str, qty: u32) {
        *self.stock.entry(sku.to_string()).or_insert(0) += qty;
        self.log.push(Event::Received { sku: sku.to_string(), qty });
        self.refresh_low_stock(sku);
    }

    pub fn ship(&mut self, sku: &str, qty: u32) -> Result<Receipt, String> {
        let available = match self.stock.get(sku) {
            Some(n) => *n,
            None => return Err(sku.to_string()),
        };
        let remaining = available - qty;
        self.stock.insert(sku.to_string(), remaining);
        self.shipped_total += u64::from(qty);
        self.log.push(Event::Shipped { sku: sku.to_string(), qty });
        self.refresh_low_stock(sku);
        Ok(Receipt {
            sku: sku.to_string(),
            qty,
            remaining,
        })
    }

    fn refresh_low_stock(&mut self, sku: &str) {
        if self.on_hand(sku) < self.low_threshold {
            self.low_stock.insert(sku.to_string());
        } else {
            self.low_stock.remove(sku);
        }
    }

    pub fn on_hand(&self, sku: &str) -> u32 {
        self.stock.get(sku).copied().unwrap_or(0)
    }

    pub fn history(&self) -> &[Event] {
        &self.log
    }

    pub fn is_low(&self, sku: &str) -> bool {
        self.low_stock.contains(sku)
    }

    pub fn low_skus(&self) -> Vec<String> {
        self.low_stock.iter().cloned().collect()
    }
}
"#;

const LEDGER_TESTS: &str = r#"use demo::*;

#[test]
fn ledger() {
    let mut inv = Inventory::new(5);
    inv.receive("BOLT-M8", 10);
    let receipt = inv.ship("BOLT-M8", 3).unwrap();
    let copy = inv.clone();
    let low = inv.low_skus();
    let fresh = Inventory::new(5);
    let built = setup();
    let staged = fixtures::stocked();
    let blank: Inventory = Default::default();
    let mut gathered = Vec::new();
    gathered.extend(inv.low_skus());
    let count: usize = 3;
    let other = Other { low_stock: BTreeSet::new(), names: vec!["A".to_string()] };
    let mirror = Other { low_stock: inv.low_skus().into_iter().collect(), names: Vec::new() };
    let shown = Other { low_stock: BTreeSet::new(), names: vec![format!("{inv:?}")] };
    assert_eq!(inv.history(), &[Event::Received { sku: "BOLT-M8".to_string(), qty: 10 }]);
    assert_eq!(receipt, Receipt { sku: "BOLT-M8".to_string(), qty: 3, remaining: 7 });
    assert_eq!(inv.history().to_vec(), Vec::new());
    assert_eq!(inv.low_skus(), vec!["BOLT-M8".to_string()]);
    assert_eq!(vec![inv.is_low("BOLT-M8")], vec![true]);
    assert_eq!(inv, fresh);
    assert_eq!(copy, fresh);
    assert_eq!(low, Vec::<String>::new());
    assert_eq!(unbound, Receipt { sku: "X".to_string(), qty: 1, remaining: 0 });
    assert_eq!(format!("{:?}", inv), String::new());
}
"#;

fn index(files: &[(&str, &str)]) -> RustIndex {
    let mut index = RustIndex::default();
    index.package_names.insert("demo".to_string());
    for (path, text) in files {
        let facts = summarize_file(PathBuf::from(path), (*text).to_string());
        index.extend_functions(facts.functions.iter().cloned());
        index.extend_tests(facts.tests.iter().cloned());
        index.insert_file_only(PathBuf::from(path), facts);
    }
    index
}

fn owner<'a>(index: &'a RustIndex, name: &str) -> &'a FunctionSummary {
    let found = index
        .functions()
        .iter()
        .find(|function| function.name == name && function.file == Path::new(LIB));
    assert!(found.is_some(), "owner `{name}` must be indexed from {LIB}");
    found.unwrap_or(index.functions().at(0))
}

fn effect_probe(owner: &FunctionSummary, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe".to_string()),
        location: SourceLocation::new(owner.file.clone(), owner.start_line + 3, 1),
        owner: Some(SymbolId(owner.id.0.clone())),
        family: ProbeFamily::CallDeletion,
        delta: DeltaKind::Effect,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn establish<'a>(index: &'a RustIndex, expression: &str) -> Option<EffectStateCarrier<'a>> {
    let owner = owner(index, "receive");
    EffectStateCarrier::establish(&effect_probe(owner, expression), owner, index, true)
}

fn whole_object(text: &str) -> OracleFact {
    OracleFact {
        line: 1,
        text: text.to_string(),
        kind: OracleKind::WholeObjectEquality,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    }
}

fn source_whole_object(test: &TestSummary, text: &str) -> OracleFact {
    let lines: Vec<_> = test
        .body
        .lines()
        .enumerate()
        .filter(|(_, line)| line.trim() == text.trim())
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "the test must contain the unique assertion {text}"
    );
    OracleFact {
        line: test.start_line + lines[0].0,
        ..whole_object(text)
    }
}

fn the_test(index: &RustIndex) -> &TestSummary {
    assert_eq!(index.tests().len(), 1, "fixture must hold exactly one test");
    index.tests().at(0)
}

#[test]
fn ledger_carrier_bounds_written_fields_and_readers() {
    let index = index(&[(LIB, LEDGER)]);
    let carrier = establish(&index, "self.refresh_low_stock(sku)");
    assert!(
        carrier.is_some(),
        "the ledger shape must establish a carrier"
    );
    let Some(carrier) = carrier else { return };
    assert_eq!(
        carrier.written_fields,
        BTreeSet::from(["low_stock".to_string()])
    );
    assert_eq!(
        carrier.reader_methods,
        BTreeSet::from(["is_low".to_string(), "low_skus".to_string()])
    );
    for non_reader in ["history", "on_hand", "ship", "receive", "refresh_low_stock"] {
        assert!(
            carrier.non_reader_methods.contains(non_reader),
            "`{non_reader}` reads no written field"
        );
    }
}

#[test]
fn whole_object_equality_confirms_only_when_it_can_hold_the_written_field() {
    let index = index(&[(LIB, LEDGER), ("tests/ledger.rs", LEDGER_TESTS)]);
    let test = the_test(&index);
    let carrier = establish(&index, "self.refresh_low_stock(sku);");
    assert!(
        carrier.is_some(),
        "the ledger shape must establish a carrier"
    );
    let Some(carrier) = carrier else { return };
    let cases = [
        // Cannot hold `low_stock`: a non-reading getter, a value returned by
        // a non-reading method, std methods on those values.
        (
            r#"assert_eq!(inv.history(), &[Event::Received { sku: "BOLT-M8".to_string(), qty: 10 }]);"#,
            false,
        ),
        (
            r#"assert_eq!(receipt, Receipt { sku: "BOLT-M8".to_string(), qty: 3, remaining: 7 });"#,
            false,
        ),
        ("assert_eq!(inv.history().to_vec(), Vec::new());", false),
        // Reads `low_stock` through a reader method or holds the receiver.
        (
            r#"assert_eq!(inv.low_skus(), vec!["BOLT-M8".to_string()]);"#,
            true,
        ),
        (
            r#"assert_eq!(vec![inv.is_low("BOLT-M8")], vec![true]);"#,
            true,
        ),
        ("assert_eq!(inv, fresh);", true),
        ("assert_eq!(copy, fresh);", true),
        ("assert_eq!(low, Vec::<String>::new());", true),
        (r#"assert_eq!(format!("{:?}", inv), String::new());"#, true),
        (r#"assert_eq!(format!("{inv:?}"), String::new());"#, true),
        (r#"assert_eq!(format!("{{inv}}"), String::new());"#, false),
        // A fixture helper's result, a receiver-typed annotation, and a
        // `mut` binding written after its `let` may all carry the state.
        ("assert_eq!(built, fresh);", true),
        ("assert_eq!(staged, fresh);", true),
        ("assert_eq!(blank, Vec::<String>::new());", true),
        ("assert_eq!(gathered, Vec::<String>::new());", true),
        // A primitive annotation on a literal still cannot.
        ("assert_eq!(count, Vec::new());", false),
        ("assert_eq!(inv.low_stock, BTreeSet::new());", true),
        // #19159: a written field's name on another value is no identity.
        // A let-bound receiver whose initializer cannot hold the receiver
        // reads another value's field; one built from the receiver, one
        // with a masking macro, a chained receiver and an unbound one may.
        ("assert_eq!(other.low_stock, BTreeSet::new());", false),
        (
            "assert_eq!((count, other.low_stock), (3, BTreeSet::new()));",
            false,
        ),
        ("assert_eq!(mirror.low_stock, BTreeSet::new());", true),
        ("assert_eq!(shown.low_stock, BTreeSet::new());", true),
        ("assert_eq!(fresh.inner.low_stock, BTreeSet::new());", true),
        ("assert_eq!(elsewhere.low_stock, BTreeSet::new());", true),
        // A binding with no `let` in the test is unknown: it may carry.
        (
            r#"assert_eq!(unbound, Receipt { sku: "X".to_string(), qty: 1, remaining: 0 });"#,
            true,
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(
            carrier.admits(test, &whole_object(text)),
            expected,
            "admission of `{text}`"
        );
    }
    // Mock expectations and snapshots keep the Part C reading.
    for kind in [OracleKind::MockExpectation, OracleKind::Snapshot] {
        let mut fact = whole_object("assert_eq!(inv.history(), Vec::new());");
        fact.kind = kind;
        assert!(carrier.admits(test, &fact));
    }
}

#[test]
fn unbounded_effects_keep_the_part_c_reading() {
    let base = index(&[(LIB, LEDGER)]);
    // Not a `self.callee(..)` call, or a `?` / `&mut` argument.
    for expression in [
        "self.log.push(Event::Received { sku: sku.to_string(), qty })",
        "self.refresh_low_stock(sku)?",
        "self.refresh_low_stock(&mut buffer)",
        "refresh_low_stock(sku)",
        "self.missing(sku)",
    ] {
        assert!(
            establish(&base, expression).is_none(),
            "`{expression}` must not establish a carrier"
        );
    }

    let variant = |from: &str, to: &str| {
        assert!(LEDGER.contains(from), "fixture must contain `{from}`");
        LEDGER.replace(from, to)
    };
    let unbounded = [
        // A free function call may reach global state.
        variant(
            "self.low_stock.remove(sku);",
            "self.low_stock.remove(sku);\n            notify(sku);",
        ),
        // A non-pure macro performs I/O.
        variant(
            "self.low_stock.remove(sku);",
            "self.low_stock.remove(sku);\n            println!(\"low\");",
        ),
        // The whole receiver escapes.
        variant(
            "self.low_stock.remove(sku);",
            "self.low_stock.remove(sku);\n            audit(self);",
        ),
        // Interior mutability is invisible to a field scan.
        variant(
            "self.low_stock.remove(sku);",
            "self.low_stock.remove(sku);\n            self.hits.borrow_mut().push(1);",
        ),
        // `&self` callee: any write is interior mutability.
        variant(
            "fn refresh_low_stock(&mut self, sku: &str)",
            "fn refresh_low_stock(&self, sku: &str)",
        ),
        // A returned value can flow through the owner.
        variant(
            "fn refresh_low_stock(&mut self, sku: &str) {",
            "fn refresh_low_stock(&mut self, sku: &str) -> bool {",
        ),
        // A transitive self call that does not resolve.
        variant("if self.on_hand(sku)", "if self.level(sku)"),
        // The owner reads the written field after the call and moves it
        // into the log, so `inv.history()` can observe the deletion (#7046
        // review).
        variant(
            "        self.refresh_low_stock(sku);\n    }",
            "        self.refresh_low_stock(sku);\n        if self.low_stock.contains(sku) {\n            self.log.push(Event::Shipped { sku: sku.to_string(), qty: 0 });\n        }\n    }",
        ),
        // The owner calls a reader of the written field after the call.
        variant(
            "        self.refresh_low_stock(sku);\n    }",
            "        self.refresh_low_stock(sku);\n        if self.is_low(sku) {\n            self.log.push(Event::Shipped { sku: sku.to_string(), qty: 0 });\n        }\n    }",
        ),
        // A by-value `mut self` receiver is not the borrowed receiver the
        // gate names.
        variant(
            "fn refresh_low_stock(&mut self, sku: &str)",
            "fn refresh_low_stock(mut self, sku: &str)",
        ),
        // A trait also names the callee: the call may not reach the impl.
        variant(
            "impl Inventory {",
            "pub trait Refresh { fn refresh_low_stock(&mut self, sku: &str); }\n\nimpl Inventory {",
        ),
    ];
    for source in &unbounded {
        let index = index(&[(LIB, source)]);
        assert!(
            establish(&index, "self.refresh_low_stock(sku)").is_none(),
            "an unbounded callee must keep the Part C reading:\n{source}"
        );
    }
}

#[test]
fn a_mutating_reader_called_by_the_test_carries_the_written_state() {
    // `reorder` reads `low_stock` and writes `log`: after it runs, the log
    // depends on the deleted call, so `inv.history()` discriminates it.
    let lib = LEDGER.replace(
        "    pub fn on_hand(&self, sku: &str) -> u32 {",
        "    pub fn reorder(&mut self) {\n        for sku in self.low_stock.clone() {\n            self.log.push(Event::Shipped { sku, qty: 0 });\n        }\n    }\n\n    pub fn on_hand(&self, sku: &str) -> u32 {",
    );
    assert!(
        lib.contains("pub fn reorder(&mut self)"),
        "fixture must gain `reorder`"
    );
    let assertion = r#"assert_eq!(inv.history(), &[Event::Received { sku: "A".to_string(), qty: 2 }, Event::Shipped { sku: "A".to_string(), qty: 0 }]);"#;
    let test_with = |call: &str| {
        format!(
            "use demo::*;\n\n#[test]\nfn reorder_after_receive() {{\n    let mut inv = Inventory::new(5);\n    inv.receive(\"A\", 2);\n    {call}\n    {assertion}\n}}\n"
        )
    };
    for (call, expected) in [
        ("inv.reorder();", true),
        ("Inventory::reorder(&mut inv);", true),
        // `ship` writes but reads no written field: it cannot carry it.
        ("inv.ship(\"A\", 1).unwrap();", false),
        // `is_low` reads `low_stock` but cannot move it into the log.
        ("let _ = inv.is_low(\"A\");", false),
    ] {
        let tests = test_with(call);
        let idx = index(&[(LIB, &lib), ("tests/ledger.rs", &tests)]);
        let carrier = establish(&idx, "self.refresh_low_stock(sku);");
        assert!(
            carrier.is_some(),
            "the ledger shape must establish a carrier"
        );
        let Some(carrier) = carrier else { return };
        assert_eq!(
            carrier.mutating_readers,
            BTreeSet::from(["reorder".to_string()])
        );
        assert_eq!(
            carrier.admits(the_test(&idx), &whole_object(assertion)),
            expected,
            "admission after `{call}`"
        );
    }
}

#[test]
fn path_calls_and_ref_mut_patterns_keep_the_part_c_reading() {
    let variant = |from: &str, to: &str| {
        assert!(LEDGER.contains(from), "fixture must contain `{from}`");
        LEDGER.replace(from, to)
    };
    let remove = "self.low_stock.remove(sku);";
    for added in [
        // Path-qualified calls can reach global state like a free call.
        "Audit::record(sku);",
        "crate::audit::record(sku);",
        "audit::record(sku);",
        // A `ref mut` binding writes a place the field scan does not see.
        "match self.low_threshold { ref mut t => *t += 1 }",
    ] {
        let source = variant(remove, &format!("{remove}\n            {added}"));
        let idx = index(&[(LIB, &source)]);
        assert!(
            establish(&idx, "self.refresh_low_stock(sku)").is_none(),
            "`{added}` must keep the Part C reading"
        );
    }
    // An associated function of the self type is not traversed and may
    // publish state outside the receiver; a field method outside the known
    // in-object operations may too (#7046 review).
    for added in [
        "let _ = Self::threshold_floor();",
        "let _ = Inventory::threshold_floor();",
        "self.journal.write_all(sku.as_bytes()).ok();",
        "self.journal.as_ref().write_all(sku.as_bytes()).ok();",
        "self.tx.clone().send(sku.to_string()).ok();",
        "self.sink.publish(sku);",
        "self.events.record::<u32>(1);",
        "self.flush::<u32>();",
    ] {
        let source = variant(remove, &format!("{remove}\n            {added}"));
        let idx = index(&[(LIB, &source)]);
        assert!(
            establish(&idx, "self.refresh_low_stock(sku)").is_none(),
            "`{added}` must keep the Part C reading"
        );
    }
    // A user `Drop` impl anywhere makes collection stores unbounded.
    let with_drop = format!(
        "{LEDGER}\n\npub struct Token;\n\nimpl Drop for Token {{\n    fn drop(&mut self) {{}}\n}}\n"
    );
    let idx = index(&[(LIB, &with_drop)]);
    assert!(establish(&idx, "self.refresh_low_stock(sku)").is_none());
    // std roots stay bounded.
    for added in [
        "let _ = std::cmp::max(1, 2);",
        "let _ = u32::from(1u8);",
        "let _ = String::from(sku);",
    ] {
        let source = variant(remove, &format!("{remove}\n            {added}"));
        let idx = index(&[(LIB, &source)]);
        assert!(
            establish(&idx, "self.refresh_low_stock(sku)").is_some(),
            "`{added}` must keep the carrier bounded"
        );
    }
}

#[test]
fn primitive_and_std_path_calls_do_not_count_as_fixture_helpers() {
    let idx = index(&[(LIB, LEDGER), ("tests/ledger.rs", LEDGER_TESTS)]);
    let test = the_test(&idx);
    let carrier = establish(&idx, "self.refresh_low_stock(sku);");
    assert!(
        carrier.is_some(),
        "the ledger shape must establish a carrier"
    );
    let Some(carrier) = carrier else { return };
    for text in [
        "assert_eq!(receipt.remaining, u32::from(7u8));",
        "assert_eq!(receipt.qty, usize::try_from(3u64).unwrap_or(0));",
        "assert_eq!(receipt.sku, str::to_owned(\"A\"));",
        "assert_eq!(receipt.sku, String::from(\"A\"));",
        "assert_eq!(receipt.remaining, std::cmp::max(7, 0));",
    ] {
        assert!(
            !carrier.admits(test, &whole_object(text)),
            "`{text}` cannot carry"
        );
    }
    // A lowercase module helper is still a possible fixture.
    assert!(carrier.admits(
        test,
        &whole_object("assert_eq!(receipt, fixtures::receipt());")
    ));
}

#[test]
fn escapes_found_in_review_keep_the_part_c_reading() {
    // #7046 review: effects that leave the object, and readers or test
    // actions the first scan missed.
    let variant = |from: &str, to: &str| {
        assert!(LEDGER.contains(from), "fixture must contain `{from}`");
        LEDGER.replace(from, to)
    };
    let remove = "self.low_stock.remove(sku);";
    for added in [
        // A std path into I/O or the environment leaves the object.
        "std::fs::write(\"inv.log\", sku).ok();",
        "std::env::set_var(\"LOW\", sku);",
        // A mutating call on a parameter may write through a shared handle.
        "sku.make_ascii_uppercase();",
    ] {
        let source = variant(remove, &format!("{remove}\n            {added}"));
        let idx = index(&[(LIB, &source)]);
        assert!(
            establish(&idx, "self.refresh_low_stock(sku);").is_none(),
            "`{added}` must keep the Part C reading"
        );
    }

    let reader_lib = |method: &str| {
        variant(
            "    pub fn on_hand(&self, sku: &str) -> u32 {",
            &format!("{method}\n\n    pub fn on_hand(&self, sku: &str) -> u32 {{"),
        )
    };
    let run = |lib: &str, body: &str, assertion: &str| {
        let tests = format!(
            "use demo::*;\nfn restock(inv: &mut Inventory) {{ if inv.is_low(\"A\") {{ inv.receive(\"A\", 1); }} }}\n\n#[test]\nfn after_receive() {{\n    let mut inv = Inventory::new(5);\n    inv.receive(\"A\", 2);\n    {body}\n    {assertion}\n}}\n"
        );
        let idx = index(&[(LIB, lib), ("tests/ledger.rs", &tests)]);
        let carrier = establish(&idx, "self.refresh_low_stock(sku);");
        assert!(
            carrier.is_some(),
            "the ledger shape must establish a carrier"
        );
        carrier.is_some_and(|carrier| {
            carrier.admits(
                the_test(&idx),
                &source_whole_object(the_test(&idx), assertion),
            )
        })
    };
    let history = r#"assert_eq!(inv.history(), &[]);"#;

    // A reader that formats the whole receiver inline reads every field.
    let describe =
        reader_lib("    pub fn describe(&self) -> String {\n        format!(\"{self:?}\")\n    }");
    assert!(run(&describe, "", r#"assert_eq!(inv.describe(), "x");"#));

    // A discarded call that is not a plain store reads the field.
    let drain = reader_lib(
        "    pub fn drain_low(&mut self) {\n        self.low_stock.clone_into(&mut self.seen);\n    }",
    );
    assert!(run(&drain, "inv.drain_low();", history));

    // A test helper given `&mut inv` may call a mutating reader.
    assert!(run(LEDGER, "restock(&mut inv);", history));
    // A resolved non-reader of the self type does not.
    assert!(!run(
        LEDGER,
        "Inventory::ship(&mut inv, \"A\", 1).ok();",
        history
    ));

    // A binding's field outside the self type may hold the receiver.
    assert!(run(
        LEDGER,
        "let app = App { inventory: inv.clone() };",
        "assert_eq!(app.inventory, Inventory::new(5));",
    ));
    // A workspace type's associated function may return the receiver.
    assert!(run(
        LEDGER,
        "let bed = TestBed::with_inventory();",
        "assert_eq!(bed, TestBed::expected());",
    ));
    // A macro initializer may capture the receiver inside its string.
    assert!(run(
        LEDGER,
        "let dump = format!(\"{inv:?}\");",
        "assert_eq!(dump, String::new());",
    ));
    // A `&self` reader that reaches outside the object can publish the
    // written state before the assertion.
    let publish = reader_lib(
        "    pub fn publish_low_state(&self) {\n        std::fs::write(\"low\", format!(\"{:?}\", self.low_stock)).ok();\n    }",
    );
    assert!(run(
        &publish,
        "inv.publish_low_state();",
        "assert_eq!(std::fs::read_to_string(\"low\").ok(), None);",
    ));
    // A turbofish constructor is a std path, not a fixture helper.
    assert!(!run(
        LEDGER,
        "",
        "assert_eq!(inv.history(), Vec::<Event>::new());",
    ));

    // A shared handle may alias the object's state.
    assert!(run(
        LEDGER,
        "let sink = Rc::new(Sink::default());",
        "assert_eq!(*sink, Sink::default());",
    ));
    // Lending the receiver without an argument position, or rebinding it.
    assert!(run(LEDGER, "let r = &mut inv;\n    restock(r);", history));
    assert!(!run(LEDGER, "inv = restocked(inv);", history));
    // A pure by-value std method on a local does not make the callee opaque.
    let pure = variant(
        "self.low_stock.remove(sku);",
        "self.low_stock.remove(sku);\n            let _len = sku.trim().len();",
    );
    let idx = index(&[(LIB, &pure)]);
    assert!(establish(&idx, "self.refresh_low_stock(sku);").is_some());
}

#[test]
fn partial_indexes_user_field_types_and_handed_receivers_keep_the_part_c_reading() {
    // #7046 review: a partial index cannot prove the callee bounded.
    let idx = index(&[(LIB, LEDGER)]);
    let receive = owner(&idx, "receive");
    let probe = effect_probe(receive, "self.refresh_low_stock(sku);");
    assert!(EffectStateCarrier::establish(&probe, receive, &idx, true).is_some());
    assert!(EffectStateCarrier::establish(&probe, receive, &idx, false).is_none());

    // A written field of a user type dispatches `insert`/`remove` to user
    // code that may publish state.
    let user_field = LEDGER.replace("low_stock: BTreeSet<String>,", "low_stock: LowSet,");
    assert!(user_field.contains("low_stock: LowSet,"));
    let idx = index(&[(LIB, &user_field)]);
    assert!(establish(&idx, "self.refresh_low_stock(sku);").is_none());
    // So does a std collection of a user element type (`Ord` runs on insert).
    let user_elem = LEDGER.replace("low_stock: BTreeSet<String>,", "low_stock: BTreeSet<Sku>,");
    let idx = index(&[(LIB, &user_elem)]);
    assert!(establish(&idx, "self.refresh_low_stock(sku);").is_none());

    // An unknown helper is not evidence of a write to the file the test reads.
    let run = |body: &str| {
        let tests = format!(
            "use demo::*;\n\n#[test]\nfn after_receive() {{\n    let mut inv = Inventory::new(5);\n    inv.receive(\"A\", 2);\n    {body}\n    assert_eq!(std::fs::read_to_string(\"low\").ok(), None);\n}}\n"
        );
        let idx = index(&[(LIB, LEDGER), ("tests/ledger.rs", &tests)]);
        let carrier = establish(&idx, "self.refresh_low_stock(sku);");
        assert!(
            carrier.is_some(),
            "the ledger shape must establish a carrier"
        );
        carrier.is_some_and(|carrier| {
            carrier.admits(
                the_test(&idx),
                &source_whole_object(
                    the_test(&idx),
                    "assert_eq!(std::fs::read_to_string(\"low\").ok(), None);",
                ),
            )
        })
    };
    assert!(!run("publish(&inv);"));
    assert!(!run("audit.record(inv);"));
    assert!(!run("publish(1, &inv);"));
    assert!(!run("publish(1, 2);"));
}

#[test]
fn helper_handoff_only_reaches_a_later_read_of_the_owner_receiver() {
    let receipt = "let receipt = inv.ship(\"A\", 1).unwrap();";
    let check = "assert_eq!(receipt, Receipt { sku: String::new(), qty: 1, remaining: 1 });";
    for (steps, expected) in [
        (vec![receipt, "publish_ref(&inv);", check], false),
        (vec!["publish_ref(&inv);", receipt, check], false),
        (vec!["let tag = 1;", "inspect(tag);", receipt, check], false),
        (
            vec![
                "let mut other = Inventory::new(3);",
                "restock(&mut other);",
                receipt,
                check,
            ],
            false,
        ),
        (vec![receipt, "restock(&mut inv);", check], false),
        (vec![receipt, check, "restock(&mut inv);"], false),
        (
            vec!["Inventory::ship(&mut inv, \"A\", 1);", receipt, check],
            false,
        ),
        (
            vec!["#[cfg(any())] restock(&mut inv);", receipt, check],
            false,
        ),
        (
            vec![
                "let saved = { inv = Inventory::new(4); 1 };",
                "restock(&mut inv);",
                receipt,
                check,
            ],
            false,
        ),
        (vec!["inspect(&mut inv);", receipt, check], false),
        (vec!["opaque(&mut inv);", receipt, check], false),
        (vec!["disabled(&mut inv);", receipt, check], false),
        (vec!["dead(&mut inv);", receipt, check], false),
        (vec!["inv = discarded(inv);", receipt, check], false),
        (vec!["inv = identity(inv);", receipt, check], false),
        (vec!["inv = restocked(inv);", receipt, check], true),
        (vec!["restock(&mut inv);", receipt, check], true),
        (vec!["let receipt = finish(inv);", check], true),
    ] {
        let test_source = format!(
            r#"
fn restock(inv: &mut Inventory) {{ if inv.is_low("A") {{ inv.receive("A", 1); }} }}
fn inspect(inv: &mut Inventory) {{ let _ = inv.is_low("A"); }}
fn disabled(inv: &mut Inventory) {{ if inv.is_low("A") {{ #[cfg(any())] inv.receive("A", 1); }} }}
fn dead(inv: &mut Inventory) {{ if inv.is_low("A") {{ return; inv.receive("A", 1); }} }}
fn discarded(_: Inventory) -> Inventory {{ Inventory::new(0) }}
fn identity(inv: Inventory) -> Inventory {{ inv }}
fn restocked(mut inv: Inventory) -> Inventory {{ if inv.is_low("A") {{ inv.receive("A", 1); }} inv }}
fn finish(inv: Inventory) -> Receipt {{ Receipt {{ sku: String::new(), qty: 1, remaining: u32::from(inv.is_low("A")) }} }}

#[test]
fn reads_receipt() {{
    let mut inv = Inventory::new(5);
    inv.receive("A", 2);
    {}
}}"#,
            steps.join("\n")
        );
        let idx = index(&[(LIB, LEDGER), ("tests/handoff.rs", &test_source)]);
        let carrier = establish(&idx, "self.refresh_low_stock(sku);");
        assert!(
            carrier.is_some(),
            "the ledger fixture has a bounded low-stock effect"
        );
        let Some(carrier) = carrier else { return };
        let test = the_test(&idx);
        assert_eq!(
            carrier.admits(test, &source_whole_object(test, check)),
            expected,
            "{test_source}"
        );
    }
}

#[test]
fn a_derived_clone_must_deliver_the_transferred_field_to_the_receipt() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rust_effect_derived_clone_receipt/input");
    let lib = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/rust_effect_derived_clone_receipt/input/src/lib.rs"
    ));
    let suite = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/rust_effect_derived_clone_receipt/input/tests/api.rs"
    ));
    let assertion = "assert_eq!(receipt, Receipt { remaining: 6 });";
    let run = |lib: &str, suite: &str| {
        let mut idx = index(&[(LIB, lib), ("tests/api.rs", suite)]);
        idx.package_names
            .insert("rust_effect_derived_clone_receipt".to_owned());
        idx.member_crates = crate::analysis::facts::member_crates::MemberCrates::new(&root);
        let carrier = establish(&idx, "self.refresh_low_stock()");
        assert!(carrier.is_some(), "fixture must have a bounded refresh");
        let test = the_test(&idx);
        carrier.is_some_and(|c| !handoffs::observers(test, &c).is_empty())
    };
    assert!(run(lib, suite));
    assert!(run(
        lib,
        &suite.replace("restocked(inv.clone())", "restocked(inv)")
    ));
    for other in [
        suite.replace(
            "inv = restocked(inv.clone());\n    let receipt = inv.ship(0);",
            "let receipt = inv.ship(0);\n    inv = restocked(inv.clone());",
        ),
        suite.replace(
            "inv = restocked(inv.clone());",
            "let other = Inventory::default();\n    inv = restocked(other.clone());",
        ),
        suite.replace("inv.receive(1);", "inv.receive(0);"),
        suite.replace("if inv.is_low() {", "if false {"),
        suite
            .replace("inv.receive(5);", "inv.receive(20);")
            .replace("remaining: 6", "remaining: 20"),
        suite.replace("remaining: 6", "remaining: 10"),
        suite.replace(
            assertion,
            "assert_eq!(Receipt { remaining: 4 }, Receipt { remaining: 6 });",
        ),
    ] {
        assert!(!run(lib, &other), "{other}");
    }
    for other in [
        lib.replace("#[derive(Default, Clone)]", "#[derive(Default)]")
            + "impl Clone for Inventory { fn clone(&self) -> Self { Self::default() } }",
        lib.to_owned() + "impl Inventory { fn clone(&self) -> Self { Self::default() } }",
        lib.replace("remaining: self.stock", "remaining: 6"),
        lib.replace("#[derive(Debug, PartialEq)]", "#[derive(Debug)]")
            + "impl PartialEq for Receipt { fn eq(&self, _: &Self) -> bool { true } }",
        lib.replace("stock: u32,", "stock: u32, audit: u32,")
            .replace("remaining: self.stock", "remaining: self.audit"),
    ] {
        assert!(!run(&other, suite), "{other}");
    }
}

#[test]
fn static_observer_roots_may_carry_written_state() {
    let tests = |assertion: &str| {
        format!(
            "use demo::*;\n\n#[test]\nfn after_receive() {{\n    let mut inv = Inventory::new(5);\n    inv.receive(\"A\", 2);\n    {assertion}\n}}\n"
        )
    };
    let idx = |body: &str| index(&[(LIB, LEDGER), ("tests/ledger.rs", body)]);
    let admits = |body: &str, assertion: &str| {
        let index = idx(body);
        let carrier = establish(&index, "self.refresh_low_stock(sku);");
        assert!(
            carrier.is_some(),
            "the ledger shape must establish a carrier"
        );
        carrier.is_some_and(|carrier| carrier.admits(the_test(&index), &whole_object(assertion)))
    };

    assert!(
        admits(
            &tests(
                r#"assert_eq!(*LOG.lock().unwrap(), vec![Event::Received { sku: "A".to_string(), qty: 2 }]);"#
            ),
            r#"assert_eq!(*LOG.lock().unwrap(), vec![Event::Received { sku: "A".to_string(), qty: 2 }]);"#,
        ),
        "a static mutex read may observe state written by the callee (#7070 item 1)"
    );
    assert!(
        admits(
            &tests("assert_eq!(TABLE[0], 3);"),
            "assert_eq!(TABLE[0], 3);",
        ),
        "a static slice index read may carry"
    );

    // CamelCase struct literals and bare const names stay non-carrying.
    assert!(
        !admits(
            &tests("let count: usize = 3; assert_eq!(count, Store { x: 1 });"),
            "assert_eq!(count, Store { x: 1 });",
        ),
        "CamelCase type roots must not carry"
    );
    assert!(
        !admits(
            &tests("const LIMIT: u32 = 1; let x = 0u32; assert_eq!(x, LIMIT);"),
            "assert_eq!(x, LIMIT);",
        ),
        "a bare SCREAMING_CASE const comparison must not carry"
    );
    // A type path (`Vec::`) is not a static root read.
    assert!(
        !admits(
            &tests("assert_eq!(Vec::new(), inv.history().to_vec());"),
            "assert_eq!(Vec::new(), inv.history().to_vec());",
        ),
        "uppercase type paths must stay refused"
    );
}

#[test]
fn whole_object_admits_tokenizes_each_test_body_once() {
    use crate::analysis::classify::effect_carrier::TEST_BODY_TOKENIZE_COUNT;

    TEST_BODY_TOKENIZE_COUNT.with(|count| count.set(0));
    let index = index(&[(LIB, LEDGER), ("tests/ledger.rs", LEDGER_TESTS)]);
    let test = the_test(&index);
    let carrier = establish(&index, "self.refresh_low_stock(sku);");
    assert!(
        carrier.is_some(),
        "ledger carrier must establish for tokenize memo test"
    );
    let Some(carrier) = carrier else {
        return;
    };
    let history = whole_object("assert_eq!(inv.history(), Vec::new());");
    let copy = whole_object("assert_eq!(copy, fresh);");
    const PAD: &str = "01234567890123456789012345678901";
    let body_a = format!("let mut inv = Inventory::new(5); {PAD}a");
    let body_b = format!("let mut inv = Inventory::new(5); {PAD}b");
    assert_eq!(body_a.len(), body_b.len());
    let mut test_a = test.clone();
    test_a.body = SourceText::owned(&body_a);
    let mut test_b = test.clone();
    test_b.body = SourceText::owned(&body_b);
    let _ = carrier.admits(&test_a, &history);
    let _ = carrier.admits(&test_a, &copy);
    TEST_BODY_TOKENIZE_COUNT.with(|count| assert_eq!(count.get(), 1));
    let _ = carrier.admits(&test_b, &history);
    TEST_BODY_TOKENIZE_COUNT.with(|count| assert_eq!(count.get(), 2));
}

#[test]
fn whole_object_admits_indexes_let_bindings_once_per_test_body() {
    let index = index(&[(LIB, LEDGER), ("tests/ledger.rs", LEDGER_TESTS)]);
    let test = the_test(&index);
    let carrier = establish(&index, "self.refresh_low_stock(sku);");
    assert!(carrier.is_some());
    let Some(carrier) = carrier else { return };
    let mut test = test.clone();
    test.body = SourceText::owned("let n = 1; let alias = n; let other = 2;");
    INITIALIZER_INDEX_COUNT.with(|count| count.set(0));
    assert!(!carrier.admits(
        &test,
        &whole_object("assert_eq!(inv.history(), Vec::new());")
    ));
    INITIALIZER_INDEX_COUNT.with(|count| assert_eq!(count.get(), 0));
    for text in ["assert_eq!(alias, other);", "assert_eq!(other, alias);"] {
        assert!(!carrier.admits(&test, &whole_object(text)));
    }
    assert!(carrier.admits(&test, &whole_object("assert_eq!(absent, other);")));
    INITIALIZER_INDEX_COUNT.with(|count| assert_eq!(count.get(), 1));

    // Same file and line, different body. A later shadow makes the name unknown.
    test.body = SourceText::owned("let n = 1; let alias = n; let other = 2; { let n = 3; }");
    assert!(carrier.admits(&test, &whole_object("assert_eq!(alias, other);")));
    INITIALIZER_INDEX_COUNT.with(|count| assert_eq!(count.get(), 2));
}

#[test]
fn initializer_lookup_preserves_unique_slices_and_conservative_refusals() {
    let body = TestBody::from_source(
        "let keep; let keep: Vec<(u8, u8)> = vec![(0, 1)]; \
         let both = 1; { let both = 2; } let mut veto; let veto = 3; \
         let plain = { let inner = [1, 2]; inner[0] }; \
         let (unsupported,) = (4,); let pending: u8; let empty = ;",
    );
    for name in ["both", "veto", "missing", "unsupported", "pending"] {
        assert!(body.single_let_initializer(name).is_none(), "{name}");
    }
    for (name, annotation, value) in [
        ("keep", ": Vec<(u8, u8)>", "vec![(0, 1)]"),
        ("plain", "", "{ let inner = [1, 2]; inner[0] }"),
        ("inner", "", "[1, 2]"),
        ("empty", "", ""),
    ] {
        let actual = body.single_let_initializer(name);
        let ann = tokenize(annotation);
        let rhs = tokenize(value);
        assert_eq!(actual, Some((ann.as_slice(), rhs.as_slice())), "{name}");
    }
}

/// The binding an assertion compares is the `let` still in scope on its line,
/// even where the name has several.
#[test]
fn visible_let_reads_the_binding_in_scope_at_the_assertion() {
    let body = TestBody::from_source(
        "let x = 1; // café { let x = 9;\n\
         assert!(x == 0);\n\
         { let x = 2;\n\
         assert!(x == 0); }\r\n\
         assert!(x == 0);\n\
         let x = x + 3;\n\
         if let Some(x) = y {}\n\
         assert!(x == 0);\n\
         let x = 4; assert!(x == 0); let x = 5;\n",
    );
    let read = |line: usize| match body
        .visible_let("x", body.position_of(line, &tokenize("assert!(x == 0);")))
    {
        VisibleLet::Bound {
            initializer, at, ..
        } => Some((initializer.to_vec(), at)),
        VisibleLet::Opaque | VisibleLet::Unbound => None,
    };
    for (line, want) in [(1, "1"), (3, "2"), (4, "1"), (7, "x + 3"), (8, "4")] {
        assert_eq!(
            read(line).map(|(value, _)| value),
            Some(tokenize(want)),
            "line {line}"
        );
    }
    // `let x = x + 3;` reads the outer `x`, not itself.
    let outer = read(7).map(|(_, at)| body.visible_let("x", at));
    assert!(
        matches!(outer, Some(VisibleLet::Bound { initializer, .. }) if initializer == tokenize("1").as_slice()),
        "{outer:?}"
    );
}

#[test]
fn visible_let_pairs_plain_tuples_and_refuses_other_shapes() {
    let body = TestBody::from_source(
        "let (a, b) = (s.history(), 1);\n\
         let ((c, d), e) = (s, s.low);\n\
         let (mut f, g) = (s.history(), 2);\n\
         let (h, i) = s.parts();\n\
         let (j, ..) = (s.history(), 3);\n\
         let k = s.history(); let mut k = s;\n\
         let l = s.history(); let Parts { l } = s.parts();\n\
         { let m = s.history(); }\n\
         end();\n",
    );
    let at = body.position_of(8, &tokenize("end();"));
    for (name, want) in [("a", "s.history()"), ("b", "1"), ("e", "s.low"), ("g", "2")] {
        let bound = body.visible_let(name, at);
        assert!(
            matches!(bound, VisibleLet::Bound { initializer, .. } if initializer == tokenize(want).as_slice()),
            "{name}: {bound:?}"
        );
    }
    for name in ["c", "d", "f", "h", "i", "j", "k", "l"] {
        assert_eq!(body.visible_let(name, at), VisibleLet::Opaque, "{name}");
    }
    assert_eq!(body.visible_let("m", at), VisibleLet::Unbound);
}

#[test]
fn projecting_borrow_param_needs_a_member_chain_on_the_receiver() {
    let param = |source: &str| {
        let tokens = tokenize(source);
        let open = tokens.iter().position(|token| *token == Tok::Punct('{'))?;
        super::projecting_borrow_param(&tokens[..open], &tokens[open..], "Store")
    };
    for source in [
        "fn f(s: &Store) -> Vec<Event> { s.history().to_vec() }",
        "fn f<'a>(n: usize, s: &'a Store) -> &'a [Event] { &s.log }",
    ] {
        assert_eq!(param(source).as_deref(), Some("s"), "{source}");
    }
    for source in [
        "fn f(s: &Store) -> Store { s.clone() }",
        "fn f(s: &Store) -> Option<Store> { s.copy() }",
        "fn f(s: &Store) -> impl PartialEq { s.view() }",
        "fn f(s: &Store) -> Alias { s.clone() }",
        "fn f(s: &Store) -> Alias { s }",
        "fn f(s: &Store) -> u32 { let t = s.stock; t }",
        "fn f(s: &Store) -> u32 { if s.low { return 1; } s.stock }",
        "fn f(s: &Store) -> bool { s.same(s) }",
        "fn f(s: &Store) -> Vec<u32> { s.log.iter().map(|e| e.qty).collect() }",
        "fn f(s: &mut Store) -> u32 { s.stock }",
        "fn f(s: &Store, o: &Other) -> u32 { o.stock }",
    ] {
        assert_eq!(param(source), None, "{source}");
    }
}

/// #6579: a free `callee(self)` helper with `&mut Inventory` uses the same
/// carrier as `self.refresh_low_stock(sku)`.
const LEDGER_FREE_HELPER: &str = r#"use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Received { sku: String, qty: u32 },
    Shipped { sku: String, qty: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub sku: String,
    pub qty: u32,
    pub remaining: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inventory {
    stock: BTreeMap<String, u32>,
    log: Vec<Event>,
    shipped_total: u64,
    low_stock: BTreeSet<String>,
    low_threshold: u32,
}

fn refresh_low_stock_fn(inv: &mut Inventory, sku: &str) {
    if inv.on_hand(sku) < inv.low_threshold {
        inv.low_stock.insert(sku.to_string());
    } else {
        inv.low_stock.remove(sku);
    }
}

impl Inventory {
    pub fn new(low_threshold: u32) -> Self {
        Self {
            low_threshold,
            ..Self::default()
        }
    }

    pub fn receive(&mut self, sku: &str, qty: u32) {
        *self.stock.entry(sku.to_string()).or_insert(0) += qty;
        self.log.push(Event::Received { sku: sku.to_string(), qty });
        refresh_low_stock_fn(self, sku);
    }

    pub fn on_hand(&self, sku: &str) -> u32 {
        self.stock.get(sku).copied().unwrap_or(0)
    }

    pub fn history(&self) -> &[Event] {
        &self.log
    }

    fn refresh_low_stock(&mut self, sku: &str) {
        if self.on_hand(sku) < self.low_threshold {
            self.low_stock.insert(sku.to_string());
        } else {
            self.low_stock.remove(sku);
        }
    }
}
"#;

const LEDGER_FREE_TESTS: &str = r#"
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_after_receive() {
        let mut inv = Inventory::new(5);
        inv.receive("BOLT-M8", 10);
        assert_eq!(inv.history(), &[Event::Received { sku: "BOLT-M8".to_string(), qty: 10 }]);
    }
}
"#;

#[test]
fn free_self_argument_call_name_accepts_extra_args() {
    assert_eq!(
        super::free_self_argument_call("refresh_low_stock_fn(self, sku)"),
        Some(("refresh_low_stock_fn".to_string(), Vec::new()))
    );
}

#[test]
fn free_helper_field_use_finds_low_stock_writes() {
    let index = index(&[(LIB, LEDGER_FREE_HELPER)]);
    let callee = index
        .functions()
        .iter()
        .find(|function| function.name == "refresh_low_stock_fn");
    assert!(callee.is_some(), "free helper must be indexed");
    let Some(callee) = callee else {
        return;
    };
    assert!(super::split_signature(callee).is_some(), "split signature");
    let Some((signature, body)) = super::split_signature(callee) else {
        return;
    };
    assert!(
        super::free_fn_mut_self_param_name(&signature).is_some(),
        "mut-self param"
    );
    let Some(param) = super::free_fn_mut_self_param_name(&signature) else {
        return;
    };
    assert_eq!(param, "inv");
    let uses = super::free_fn_field_use(&body, &param);
    assert!(
        uses.writes.contains("low_stock"),
        "expected low_stock write, writes={:?}",
        uses.writes
    );
    assert!(!uses.opaque, "free helper field scan must stay bounded");
}

#[test]
fn free_helper_callee_resolves_from_probe_expression() {
    let index = index(&[
        (LIB, LEDGER_FREE_HELPER),
        ("tests/free.rs", LEDGER_FREE_TESTS),
    ]);
    let owner = owner(&index, "receive");
    assert!(
        super::container_self_type(&owner.item.container).is_some(),
        "self ty"
    );
    let Some(self_ty) = super::container_self_type(&owner.item.container) else {
        return;
    };
    let context = EffectMethods::new(&index);
    let methods = context.for_type(self_ty);
    assert!(
        super::resolve_effect_callee(
            "refresh_low_stock_fn(self, sku)",
            owner,
            self_ty,
            &index,
            &methods,
        )
        .is_some(),
        "free helper callee"
    );
    let Some((_callee, name)) = super::resolve_effect_callee(
        "refresh_low_stock_fn(self, sku)",
        owner,
        self_ty,
        &index,
        &methods,
    ) else {
        return;
    };
    assert_eq!(name, "refresh_low_stock_fn");
    let probe = effect_probe(owner, "refresh_low_stock_fn(self, sku)");
    assert!(
        super::EffectStateCarrier::establish(&probe, owner, &index, true).is_some(),
        "free-helper probe must establish a carrier"
    );
}

#[test]
fn free_self_argument_call_establishes_carrier_and_refuses_unrelated_projection() {
    let index = index(&[
        (LIB, LEDGER_FREE_HELPER),
        ("tests/free.rs", LEDGER_FREE_TESTS),
    ]);
    let carrier = establish(&index, "refresh_low_stock_fn(self, sku)");
    assert!(
        carrier.is_some(),
        "free `callee(self)` must establish the same carrier shape"
    );
    let Some(carrier) = carrier else {
        return;
    };
    let test = the_test(&index);
    assert!(
        !carrier.admits(
            test,
            &whole_object(
                r#"assert_eq!(inv.history(), &[Event::Received { sku: "BOLT-M8".to_string(), qty: 10 }]);"#
            ),
        ),
        "history must not carry a free-helper write to low_stock"
    );
}

#[test]
fn whole_object_refused_when_owner_fed_binding_is_rewritten_before_assertion() {
    const REWRITE: &str = r#"
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rewrite_check() {
        let mut inv = Inventory::new(5);
        let fresh = Inventory::new(5);
        inv.receive("BOLT-M8", 10);
        inv.stock.insert("OTHER".to_string(), 99);
        assert_eq!(inv, fresh);
    }
}
"#;
    let index = index(&[(LIB, LEDGER), ("tests/rewrite.rs", REWRITE)]);
    let test = the_test(&index);
    let carrier = establish(&index, "self.refresh_low_stock(sku);");
    assert!(
        carrier.is_some(),
        "ledger carrier must establish for rewrite fixture"
    );
    let Some(carrier) = carrier else {
        return;
    };
    let indexed = test
        .assertions
        .iter()
        .find(|fact| fact.text.contains("assert_eq!(inv, fresh)"));
    assert!(
        indexed.is_some(),
        "rewrite fixture must hold the whole-object assertion"
    );
    let Some(indexed) = indexed else {
        return;
    };
    let assertion = OracleFact {
        line: indexed.line,
        ..whole_object("assert_eq!(inv, fresh);")
    };
    assert!(
        !carrier.admits(test, &assertion),
        "a statement that names the binding between the owner call and the assertion must refuse"
    );
}

#[test]
fn whole_object_refused_when_compared_binding_reassigned_after_owner_call() {
    const REPLACE: &str = r#"
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_check() {
        let mut inv = Inventory::new(5);
        inv.receive("BOLT-M8", 10);
        inv = Inventory::new(5);
        assert_eq!(inv, Inventory::new(5));
    }
}
"#;
    let index = index(&[(LIB, LEDGER), ("tests/replace.rs", REPLACE)]);
    let test = the_test(&index);
    let carrier = establish(&index, "self.refresh_low_stock(sku);");
    assert!(
        carrier.is_some(),
        "ledger carrier must establish for replace fixture"
    );
    let Some(carrier) = carrier else {
        return;
    };
    let indexed = test
        .assertions
        .iter()
        .find(|fact| fact.text.contains("assert_eq!(inv, Inventory::new(5))"));
    assert!(
        indexed.is_some(),
        "replace fixture must hold the whole-object assertion"
    );
    let Some(indexed) = indexed else {
        return;
    };
    let assertion = OracleFact {
        line: indexed.line,
        ..whole_object("assert_eq!(inv, Inventory::new(5));")
    };
    assert!(
        !carrier.admits(test, &assertion),
        "a reassigned compared binding must not confirm the deleted effect"
    );
}

#[test]
fn unrelated_binding_rewrite_does_not_veto_compared_receiver_equality() {
    const SIBLING: &str = r#"
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sibling_rewrite() {
        let mut other = Inventory::new(5);
        let mut inv = Inventory::new(5);
        let fresh = Inventory::new(5);
        other.receive("A", 1);
        other.stock.insert("B".to_string(), 2);
        inv.receive("BOLT-M8", 10);
        assert_eq!(inv, fresh);
    }
}
"#;
    let index = index(&[(LIB, LEDGER), ("tests/sibling.rs", SIBLING)]);
    let test = the_test(&index);
    let carrier = establish(&index, "self.refresh_low_stock(sku);");
    assert!(
        carrier.is_some(),
        "ledger carrier must establish for sibling rewrite fixture"
    );
    let Some(carrier) = carrier else {
        return;
    };
    let indexed = test
        .assertions
        .iter()
        .find(|fact| fact.text.contains("assert_eq!(inv, fresh)"));
    assert!(
        indexed.is_some(),
        "sibling fixture must hold the whole-object assertion"
    );
    let Some(indexed) = indexed else {
        return;
    };
    let assertion = OracleFact {
        line: indexed.line,
        ..whole_object("assert_eq!(inv, fresh);")
    };
    assert!(
        carrier.admits(test, &assertion),
        "rewriting an unrelated owner-fed binding must not refuse the compared receiver"
    );
}

#[test]
fn shared_method_names_scan_once_for_successive_carriers() {
    let idx = index(&[(LIB, LEDGER), ("tests/ledger.rs", LEDGER_TESTS)]);
    let names = EffectMethods::new(&idx);
    let receiver = owner(&idx, "receive");
    let probe = effect_probe(receiver, "self.refresh_low_stock(sku)");
    assert!(
        EffectStateCarrier::establish_with_methods(&probe, receiver, &idx, false, &names).is_none()
    );
    assert_eq!(names.visits.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert!(names.census.get().is_none());
    let first = EffectStateCarrier::establish_with_methods(&probe, receiver, &idx, true, &names);
    let second = EffectStateCarrier::establish_with_methods(&probe, receiver, &idx, true, &names);
    assert!(
        first.is_some() && second.is_some(),
        "both carriers must establish"
    );
    let (Some(first), Some(second)) = (first, second) else {
        return;
    };
    assert_eq!(
        names.visits.load(std::sync::atomic::Ordering::Relaxed),
        idx.functions().len()
    );
    assert!(Arc::ptr_eq(&first.any_method, &second.any_method));
    assert_eq!(
        first.any_method.as_ref(),
        &BTreeSet::from([
            "receive".to_string(),
            "ship".to_string(),
            "refresh_low_stock".to_string(),
            "on_hand".to_string(),
            "history".to_string(),
            "is_low".to_string(),
            "low_skus".to_string(),
        ])
    );
    let test = the_test(&idx);
    let assertion = whole_object("assert_eq!(inv.history(), Vec::new());");
    assert!(!first.admits(test, &assertion));
    assert!(!second.admits(test, &assertion));

    let rival = format!(
        "{LEDGER}\nstruct Other; impl Other {{ fn refresh_low_stock(&mut self) {{}} fn other_only(&self) {{}} }}"
    );
    let other = index(&[(LIB, &rival), ("tests/ledger.rs", LEDGER_TESTS)]);
    let other_owner = owner(&other, "receive");
    assert!(
        EffectStateCarrier::establish_with_methods(&probe, other_owner, &other, true, &names)
            .is_none()
    );
    let rival_context = EffectMethods::new(&other);
    let original =
        EffectStateCarrier::establish_with_methods(&probe, receiver, &idx, true, &rival_context);
    assert!(original.is_some_and(|carrier| !carrier.any_method.contains("other_only")));
    assert!(rival_context.census.get().is_none());
}

#[test]
fn classifier_reuses_effect_method_names_across_probes() {
    let idx = index(&[(LIB, LEDGER), ("tests/ledger.rs", LEDGER_TESTS)]);
    let owner = owner(&idx, "receive");
    let probe = effect_probe(owner, "self.refresh_low_stock(sku)");
    let candidates = crate::analysis::classify::RelatedTestCandidateIndex::new(&idx);
    let reach = crate::analysis::classify::TransitiveReachIndex::new(&idx);
    let classify = || {
        crate::analysis::classifier::classify_probe_with_candidate_index(
            &probe,
            &idx,
            true,
            None,
            &candidates,
            &reach,
            None,
        )
    };
    methods::COLLECTIONS.with(|count| count.set(0));
    let first = serde_json::to_value(classify());
    let second = serde_json::to_value(classify());
    assert!(first.is_ok() && second.is_ok());
    assert_eq!(first.ok(), second.ok());
    assert_eq!(methods::COLLECTIONS.with(|count| count.get()), 1);
    assert_eq!(
        reach
            .effect_methods
            .visits
            .load(std::sync::atomic::Ordering::Relaxed),
        idx.functions().len(),
        "classification must use the run-local names for both probes"
    );
}

#[test]
fn census_preserves_receiver_groups_and_exact_dispatch_targets() {
    let mut idx = index(&[
        (
            "src/left.rs",
            "struct Dial; impl Dial { fn bump(&mut self) {} fn left(&self) {} }",
        ),
        (
            "src/right.rs",
            "struct Dial; impl Dial { fn bump(&mut self) {} fn right(&self) {} }",
        ),
        (
            LIB,
            r#"
            type Alias = left::Dial;
            impl Alias { fn via_alias(&self) {} fn alias_only(&self) {} }
            trait Tick { fn tick(&self) {} fn factory() {} }
            impl Tick for Alias { fn tick(&self) {} }
            struct Clock;
            impl Clock { fn via_alias(&self) {} }
            fn free() {}
        "#,
        ),
    ]);
    // Old cached facts and lexical fallback can carry an unknown container.
    let mut unknown = owner(&idx, "free").clone();
    unknown.name = "unknown".into();
    unknown.item.container = FunctionContainer::Unknown;
    idx.extend_functions([unknown]);
    let context = EffectMethods::new(&idx);
    for _ in 0..2 {
        let dial = context.for_type("Dial");
        assert_eq!(
            dial.resolve("left").map(|f| f.file.as_path()),
            Some(Path::new("src/left.rs"))
        );
        assert_eq!(
            dial.resolve("right").map(|f| f.file.as_path()),
            Some(Path::new("src/right.rs"))
        );
        assert_eq!(dial.by_name["bump"].len(), 2);
        assert!(!dial.is_contested("bump"));
        assert!(dial.resolve("bump").is_none());
        let alias = context.for_type("Alias");
        assert!(!alias.by_name.contains_key("left"));
        assert!(alias.resolve("alias_only").is_some_and(|f| matches!(&f.item.container, FunctionContainer::Inherent { self_ty } if self_ty == "Alias")));
        assert!(dial.resolve("alias_only").is_none());
        assert!(alias.is_contested("unknown"));
        assert_eq!(alias.by_name["tick"].len(), 1);
        assert!(
            matches!(&alias.by_name["tick"][0].item.container, FunctionContainer::TraitImpl { trait_path, .. } if trait_path == "Tick")
        );
        assert!(alias.is_contested("tick"));
        assert!(alias.resolve("tick").is_none());
        assert!(alias.is_contested("factory"));
        assert!(alias.is_contested("via_alias"));
        assert!(alias.resolve("via_alias").is_none());
        assert!(!alias.is_contested("free"));
    }
}

/// #6753: a free function that takes the receiver writes state a projection
/// such as `s.history()` may never read.
mod receiver_free_fn {
    use super::*;

    const STORE: &str = r#"#[derive(Debug, PartialEq)]
pub enum Event { Received { qty: u32 } }
#[derive(Default, Debug, PartialEq)]
pub struct Store { stock: u32, low: bool, log: Vec<Event> }
impl Store {
    pub fn receive(&mut self, qty: u32) {
        self.stock += qty;
        self.log.push(Event::Received { qty });
        CALL
    }
    pub fn history(&self) -> &[Event] { &self.log }
    pub fn is_low(&self) -> bool { self.low }
}
EXTRA
"#;

    const TEST: &str = r#"#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        let mut s = Store::default();
        s.receive(3);
        assert_eq!(s.history(), &[Event::Received { qty: 3 }]);
    }
}
"#;

    const SETTER: &str = "pub fn refresh_store(s: &mut Store) { s.low = s.stock < 5; }";
    const LOG_WRITER: &str =
        "pub fn refresh_store(s: &mut Store) { s.log.push(Event::Received { qty: 0 }); }";

    fn source(call: &str, extra: &str) -> String {
        STORE.replace("CALL", call).replace("EXTRA", extra)
    }

    /// The workspace with `call` in `receive` and `extra` beside it.
    fn fixture(call: &str, extra: &str) -> RustIndex {
        let lib = source(call, extra);
        index(&[(LIB, lib.as_str()), ("tests/t.rs", TEST)])
    }

    /// `(strict carrier, fail-closed carrier)` for `call` in `receive`.
    fn carriers<'i>(
        index: &'i RustIndex,
        call: &str,
    ) -> (
        Option<EffectStateCarrier<'i>>,
        Option<EffectStateCarrier<'i>>,
    ) {
        let owner = owner(index, "receive");
        let probe = effect_probe(owner, call);
        let methods = EffectMethods::new(index);
        let strict =
            EffectStateCarrier::establish_with_methods(&probe, owner, index, true, &methods);
        let open =
            EffectStateCarrier::unbounded_receiver_effect(&probe, owner, index, true, &methods);
        (strict, open)
    }

    fn projection(text: &str) -> OracleFact {
        whole_object(text)
    }

    const HISTORY: &str = "assert_eq!(s.history(), &[Event::Received { qty: 3 }]);";

    #[test]
    fn deref_and_path_receivers_establish_and_refuse_a_projection_of_another_field() {
        for (call, extra) in [
            ("refresh_store(&mut *self);", SETTER),
            ("refresh_store(self);", SETTER),
            (
                "util::refresh_store(self);",
                "pub mod util { use super::Store; pub fn refresh_store(s: &mut Store) { s.low = s.stock < 5; } }",
            ),
            ("self::refresh_store(self);", SETTER),
            ("crate::refresh_store(self);", SETTER),
        ] {
            let index = fixture(call, extra);
            let (strict, _) = carriers(&index, call);
            assert!(
                strict.is_some(),
                "`{call}` must establish a bounded carrier"
            );
            let Some(carrier) = strict else {
                return;
            };
            let test = the_test(&index);
            assert!(!carrier.admits(test, &projection(HISTORY)), "{call}");
            assert!(
                carrier.admits(test, &projection("assert_eq!(s.is_low(), true);")),
                "a projection that reads the written field still carries: {call}"
            );
        }
    }

    #[test]
    fn same_named_function_in_another_module_leaves_the_callee_unbounded() {
        let extra = "pub mod a { use super::Store; pub fn refresh_store(s: &mut Store) { s.low = s.stock < 5; } }\npub mod b { use super::Store; pub fn refresh_store(s: &mut Store) { s.low = false; } }";
        let index = fixture("a::refresh_store(self);", extra);
        let (strict, open) = carriers(&index, "a::refresh_store(self);");
        assert!(
            strict.is_none(),
            "two same-named functions are not an identity"
        );
        assert!(
            open.is_some(),
            "a receiver-lending call must get the fail-closed carrier"
        );
        let Some(open) = open else {
            return;
        };
        let test = the_test(&index);
        assert!(!open.admits(test, &projection(HISTORY)));
        assert!(!open.admits(test, &projection("assert_eq!(s.log, vec![]);")));
    }

    #[test]
    fn same_named_associated_function_is_not_a_module_function() {
        let extra = "pub mod util { use super::Store; pub fn refresh_store(s: &mut Store) { s.low = s.stock < 5; } }\nimpl Store { pub fn refresh_store(&mut self) {} }";
        let fixture_index = fixture("util::refresh_store(self);", extra);
        let (strict, open) = carriers(&fixture_index, "util::refresh_store(self);");
        assert!(strict.is_none());
        assert!(open.is_some_and(|carrier| carrier.unbounded));
    }

    #[test]
    fn field_borrow_is_bounded_by_the_lent_field_and_shadowed_callee_stays_unresolved() {
        let index = fixture(
            "set_low(&mut self.low, self.stock);",
            "pub fn set_low(l: &mut bool, st: u32) { *l = st < 5; }",
        );
        let (strict, open) = carriers(&index, "set_low(&mut self.low, self.stock);");
        assert!(strict.is_none());
        assert!(
            open.is_some(),
            "`&mut self.field` lends the receiver's state"
        );
        let Some(open) = open else {
            return;
        };
        assert!(!open.unbounded, "a field lend writes only that field");
        let test = the_test(&index);
        assert!(!open.admits(test, &projection(HISTORY)));
        assert!(
            open.admits(test, &projection("assert_eq!(s.is_low(), true);")),
            "a reader of the lent field still carries"
        );

        // A local closure named like the workspace function is not that function.
        let lib = source(
            "let refresh_store = |s: &mut Store| s.low = true; refresh_store(self);",
            SETTER,
        );
        let shadowed = super::index(&[(LIB, lib.as_str()), ("tests/t.rs", TEST)]);
        let owner = owner(&shadowed, "receive");
        let probe = effect_probe(owner, "refresh_store(self);");
        let methods = EffectMethods::new(&shadowed);
        assert!(
            EffectStateCarrier::establish_with_methods(&probe, owner, &shadowed, true, &methods)
                .is_none()
        );
    }

    #[test]
    fn unbounded_carrier_keeps_a_whole_receiver_and_refuses_aliased_projections() {
        let fixture_index = fixture("util::elsewhere(self);", "");
        let (_, open) = carriers(&fixture_index, "util::elsewhere(self);");
        assert!(
            open.is_some(),
            "an unresolved receiver-lending call is unbounded"
        );
        let Some(open) = open else {
            return;
        };
        assert!(open.unbounded);
        const WHOLE: &str = r#"#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        let mut s = Store::default();
        s.receive(3);
        let h = s.history();
        let e = Store::default();
        assert_eq!(h, &[Event::Received { qty: 3 }]);
        assert_eq!(s, e);
    }
}
"#;
        let lib = source("util::elsewhere(self);", "");
        let index = index(&[(LIB, lib.as_str()), ("tests/t.rs", WHOLE)]);
        let test = the_test(&index);
        assert!(!open.admits(
            test,
            &projection("assert_eq!(h, &[Event::Received { qty: 3 }]);")
        ));
        assert!(open.admits(test, &projection("assert_eq!(s, e);")));
    }

    #[test]
    fn written_projected_field_keeps_credit_even_when_a_field_type_is_user_defined() {
        let index = fixture("refresh_store(&mut *self);", LOG_WRITER);
        let (strict, open) = carriers(&index, "refresh_store(&mut *self);");
        assert!(
            strict.is_none(),
            "a user-typed field keeps the strict gate closed"
        );
        assert!(
            open.is_some(),
            "the callee's writes are known, so the relaxed carrier is kept"
        );
        let Some(open) = open else {
            return;
        };
        assert!(!open.unbounded);
        assert!(open.admits(the_test(&index), &projection(HISTORY)));
    }

    #[test]
    fn owner_reading_the_lent_state_keeps_the_part_c_reading() {
        // #6753 review (Devin): the owner moves the lent field's new value
        // into `log`, so a `history()` equality may observe the call.
        let lend = "set_low(&mut self.low, self.stock);";
        let index = fixture(
            "set_low(&mut self.low, self.stock); if self.low { self.log.push(Event::Received { qty: 0 }); }",
            "pub fn set_low(l: &mut bool, st: u32) { *l = st < 5; }",
        );
        let (_, open) = carriers(&index, lend);
        assert!(
            open.is_none(),
            "an owner read of the lent field is not bounded"
        );

        // Unknown writes and an owner self-method call afterwards.
        let call = "util::elsewhere(self);";
        let index = fixture(
            "util::elsewhere(self); if self.is_low() { self.stock = 0; }",
            "",
        );
        let (_, open) = carriers(&index, call);
        assert!(
            open.is_none(),
            "an owner read after an unbounded lend keeps Part C"
        );

        // A read before the call cannot carry its write within one call.
        let index = fixture("if self.low { return; } util::elsewhere(self);", "");
        let (_, open) = carriers(&index, call);
        assert!(open.is_some_and(|carrier| carrier.unbounded));
    }

    #[test]
    fn qualified_calls_ignore_local_shadows_and_aliases_refuse_the_identity() {
        let module = "pub mod util { use super::Store; pub fn refresh_store(s: &mut Store) { s.low = s.stock < 5; } }";
        // A local named like the leaf cannot shadow a qualified call.
        let call = "util::refresh_store(self);";
        let index = fixture(&format!("let refresh_store = 1; {call}"), module);
        let (strict, _) = carriers(&index, call);
        assert!(
            strict.is_some(),
            "a qualified call is not shadowed by a local"
        );

        // `use .. as refresh_store` may name another function.
        let extra = format!(
            "{module}\npub mod other {{ pub fn append() {{}} }}\nuse other::append as refresh_store;"
        );
        let index = fixture("crate::refresh_store(self);", &extra);
        let (strict, _) = carriers(&index, "crate::refresh_store(self);");
        assert!(strict.is_none(), "an aliased name is not an identity");
    }

    #[test]
    fn std_field_lend_keeps_a_projection_of_the_lent_field() {
        // #6753 review: `std::mem::replace` writes exactly the lent field, so
        // a projection reading it keeps credit and another field's does not.
        let call = "std::mem::replace(&mut self.log, vec![Event::Received { qty: 5 }]);";
        let index = fixture(call, "");
        let (_, open) = carriers(&index, call);
        assert!(open.is_some(), "a field lend must get a carrier");
        let Some(open) = open else {
            return;
        };
        assert!(!open.unbounded);
        let test = the_test(&index);
        assert!(open.admits(test, &projection(HISTORY)));
        assert!(!open.admits(test, &projection("assert_eq!(s.is_low(), true);")));
    }

    #[test]
    fn receiver_lending_shapes() {
        for call in [
            "f(self);",
            "f(&mut *self);",
            "f(&mut self.low, 1);",
            "util::f(1, self);",
            "self::f(self);",
            "f::<u32>(self);",
            "dbg!(f(&mut *self));",
        ] {
            assert!(hands_receiver_mutably(call), "{call}");
        }
        for (call, fields) in [
            ("f(&mut self.low, 1);", Some(vec!["low"])),
            (
                "std::mem::swap(&mut self.a, &mut self.b);",
                Some(vec!["a", "b"]),
            ),
            ("f(&mut self.log.items);", Some(vec!["log"])),
            ("f(&mut self.low, self);", None),
            ("f(&mut *self);", None),
            ("f(&mut self.get_mut());", None),
            ("f(self.stock);", None),
        ] {
            let expected = fields.map(|fields| {
                fields
                    .into_iter()
                    .map(str::to_string)
                    .collect::<std::collections::BTreeSet<_>>()
            });
            assert_eq!(lent_receiver_fields(call), expected, "{call}");
        }
        for call in [
            "self.f(self);",
            "f(self.stock);",
            "f(&self.low);",
            "f(&self);",
            "f(self.stock)?;",
            "sink.record(self);",
            "self.sink.record(&mut *self);",
        ] {
            assert!(!hands_receiver_mutably(call), "{call}");
        }
    }

    /// #19159 item 2: a free helper's result, a shadowed `let` and a tuple
    /// `let` are projections like the direct read. Each keeps its credit when
    /// it may hold the whole receiver.
    #[test]
    fn unbounded_carrier_refuses_projections_behind_a_helper_shadow_or_tuple() {
        const EXTRA: &str = "pub mod util { use super::Store; pub fn elsewhere(_: &mut Store) {} }\n\
             pub fn history_of(s: &Store) -> Vec<Event> { s.history().to_vec() }\n\
             pub fn copy_of(s: &Store) -> Store { s.clone() }\n";
        let call = "util::elsewhere(self);";
        let lib = source(call, EXTRA);
        const HISTORY: &str = "vec![Event::Received { qty: 3 }]";
        let admits = |setup: &str, compared: &str, expected: &str| {
            let assertion = format!("assert_eq!({compared}, {expected});");
            let test_src = format!(
                "#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        \
                 let mut s = Store::default();\n        s.receive(3);\n        {setup}\n        \
                 {assertion}\n    }}\n}}\n"
            );
            let index = index(&[(LIB, lib.as_str()), ("tests/t.rs", test_src.as_str())]);
            let (_, open) = carriers(&index, call);
            open.filter(|carrier| carrier.unbounded).map(|carrier| {
                let test = the_test(&index);
                carrier.admits(test, &super::source_whole_object(test, &assertion))
            })
        };
        for (setup, compared) in [
            ("", "s.history()"),
            ("", "&s.log"),
            ("", "history_of(&s)"),
            ("let h = history_of(&s);", "h"),
            ("let h = s.stock; let h = s.history().to_vec();", "h"),
            ("let h = 1; { let h = 2; } let h = s.log.to_vec();", "h"),
            ("let (h, _n) = (s.history().to_vec(), 1);", "h"),
            (
                "// let h = copy_of(&s);\n        let h = s.history().to_vec();",
                "h",
            ),
        ] {
            assert_eq!(
                admits(setup, compared, HISTORY),
                Some(false),
                "{setup} {compared}"
            );
        }
        for (setup, compared) in [
            ("", "copy_of(&s)"),
            ("", "(history_of(&s), s)"),
            ("let h = s.history().to_vec(); let h = s;", "h"),
            ("let h = s.history().to_vec(); let mut h = s;", "h"),
            ("let (h, _n) = (copy_of(&s), s.history().to_vec());", "h"),
            ("let ((_a, h), _n) = ((1, s), s.history().to_vec());", "h"),
            ("let history_of = |s: &Store| copy_of(s);", "history_of(&s)"),
        ] {
            assert_eq!(
                admits(setup, compared, "expected()"),
                Some(true),
                "{setup} {compared}"
            );
            assert_eq!(
                admits(setup, compared, HISTORY),
                Some(true),
                "{setup} {compared}"
            );
        }
    }
}

#[test]
fn constant_helper_equality_requires_two_fixed_receipts_at_the_assertion()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::analysis::facts::build_index;

    let fixed = "Receipt { remaining: 0 }";
    let one = "Receipt { remaining: 1 }";
    let observed = "Receipt { remaining: u32::from(inv.is_low()) }";
    let helper = "fn finish() -> Receipt { Receipt { remaining: 0 } }";
    let binding = "let actual = finish();";
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rust_constant_helper_receipt/input");
    let root = tempfile::tempdir()?;
    for dir in ["src", "tests"] {
        std::fs::create_dir(root.path().join(dir))?;
    }
    std::fs::copy(fixture.join("Cargo.toml"), root.path().join("Cargo.toml"))?;
    let production = std::fs::read_to_string(fixture.join(LIB))?;
    let check = |helper: &str,
                 binding: &str,
                 expected: &str,
                 production: &str|
     -> Result<bool, Box<dyn std::error::Error>> {
        let source = format!(
            "use rust_constant_helper_receipt::{{Inventory, Receipt}};\n{helper}\n#[test]\nfn remaining() {{\n    let mut inv = Inventory::default();\n    inv.receive(5);\n    {binding}\n    assert_eq!(actual, {expected});\n}}"
        );
        std::fs::write(root.path().join(LIB), production)?;
        std::fs::write(root.path().join("tests/api.rs"), source)?;
        let index = build_index(
            root.path(),
            &[PathBuf::from(LIB), PathBuf::from("tests/api.rs")],
        )?;
        let test = the_test(&index);
        let assertion = test.assertions.last().ok_or("missing receipt equality")?;
        Ok(
            super::super::literal_assertion::compares_constant_helper_receipt(
                test,
                assertion,
                "Inventory",
                &index,
                &Default::default(),
            ),
        )
    };
    for (callee, capture, expected, withheld) in [
        (helper, binding, fixed, true),
        (
            helper,
            "let actual = finish();\n    assert!(inv.is_low());",
            fixed,
            true,
        ),
        (
            helper,
            "let actual = finish();\n    let actual = Receipt { remaining: u32::from(inv.is_low()) };",
            one,
            false,
        ),
        (
            helper,
            "let actual = finish();\n    macro_rules! assert { ($x:expr) => { let actual = Receipt { remaining: u32::from(inv.is_low()) }; } }\n    assert!(true);",
            one,
            false,
        ),
        (
            "fn finish(_: Inventory) -> Receipt { Receipt { remaining: 0 } }",
            "let actual = finish(inv);",
            fixed,
            true,
        ),
        (
            "fn finish(inv: Inventory) -> Receipt { Receipt { remaining: u32::from(inv.is_low()) } }",
            "let actual = finish(inv);",
            one,
            false,
        ),
        (
            "fn finish() -> Receipt { Receipt { remaining: 1 } }",
            binding,
            observed,
            false,
        ),
        (
            helper,
            "let mut actual = finish(); actual.remaining = u32::from(inv.is_low());",
            one,
            false,
        ),
        (
            helper,
            "let finish = || Receipt { remaining: u32::from(inv.is_low()) }; let actual = finish();",
            one,
            false,
        ),
    ] {
        assert_eq!(
            check(callee, capture, expected, &production)?,
            withheld,
            "{callee} {capture} {expected}"
        );
    }
    let external =
        format!("{production}\npub fn finish(inv: Inventory) -> Receipt {{ {observed} }}");
    assert!(!check(
        "",
        "let actual = rust_constant_helper_receipt::finish(inv);",
        one,
        &external
    )?);
    // A trailing comma or a failure message after the two operands does not
    // change what is compared (#18520 review).
    for suffix in [",", ", \"receipt after receive\""] {
        assert!(check(
            helper,
            binding,
            &format!("{fixed}{suffix}"),
            &production
        )?);
        assert!(!check(
            "fn finish() -> Receipt { Receipt { remaining: 1 } }",
            binding,
            &format!("{observed}{suffix}"),
            &production
        )?);
    }
    let custom = production.replace("#[derive(Debug, PartialEq)]", "#[derive(Debug)]")
        + "\nimpl PartialEq for Receipt { fn eq(&self, _: &Self) -> bool { true } }";
    assert!(!check(helper, binding, fixed, &custom)?);
    Ok(())
}

#[test]
fn std_named_workspace_items_and_unresolvable_names_keep_the_part_c_reading() {
    // #18001: a workspace item sharing a std name is not the std item.
    let shadows = [
        "type BTreeSet<T> = Tracked<T>;\n",
        "struct BTreeSet<T>(T);\n",
        "use my::BTreeSet;\n",
    ];
    for shadow in shadows {
        let source = format!("{shadow}{LEDGER}");
        let idx = index(&[(LIB, &source)]);
        assert!(
            establish(&idx, "self.refresh_low_stock(sku);").is_none(),
            "`{shadow}` must refuse the gate"
        );
    }
    // A std import and an unrelated non-std import keep the carrier.
    let source = format!("use std::collections::BTreeSet as Set;\nuse my::Other;\n{LEDGER}");
    let idx = index(&[(LIB, &source)]);
    assert!(establish(&idx, "self.refresh_low_stock(sku);").is_some());

    // A file the parser could not read may hide a declaration: fail closed.
    let mut idx = index(&[(LIB, LEDGER)]);
    let mut facts = summarize_file(
        PathBuf::from("src/other.rs"),
        "type Gone = u8;\n".to_string(),
    );
    facts.used_lexical_fallback = true;
    idx.insert_file_only(PathBuf::from("src/other.rs"), facts);
    assert!(establish(&idx, "self.refresh_low_stock(sku);").is_none());
}
