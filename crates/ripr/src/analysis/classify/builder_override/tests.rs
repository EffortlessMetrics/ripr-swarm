#![cfg(not(ripr_lib_test_skip = "analysis::classify::builder_override"))]
use super::*;
use crate::domain::{OracleKind, OracleStrength};
use std::path::PathBuf;

const OWNER: &str = "src/settings.rs::impl RetryBuilder::new";

fn fields() -> Vec<String> {
    struct_literal_fields("RetryBuilder { attempts: 4, delay_ms: 100 }")
}

/// A test whose `fn` keyword sits on line 10, with the assertion on the
/// body line holding `assert`.
fn overridden(statements: &str) -> Vec<String> {
    let body = format!("fn case() {{\n{statements}\n}}");
    let line = body
        .lines()
        .position(|line| line.contains("assert"))
        .map_or(0, |index| index + 10);
    let assertion_text = body
        .lines()
        .find(|line| line.contains("assert"))
        .unwrap_or_default()
        .trim()
        .to_string();
    let test = TestSummary {
        name: "case".to_string(),
        file: PathBuf::from("src/settings.rs"),
        start_line: 10,
        end_line: 10 + body.lines().count(),
        body: body.as_str().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let assertion = OracleFact {
        line,
        text: assertion_text,
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    let setters = setter_names("attempts");
    OwnerCall::from_symbol(OWNER).map_or_else(Vec::new, |owner| {
        overridden_fields_read(&test, &assertion, owner.with_setters(&setters), &fields())
    })
}

fn attempts() -> Vec<String> {
    vec!["attempts".to_string()]
}

#[test]
fn changed_struct_literal_fields_names_a_proper_subset_only() {
    let before = "R { url: u, t: x.unwrap_or(30_000), n: 3 }";
    let after = "R { url: u, t: x.unwrap_or(3_000), n: 3 }";
    assert_eq!(
        changed_struct_literal_fields(before, after),
        Some(vec!["t".to_string()])
    );
    // Whitespace is not a change, except inside a string literal.
    assert_eq!(
        changed_struct_literal_fields(before, "R { url: u, t: x.unwrap_or(30_000), n:  3 }"),
        None
    );
    assert_eq!(
        changed_struct_literal_fields(
            "R { a: \"x y\", b: 1, c: 0 }",
            "R { a: \"x  y\", b: 1, c: 0 }"
        ),
        Some(vec!["a".to_string()])
    );
    // A different type or variant path keeps every field in play.
    assert_eq!(
        changed_struct_literal_fields("E::Old { a: 1, b: 2 }", "E::New { a: 1, b: 3 }"),
        None
    );
    // Every field changed, a different field list, a spread, or a
    // non-literal keeps every field in play.
    assert_eq!(
        changed_struct_literal_fields("R { a: 1 }", "R { a: 2 }"),
        None
    );
    assert_eq!(
        changed_struct_literal_fields("R { a: 1, b: 2 }", "R { a: 1, c: 2 }"),
        None
    );
    assert_eq!(
        changed_struct_literal_fields("R { a: 1, b: 2, ..d }", "R { a: 1, b: 3, ..d }"),
        None
    );
    assert_eq!(changed_struct_literal_fields("f(a, b)", "f(a, c)"), None);
}

#[test]
fn struct_literal_fields_reads_the_record_expression() {
    assert_eq!(
        fields(),
        vec!["attempts".to_string(), "delay_ms".to_string()]
    );
    assert_eq!(
        struct_literal_fields("Self { attempts, delay: Duration::from_millis(1), ..base }"),
        vec!["attempts".to_string(), "delay".to_string()]
    );
    assert!(struct_literal_fields("attempts + 1").is_empty());
    assert!(struct_literal_fields("if x { 1 } else { 2 }").is_empty());
    assert!(struct_literal_fields("Some(Retry { attempts: 1 })").is_empty());
}

#[test]
fn owner_call_reads_the_impl_type() {
    let owner = OwnerCall::from_symbol(OWNER).map(|owner| (owner.name, owner.impl_type));
    assert_eq!(owner, Some(("new", Some("RetryBuilder"))));
    let free =
        OwnerCall::from_symbol("src/lib.rs::defaults").map(|owner| (owner.name, owner.impl_type));
    assert_eq!(free, Some(("defaults", None)));
}

fn settings_index(setter: &str) -> RustIndex {
    let source = format!(
        "pub struct RetryBuilder {{ attempts: u32, delay_ms: u64 }}\n\
             impl RetryBuilder {{\n\
                 pub fn new() -> Self {{ RetryBuilder {{ attempts: 3, delay_ms: 100 }} }}\n\
                 {setter}\n\
             }}\n"
    );
    let path = PathBuf::from("src/settings.rs");
    let facts = crate::analysis::rust_index::summarize_file(path.clone(), source);
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(path, facts);
    index
}

#[test]
fn setter_counts_only_when_its_body_plainly_stores_the_argument() {
    for setter in [
        "pub fn attempts(mut self, attempts: u32) -> Self { self.attempts = attempts; self }",
        "pub fn attempts(mut self, n: u32) -> Self { self.attempts = n; self }",
        "pub fn attempts(&mut self, n: u32) -> &mut Self { self.attempts = n; self }",
        "pub fn attempts(self, attempts: u32) -> Self { Self { attempts, ..self } }",
        "pub fn attempts(self, n: u32) -> Self { RetryBuilder { attempts: n, ..self } }",
    ] {
        let index = settings_index(setter);
        assert!(
            setter_plainly_writes(&index, "RetryBuilder", "attempts", "attempts"),
            "{setter}"
        );
    }
    for setter in [
        // Adds, clamps, conditionally stores, or stores something else.
        "pub fn attempts(mut self, n: u32) -> Self { self.attempts += n; self }",
        "pub fn attempts(mut self, n: u32) -> Self { self.attempts = n.min(self.attempts); self }",
        "pub fn attempts(mut self, n: u32) -> Self { if n > 0 { self.attempts = n; } self }",
        "pub fn attempts(mut self, n: u32) -> Self { self.delay_ms = u64::from(n); self }",
        "pub fn attempts(self, n: u32) -> Self { self }",
        // Two parameters, or no `self`.
        "pub fn attempts(mut self, n: u32, m: u32) -> Self { self.attempts = n; self }",
    ] {
        let index = settings_index(setter);
        assert!(
            !setter_plainly_writes(&index, "RetryBuilder", "attempts", "attempts"),
            "{setter}"
        );
    }
    // Another type's method of the same name proves nothing.
    let index =
        settings_index("pub fn attempts(mut self, n: u32) -> Self { self.attempts = n; self }");
    assert!(!setter_plainly_writes(
        &index, "Retry", "attempts", "attempts"
    ));
}

/// RIPR-SPEC-0228 examples 12 and 13: a getter reads a field only when
/// its body returns that field itself.
#[test]
fn getter_counts_only_when_its_body_returns_the_field() {
    for getter in [
        "pub fn entries(&self) -> &[u32] { &self.attempts }",
        "pub fn entries(&self) -> u32 { self.attempts }",
        "pub fn entries(&self) -> &[u32] { &self.attempts[..] }",
        "pub fn entries(&self) -> Vec<u32> { self.attempts.clone() }",
        "pub fn entries(&self) -> &[u32] { self.attempts.as_slice() }",
    ] {
        let index = settings_index(getter);
        assert!(
            getter_plainly_reads(&index, "RetryBuilder", "entries", "attempts"),
            "{getter}"
        );
    }
    for getter in [
        // Another field, a value computed from the field, a statement
        // first, an argument, or a `&mut self` receiver.
        "pub fn entries(&self) -> u64 { self.delay_ms }",
        "pub fn entries(&self) -> u32 { self.attempts + 1 }",
        "pub fn entries(&self) -> Option<u32> { self.attempts.checked_sub(1) }",
        "pub fn entries(&self) -> u32 { let n = self.attempts; n }",
        "pub fn entries(&self, n: u32) -> u32 { self.attempts }",
        "pub fn entries(&mut self) -> u32 { self.attempts }",
    ] {
        let index = settings_index(getter);
        assert!(
            !getter_plainly_reads(&index, "RetryBuilder", "entries", "attempts"),
            "{getter}"
        );
    }
    // A method named after the field that returns another field.
    let index = settings_index("pub fn attempts(&self) -> u64 { self.delay_ms }");
    assert!(!getter_plainly_reads(
        &index,
        "RetryBuilder",
        "attempts",
        "attempts"
    ));
    // Another type's method of the same name proves nothing.
    let index = settings_index("pub fn entries(&self) -> u32 { self.attempts }");
    assert!(!getter_plainly_reads(
        &index, "Retry", "entries", "attempts"
    ));
    // A trait method is not an inherent getter.
    let path = PathBuf::from("src/settings.rs");
    let facts = crate::analysis::rust_index::summarize_file(
        path.clone(),
        "pub struct RetryBuilder { attempts: u32 }\n\
             pub trait Entries { fn entries(&self) -> u32; }\n\
             impl Entries for RetryBuilder { fn entries(&self) -> u32 { self.attempts } }\n"
            .to_string(),
    );
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(path, facts);
    assert!(!getter_plainly_reads(
        &index,
        "RetryBuilder",
        "entries",
        "attempts"
    ));
}

/// RIPR-SPEC-0228 keyed reads: a getter reads one entry of a field map
/// only when its body looks its own argument up in that field.
#[test]
fn keyed_getter_counts_only_when_it_looks_its_argument_up_in_the_field() {
    for (getter, fallback) in [
        (
            "pub fn entry(&self, k: &str) -> Option<&u32> { self.attempts.get(k) }",
            KeyedFallback::Absent,
        ),
        (
            "pub fn entry(&self, k: &str) -> u32 { self.attempts.get(k).copied().unwrap_or(0) }",
            KeyedFallback::Literal("0".to_string()),
        ),
        (
            "pub fn entry(&self, k: String) -> Option<u32> { self.attempts.get(&k).cloned() }",
            KeyedFallback::Absent,
        ),
        (
            "pub fn entry(&self, k: &str) -> u32 { self.attempts.get(k).copied().unwrap_or_default() }",
            KeyedFallback::TypeDefault,
        ),
        (
            "pub fn entry(&self, k: &str) -> &str { self.attempts.get(k).copied().unwrap_or(\"none\") }",
            KeyedFallback::Literal("\"none\"".to_string()),
        ),
        (
            "pub fn entry(&self, k @ _: &str) -> Option<&u32> { self.attempts.get(k) }",
            KeyedFallback::Absent,
        ),
        (
            "pub fn entry(&self, k: &str) -> &str { self.attempts.get(k).copied().unwrap_or(\"n/a x\") }",
            KeyedFallback::Literal("\"n/a x\"".to_string()),
        ),
    ] {
        let index = settings_index(getter);
        assert_eq!(
            getter_plainly_reads_key(&index, "RetryBuilder", "entry", "attempts"),
            Some(fallback),
            "{getter}"
        );
    }
    for getter in [
        // Another field, another key, arithmetic on the entry, a default
        // that reads state, a statement first, two arguments, no
        // argument, a destructured or `mut` argument, `&mut self`.
        "pub fn entry(&self, k: &str) -> Option<&u64> { self.delay_ms.get(k) }",
        "pub fn entry(&self, k: &str) -> Option<&u32> { self.attempts.get(\"x\") }",
        "pub fn entry(&self, k: &str) -> u32 { self.attempts.get(k).copied().unwrap_or(0) + 1 }",
        "pub fn entry(&self, k: &str) -> u32 { self.attempts.get(k).copied().unwrap_or(self.base) }",
        "pub fn entry(&self, k: &str) -> u32 { self.attempts.get(k).copied().map(|n| n + 1).unwrap_or(0) }",
        "pub fn entry(&self, k: &str) -> Option<&u32> { let k = k.trim(); self.attempts.get(k) }",
        "pub fn entry(&self, k: &str, j: &str) -> Option<&u32> { self.attempts.get(k) }",
        "pub fn entry(&self) -> Option<&u32> { self.attempts.get(\"x\") }",
        "pub fn entry(&self, (k, _): (&str, u8)) -> Option<&u32> { self.attempts.get(k) }",
        "pub fn entry(&self, mut k: &str) -> Option<&u32> { self.attempts.get(k) }",
        "pub fn entry(&mut self, k: &str) -> Option<&u32> { self.attempts.get(k) }",
        "pub fn entry(&self, k: &str) -> bool { self.attempts.contains_key(k) }",
    ] {
        let index = settings_index(getter);
        assert_eq!(
            getter_plainly_reads_key(&index, "RetryBuilder", "entry", "attempts"),
            None,
            "{getter}"
        );
    }
    // Another type's method of the same name proves nothing.
    let index =
        settings_index("pub fn entry(&self, k: &str) -> Option<&u32> { self.attempts.get(k) }");
    assert_eq!(
        getter_plainly_reads_key(&index, "Retry", "entry", "attempts"),
        None
    );
}

fn source_index(source: &str) -> RustIndex {
    let path = PathBuf::from("src/shelf.rs");
    let facts = crate::analysis::rust_index::summarize_file(path.clone(), source.to_string());
    let mut index = RustIndex::default();
    index.extend_functions(facts.functions.iter().cloned());
    index.insert_file_only(path, facts);
    index
}

/// RIPR-SPEC-0228 keyed reads: a constructor counts as empty only when
/// it plainly builds the map field as an empty std collection.
#[test]
fn constructor_starts_empty_only_for_a_plainly_empty_field() {
    let shelf = |derive: &str, field: &str, constructors: &str| {
        source_index(&format!(
            "use std::collections::BTreeMap;\n\
                 #[derive(Debug{derive})]\n\
                 pub struct Shelf {{ {field}, low: u32 }}\n\
                 impl Shelf {{\n{constructors}\n}}\n"
        ))
    };
    let map = "stock: BTreeMap<String, u32>";
    let starts_empty =
        |index: &RustIndex, ctor: &str| constructor_starts_empty(index, "Shelf", ctor, "stock");
    for (derive, constructors, ctor) in [
        (
            ", Default",
            "pub fn new(low: u32) -> Self { Self { low, ..Self::default() } }",
            "new",
        ),
        (
            ", Default",
            "pub fn new() -> Self { Self::default() }",
            "new",
        ),
        (", Default", "", "default"),
        (
            "",
            "pub fn new() -> Self { Shelf { stock: BTreeMap::new(), low: 1 } }",
            "new",
        ),
        (
            "",
            "pub fn new() -> Self { Self { stock: std::collections::BTreeMap::<String, u32>::default(), low: 1 } }",
            "new",
        ),
        (
            "",
            "pub fn new() -> Self { Self::with_low(3) }\npub fn with_low(low: u32) -> Self { Self { stock: Default::default(), low } }",
            "new",
        ),
        // An inherent `default` is what `Shelf::default()` calls.
        (
            "",
            "pub fn default() -> Self { Self { stock: BTreeMap::new(), low: 0 } }",
            "default",
        ),
    ] {
        assert!(
            starts_empty(&shelf(derive, map, constructors), ctor),
            "{constructors} / {ctor}"
        );
    }
    for (derive, field, constructors, ctor) in [
        // Seeds the map, or builds it somewhere the check cannot see.
        (
            "",
            map,
            "pub fn new() -> Self { let mut stock = BTreeMap::new(); stock.insert(\"K\".into(), 5); Self { stock, low: 1 } }",
            "new",
        ),
        (
            "",
            map,
            "pub fn new() -> Self { Self { stock: BTreeMap::from([(\"K\".into(), 5)]), low: 1 } }",
            "new",
        ),
        (
            "",
            map,
            "pub fn new(stock: BTreeMap<String, u32>) -> Self { Self { stock, low: 1 } }",
            "new",
        ),
        ("", map, "pub fn new() -> Self { build() }", "new"),
        (
            "",
            map,
            "pub fn new() -> Self { Other { stock: BTreeMap::new(), low: 1 } }",
            "new",
        ),
        // A statement first, or a delegation to another type's constructor.
        (
            "",
            map,
            "pub fn new() -> Self { let low = 1; Self { stock: BTreeMap::new(), low } }",
            "new",
        ),
        (
            "",
            map,
            "pub fn new() -> Self { Other::make() }\npub fn make() -> Self { Self { stock: BTreeMap::new(), low: 1 } }",
            "new",
        ),
        // No `Default` at all, and a constructor that calls itself.
        ("", map, "pub fn new() -> Self { Self::default() }", "new"),
        ("", map, "pub fn new() -> Self { Self::new() }", "new"),
        // A derived Default over a field that is not a std collection, or
        // `Default::default()` / a std constructor for a field that is not
        // one (a custom map's default may be seeded).
        (", Default", "stock: Stock", "", "default"),
        (
            "",
            "stock: Stock",
            "pub fn new() -> Self { Self { stock: Default::default(), low: 1 } }",
            "new",
        ),
        // No such constructor.
        (", Default", map, "", "with"),
    ] {
        assert!(
            !starts_empty(&shelf(derive, field, constructors), ctor),
            "{constructors} / {ctor}"
        );
    }
    let manual = |body: &str| {
        source_index(&format!(
            "use std::collections::BTreeMap;\n\
                 pub struct Shelf {{ {map} }}\n\
                 impl Default for Shelf {{ fn default() -> Self {{ {body} }} }}\n"
        ))
    };
    assert!(starts_empty(
        &manual("Self { stock: BTreeMap::new() }"),
        "default"
    ));
    // A spread takes the field from a `Default` that must itself be empty.
    let seeding_default = |extra: &str| {
        source_index(&format!(
            "use std::collections::BTreeMap;\n\
                 pub struct Shelf {{ {map}, low: u32 }}\n\
                 impl Default for Shelf {{ fn default() -> Self {{ Self {{ stock: BTreeMap::from([(\"K\".into(), 5)]), low: 0 }} }} }}\n\
                 impl Shelf {{ {extra} }}\n"
        ))
    };
    assert!(!starts_empty(
        &seeding_default("pub fn new(low: u32) -> Self { Self { low, ..Self::default() } }"),
        "new"
    ));
    // An inherent `default` shadows the trait's at `Shelf::default()`,
    // but `Default::default()` (directly or as a spread) runs the trait's.
    let both = seeding_default(
        "pub fn default() -> Self { Self { stock: BTreeMap::new(), low: 1 } }\n\
             pub fn spread(low: u32) -> Self { Self { low, ..Default::default() } }",
    );
    assert!(starts_empty(&both, "default"));
    assert!(!starts_empty(&both, TRAIT_DEFAULT));
    assert!(!starts_empty(&both, "spread"));
    assert!(!starts_empty(
        &manual("let mut s = Self { stock: BTreeMap::new() }; s.stock.insert(\"K\".into(), 5); s"),
        "default"
    ));
    // A nested field path is never checked.
    assert!(!constructor_starts_empty(
        &shelf(", Default", map, ""),
        "Shelf",
        "default",
        "stock.inner"
    ));
}

/// RIPR-SPEC-0228 keyed reads: an earlier call on the test binding
/// counts only when its method, and the helpers it calls, spell no
/// literal equal to the expected value and hand `self` to nothing else.
#[test]
fn method_cannot_store_refuses_methods_spelling_the_expected_value() {
    let cannot_store = |methods: &str, expected: &str| {
        let index = source_index(&format!(
            "pub struct Shelf {{ stock: BTreeMap<String, u32>, log: Vec<u32> }}\n\
                 impl Shelf {{\n{methods}\n}}\n"
        ));
        method_cannot_store(&index, "Shelf", "prime", "stock", expected)
    };
    for (methods, write) in [
        (
            "pub fn prime(&mut self, sku: &str, qty: u32) { if self.stock.contains_key(sku) { return; } self.stock.insert(sku.to_string(), qty); self.log.push(qty); }",
            EarlierWrite::Overwrites,
        ),
        (
            "pub fn prime(&mut self, qty: u32) { self.stock.insert(\"K\".into(), qty.clone()); self.note(); }\nfn note(&mut self) { self.log.push(1); }",
            EarlierWrite::Overwrites,
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { self.put(k, q); }\nfn put(&mut self, k: &str, v: u32) { self.stock.insert(k.into(), v); }",
            EarlierWrite::Overwrites,
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { *self.stock.entry(k.into()).or_insert(0) += q; self.log.push(q); }",
            EarlierWrite::Accumulates,
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { *self.stock.entry(k.into()).or_default() += q; }",
            EarlierWrite::Accumulates,
        ),
        (
            "pub fn prime(&self, k: &str) -> bool { self.stock.contains_key(k) }",
            EarlierWrite::Reads,
        ),
    ] {
        assert_eq!(cannot_store(methods, "7"), Some(write), "{methods}");
    }
    for (methods, expected) in [
        (
            "pub fn prime(&mut self) { self.stock.insert(\"K\".into(), 7); }",
            "7",
        ),
        (
            "pub fn prime(&mut self) { self.stock.insert(\"K\".into(), 7u32); }",
            "7",
        ),
        (
            "pub fn prime(&mut self) { self.stock.insert(\"K\".into(), 7); }",
            "-7",
        ),
        (
            "pub fn prime(&mut self) { self.stock.insert(\"K\".into(), \"x\\n\".len() as u32); }",
            "\"x\\n\"",
        ),
        (
            "pub fn prime(&mut self) { self.load(); }\nfn load(&mut self) { self.stock.insert(\"K\".into(), 7); }",
            "7",
        ),
        ("pub fn prime(&mut self) { self.missing(); }", "7"),
        ("pub fn prime(&mut self) { seed(self); }", "7"),
        ("pub fn prime(&mut self) { seed(&mut self.stock); }", "7"),
        ("pub fn prime(&mut self) { self.prime(); }", "7"),
        // The value under another name: a constant, a field, a call.
        (
            "pub fn prime(&mut self) { self.stock.insert(\"K\".into(), SEED); }",
            "7",
        ),
        (
            "pub fn prime(&mut self) { self.stock.insert(\"K\".into(), self.base); }",
            "7",
        ),
        (
            "pub fn prime(&mut self) { self.stock.insert(\"K\".into(), five()); }",
            "7",
        ),
        (
            "pub fn prime(&mut self) { self.stock = Self::defaults(); }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str) { *self.stock.entry(k.into()).or_insert(0) += SEED; }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { *self.stock.entry(k.into()).or_insert(q) += q; }",
            "7",
        ),
        (
            "pub fn prime(&mut self) { self.stock.extend([(\"K\".into(), 1)]); }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str) { *self.stock.entry(k.into()).or_default() += self.stock.len() as u32; }",
            "7",
        ),
        // A converted parameter: `true.into()` is 1, `5.to_string()` is "5".
        (
            "pub fn prime(&mut self, k: &str, on: bool) { self.stock.insert(k.into(), on.into()); }",
            "1",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { self.put(k, q.into()); }\nfn put(&mut self, k: &str, v: u32) { self.stock.insert(k.into(), v); }",
            "7",
        ),
        // A value computed from parameters (#7988).
        (
            "pub fn prime(&mut self, k: &str, a: u32, b: u32) { self.stock.insert(k.into(), a + b); }",
            "7",
        ),
        // A shadowed or `mut` parameter, a helper handed a constant, and
        // a nonzero `or_insert` start summing to the expected value.
        (
            "pub fn prime(&mut self, k: &str, q: u32) { let q = SEED; self.stock.insert(k.into(), q); }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { let q = q + 2; self.stock.insert(k.into(), q); }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, mut q: u32) { q += 2; self.stock.insert(k.into(), q); }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { for q in [q + 2] { self.stock.insert(k.into(), q); } }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str) { self.put(k, SEED); }\nfn put(&mut self, k: &str, v: u32) { self.stock.insert(k.into(), v); }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { self.put(k, q + 2); }\nfn put(&mut self, k: &str, v: u32) { self.stock.insert(k.into(), v); }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { *self.stock.entry(k.into()).or_insert(2) += q; }",
            "7",
        ),
        // Two writes can sum to the expected value; a macro can rebind a
        // parameter unseen; a loop or closure can repeat a write.
        (
            "pub fn prime(&mut self, k: &str, q: u32) { self.bump(k, 2); self.bump(k, q); }\nfn bump(&mut self, k: &str, v: u32) { *self.stock.entry(k.into()).or_insert(0) += v; }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, a: u32, b: u32) { *self.stock.entry(k.into()).or_insert(0) += a; *self.stock.entry(k.into()).or_insert(0) += b; }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { shadow!(q); self.stock.insert(k.into(), q); }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { for _ in 0..2 { *self.stock.entry(k.into()).or_insert(0) += q; } }",
            "7",
        ),
        (
            "pub fn prime(&mut self, k: &str, q: u32) { let mut f = || self.put(k, q); f(); f(); }\nfn put(&mut self, k: &str, v: u32) { *self.stock.entry(k.into()).or_insert(0) += v; }",
            "7",
        ),
        ("", "7"),
    ] {
        assert_eq!(
            cannot_store(methods, expected),
            None,
            "{methods} / {expected}"
        );
    }
}

/// A `#[cfg(test)]` impl defining the same method may be the body the
/// test build runs, so no body resolves.
#[test]
fn inherent_method_body_refuses_a_test_only_twin() {
    let production = "pub struct Shelf { stock: BTreeMap<String, u32> }\n\
                          impl Shelf { pub fn count(&self, k: &str) -> u32 { self.stock.get(k).copied().unwrap_or(0) } }\n";
    assert!(inherent_method_body(&source_index(production), "Shelf", "count").is_some());
    let twinned = format!(
        "{production}#[cfg(test)]\nmod tests {{ use super::*; impl Shelf {{ pub fn count(&self, _k: &str) -> u32 {{ 5 }} }} }}\n"
    );
    assert!(inherent_method_body(&source_index(&twinned), "Shelf", "count").is_none());
}

/// RIPR-SPEC-0228 keyed reads: two modules declaring the same type name
/// A bare collection name counts as std only when imported from
/// `std::collections` and not reused by a local item, alias or generic.
#[test]
fn constructor_starts_empty_requires_a_std_collection_type() {
    let starts_empty = |prelude: &str, generics: &str, ty: &str| {
        let index = source_index(&format!(
            "{prelude}\n#[derive(Default)]\npub struct Shelf{generics} {{ stock: {ty} }}\n"
        ));
        constructor_starts_empty(&index, "Shelf", "default", "stock")
    };
    let map = "BTreeMap<String, u32>";
    assert!(starts_empty("use std::collections::BTreeMap;", "", map));
    assert!(starts_empty(
        "use std::collections::{BTreeMap, HashSet};",
        "",
        map
    ));
    assert!(starts_empty(
        "",
        "",
        "std::collections::BTreeMap<String, u32>"
    ));
    assert!(starts_empty(
        "",
        "",
        "::std::collections::HashMap<String, u32>"
    ));
    for (prelude, generics) in [
        ("", ""),
        (
            "use seeded::BTreeMap;\nmod seeded { pub struct BTreeMap<K, V>(K, V); }",
            "",
        ),
        (
            "use std::collections::BTreeMap;\nmod seeded { pub struct BTreeMap; }",
            "",
        ),
        ("use std::collections::HashMap as BTreeMap;", ""),
        (
            "use std::collections::BTreeMap;\ntype BTreeMap<K, V> = Vec<(K, V)>;",
            "",
        ),
        ("use std::collections::BTreeMap;", "<BTreeMap>"),
        ("use std::collections::*;", ""),
        (
            "use std::collections::BTreeMap;\nmod other { use seeded::BTreeMap; }",
            "",
        ),
        ("mod tests { use std::collections::BTreeMap; }", ""),
    ] {
        assert!(
            !starts_empty(prelude, generics, map),
            "{prelude} / {generics}"
        );
    }
}

/// make bare-name method resolution unsafe.
#[test]
fn constructor_starts_empty_refuses_a_type_name_declared_twice() {
    let index = source_index(
        "use std::collections::BTreeMap;\n\
             pub mod a { #[derive(Default)] pub struct S { stock: BTreeMap<String, u32> } }\n\
             pub mod b { pub struct S { stock: BTreeMap<String, u32> } }\n",
    );
    assert!(!constructor_starts_empty(&index, "S", "default", "stock"));
    let index = source_index(
        "pub mod a { use std::collections::BTreeMap;\n\
             #[derive(Default)] pub struct S { stock: BTreeMap<String, u32> } }\n",
    );
    assert!(constructor_starts_empty(&index, "S", "default", "stock"));
}

/// RIPR-SPEC-0228 keyed reads: the owner may touch the inserted map
/// elsewhere only to read it, itself or through its helpers.
#[test]
fn owner_touches_field_only_at_its_insert() {
    let touches = |owner: &str, helpers: &str| {
        let source = format!(
            "pub struct Shelf {{ stock: BTreeMap<String, u32>, low_stock: Vec<String> }}\n\
                 impl Shelf {{\n{owner}\n{helpers}\n}}\n"
        );
        let index = source_index(&source);
        // The owner starts on file line 3 and its insert is line 5.
        owner_touches_field_only_at(
            &index,
            "src/shelf.rs::impl Shelf::put",
            owner,
            3,
            5,
            "stock",
        )
    };
    let owner = |middle: &str| {
        format!(
            "pub fn put(&mut self, sku: &str, qty: u32) {{\n    let had = self.stock.get(sku).copied();\n    self.stock.insert(sku.to_string(), qty);\n{middle}\n}}"
        )
    };
    for (middle, helpers) in [
        ("    self.low_stock.push(sku.to_string());", ""),
        (
            "    if self.stock.len() > 3 { self.refresh(sku); }",
            "fn refresh(&mut self, sku: &str) { if self.count(sku) < 2 { self.low_stock.push(sku.into()); } }\nfn count(&self, sku: &str) -> u32 { self.stock.get(sku).copied().unwrap_or(0) }",
        ),
        (
            "    let _ = self.stock.is_empty() || self.stock.contains_key(sku);",
            "",
        ),
        // The same read-only helper called twice.
        (
            "    let _ = self.count(sku) + self.count(\"other\");",
            "fn count(&self, sku: &str) -> u32 { self.stock.get(sku).copied().unwrap_or(0) }",
        ),
    ] {
        assert!(touches(&owner(middle), helpers), "{middle}");
    }
    for (middle, helpers) in [
        ("    self.stock.insert(sku.to_string(), qty + 1);", ""),
        (
            "    *self.stock.entry(sku.to_string()).or_insert(0) += 1;",
            "",
        ),
        ("    self.stock.clear();", ""),
        (
            "    self.bump(sku);",
            "fn bump(&mut self, sku: &str) { self.stock.insert(sku.into(), 9); }",
        ),
        ("    self.missing(sku);", ""),
        ("    reset(self);", ""),
        ("    std::mem::take(&mut self.stock);", ""),
        (
            "    self.again(sku);",
            "fn again(&mut self, sku: &str) { self.again(sku); }",
        ),
    ] {
        assert!(!touches(&owner(middle), helpers), "{middle}");
    }
    // The probe line must hold a statement.
    assert!(!owner_touches_field_only_at(
        &source_index("pub struct Shelf;"),
        "src/shelf.rs::impl Shelf::put",
        "fn put(&mut self) {}",
        3,
        1,
        "stock",
    ));
}

/// RIPR-SPEC-0228 keyed reads: an expected value the getter also
/// returns for a missing key cannot show the insert ran.
#[test]
fn keyed_fallback_differs_only_from_a_distinct_literal() {
    let zero = KeyedFallback::Literal("0".to_string());
    assert!(zero.differs_from("7"));
    assert!(zero.differs_from("7u32"));
    assert!(zero.differs_from("-1"));
    for same_or_unknown in ["0", "0u32", "0_0", "0.0", "expected", "0x7", "1e3", "7 + 0"] {
        assert!(!zero.differs_from(same_or_unknown), "{same_or_unknown}");
    }
    let none = KeyedFallback::Literal("\"none\"".to_string());
    assert!(none.differs_from("\"bolt\""));
    assert!(!none.differs_from("\"none\""));
    assert!(KeyedFallback::Absent.differs_from("Some(&7)"));
    assert!(!KeyedFallback::Absent.differs_from("None"));
    assert!(!KeyedFallback::Absent.differs_from("expected"));
    let default = KeyedFallback::TypeDefault;
    for distinct in ["5", "\"x\"", "true", "'a'", "0.5"] {
        assert!(default.differs_from(distinct), "{distinct}");
    }
    for same_or_unknown in ["0", "0usize", "\"\"", "false", "count", "-0"] {
        assert!(!default.differs_from(same_or_unknown), "{same_or_unknown}");
    }
}

#[test]
fn parameter_rebound_finds_shadows_and_assignments() {
    let rebound = |body: &str| {
        parameter_rebound(
            &format!("pub fn put(&mut self, sku: &str, qty: u32) {{ {body} }}"),
            "sku",
        )
    };
    assert!(!rebound("self.m.insert(sku.to_string(), qty);"));
    assert!(!rebound(
        "let other = sku; self.m.insert(sku.to_string(), qty);"
    ));
    for shadowing in [
        "let sku = \"LAST\"; self.m.insert(sku.to_string(), qty);",
        "if let Some(sku) = self.alias.get(sku) { self.m.insert(sku.to_string(), qty); }",
        "self.items.iter().for_each(|sku| { self.m.insert(sku.to_string(), qty); });",
        "let mut s = sku; s = \"x\"; let sku = s; self.m.insert(sku.to_string(), qty);",
    ] {
        assert!(rebound(shadowing), "{shadowing}");
    }
    assert!(parameter_rebound(
        "pub fn put(&mut self, mut sku: &str) { sku = \"x\"; self.m.insert(sku.to_string(), 1); }",
        "sku"
    ));
    assert!(parameter_rebound("not rust {", "sku"));
}

#[test]
fn function_returns_value_reads_the_signature() {
    assert!(function_returns_value(
        "pub fn place(&mut self, q: u32) -> Result<(), String> { Ok(()) }"
    ));
    assert!(!function_returns_value(
        "pub fn restock(&mut self, sku: &str, qty: u32) { }"
    ));
    assert!(!function_returns_value(
        "pub fn f<F: Fn() -> u8>(&mut self, f: F) { }"
    ));
    assert!(function_returns_value("not rust {"));
}

#[test]
fn unverified_setter_name_leaves_the_token_confirming() {
    let body = "fn case() {\n    let retry = RetryBuilder::new().attempts(5).build();\n    assert_eq!(retry.attempts, 5);\n}";
    let test = TestSummary {
        name: "case".to_string(),
        file: PathBuf::from("src/settings.rs"),
        start_line: 10,
        end_line: 13,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let assertion = OracleFact {
        line: 12,
        text: "assert_eq!(retry.attempts, 5);".to_string(),
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    let read = OwnerCall::from_symbol(OWNER)
        .map(|owner| overridden_fields_read(&test, &assertion, owner, &fields()));
    assert_eq!(read, Some(Vec::new()));
}

#[test]
fn setter_chained_into_the_binding_overrides_the_read_field() {
    assert_eq!(
        overridden(
            "    let retry = RetryBuilder::new().attempts(5).build();\n    assert_eq!(retry.attempts, 5);"
        ),
        attempts()
    );
    // The chain inside the assertion itself, and `with_`/`set_` setters.
    assert_eq!(
        overridden("    assert_eq!(RetryBuilder::new().with_attempts(5).build().attempts, 5);"),
        attempts()
    );
    assert_eq!(
        overridden(
            "    let retry = Self::new().set_attempts(5).build();\n    assert_eq!(retry.attempts, 5);"
        ),
        attempts()
    );
}

/// The allocation-free setter-name predicate must accept exactly the
/// names `setter_names` builds. The self-referential cases matter: a
/// field named `set_x` makes `set_set_x` a legitimate setter name, and a
/// field named `with_x` makes `with_with_x` one.
#[test]
fn setter_name_predicate_matches_the_allocating_set() {
    let fields = [
        "attempts", "timeout", "", "set_x", "with_x", "x", "setter", "with", "set",
    ];
    let mut names: Vec<String> = vec![
        String::new(),
        "attempts".into(),
        "with_attempts".into(),
        "set_attempts".into(),
        "with_with_attempts".into(),
        "set_set_attempts".into(),
        "attempts_extra".into(),
        "with_attempts_extra".into(),
        "withattempts".into(),
        "attemptswith".into(),
        "With_attempts".into(),
        "SET_ATTEMPTS".into(),
        "setter".into(),
    ];
    for field in &fields {
        for setter in setter_names(field) {
            names.push(setter);
        }
        names.push(format!("with_{field}"));
        names.push(format!("set_{field}"));
    }
    for field in &fields {
        for name in &names {
            let expected = setter_names(field).iter().any(|setter| setter == name);
            assert_eq!(
                is_setter_name(name, field),
                expected,
                "field={field:?} name={name:?}"
            );
        }
    }
}

#[test]
fn method_after_verified_setter_is_not_an_override() {
    // `.reset()` sits after the setter and may restore the default; fail
    // closed (no override credit) rather than a false weakly_exposed gap.
    assert!(
        overridden(
            "    let retry = RetryBuilder::new().attempts(5).reset().build();\n    assert_eq!(retry.attempts, 5);"
        )
        .is_empty()
    );
}

#[test]
fn method_before_verified_setter_is_still_an_override() {
    assert_eq!(
        overridden(
            "    let retry = RetryBuilder::new().reset().attempts(5).build();\n    assert_eq!(retry.attempts, 5);"
        ),
        attempts()
    );
}

#[test]
fn setter_reaching_the_value_through_let_hops_overrides() {
    // Setter on an intermediate binding's chain.
    assert_eq!(
        overridden(
            "    let builder = RetryBuilder::new();\n    let retry = builder.attempts(5).build();\n    assert_eq!(retry.attempts, 5);"
        ),
        attempts()
    );
    // Reassigned through its own setter.
    assert_eq!(
        overridden(
            "    let mut builder = RetryBuilder::new();\n    builder = builder.attempts(5);\n    let retry = builder.build();\n    assert_eq!(retry.attempts, 5);"
        ),
        attempts()
    );
    // A field assignment after the binding's `let`.
    assert_eq!(
        overridden(
            "    let mut builder = RetryBuilder::new();\n    builder.attempts = 5;\n    let retry = builder.build();\n    assert_eq!(retry.attempts, 5);"
        ),
        attempts()
    );
}

#[test]
fn default_read_without_setter_is_not_overridden() {
    assert!(
        overridden(
            "    let retry = RetryBuilder::new().build();\n    assert_eq!(retry.attempts, 3);"
        )
        .is_empty()
    );
}

#[test]
fn setter_on_another_field_leaves_the_read_field_observed() {
    assert!(
        overridden(
            "    let retry = RetryBuilder::new().delay_ms(5).build();\n    assert_eq!(retry.attempts, 3);"
        )
        .is_empty()
    );
}

#[test]
fn discarded_setter_result_is_not_an_override() {
    // A by-value setter whose new builder is dropped leaves `builder`
    // defaulted; a `&mut self` setter cannot be told apart here, so the
    // statement keeps the credit either way.
    assert!(
        overridden(
            "    let builder = RetryBuilder::new();\n    builder.with_attempts(5);\n    let retry = builder.build();\n    assert_eq!(retry.attempts, 3);"
        )
        .is_empty()
    );
}

#[test]
fn a_later_unrecognized_touch_of_the_binding_leaves_it_unread() {
    // The field write is real, but a later mutation, a conditional
    // reassignment or a mutable borrow may restore the default.
    for later in [
        "    builder.reset();",
        "    if reset { builder = RetryBuilder::new(); }",
        "    let alias = &mut builder;\n    alias.attempts = 3;",
        "    builder.attempts += 1;",
    ] {
        let statements = format!(
            "    let mut builder = RetryBuilder::new();\n    builder.attempts = 5;\n{later}\n    assert_eq!(builder.attempts, 5);"
        );
        assert!(overridden(&statements).is_empty(), "{later}");
    }
    // A plain read of the binding keeps the override.
    assert_eq!(
        overridden(
            "    let mut builder = RetryBuilder::new();\n    builder.attempts = 5;\n    let label = format!(\"{}\", builder.delay_ms);\n    assert_eq!(builder.attempts, 5);"
        ),
        attempts()
    );
}

#[test]
fn setter_inside_an_argument_is_not_on_the_chain() {
    assert!(
        overridden(
            "    let retry = RetryBuilder::new().with_other(other.attempts(5)).build();\n    assert_eq!(retry.attempts, 3);"
        )
        .is_empty()
    );
}

#[test]
fn writes_before_a_shadowing_let_do_not_count() {
    // The setter applies to the first `builder`; the read comes from the
    // second, defaulted one.
    assert!(
        overridden(
            "    let mut builder = RetryBuilder::new();\n    builder.attempts = 5;\n    let builder = RetryBuilder::new();\n    let retry = builder.build();\n    assert_eq!(retry.attempts, 3);"
        )
        .is_empty()
    );
}

#[test]
fn unrelated_or_unreadable_values_keep_the_credit() {
    // A setter on a value from another type's `new`.
    assert!(
        overridden(
            "    let retry = Other::new().attempts(5).build();\n    assert_eq!(retry.attempts, 5);"
        )
        .is_empty()
    );
    // A binding the test never `let`-binds (a parameter, a static).
    assert!(overridden("    assert_eq!(retry.attempts, 5);").is_empty());
    // A field read on a setter result but also a getter-shaped mention.
    assert!(
        overridden(
            "    let retry = RetryBuilder::new().attempts(5).build();\n    assert_eq!(retry.attempts, retry.attempts());"
        )
        .is_empty()
    );
    // The field name only in a string literal or comment of the body.
    assert!(
        overridden(
            "    // retry.attempts(5)\n    let retry = RetryBuilder::new().build();\n    assert_eq!(retry.attempts, 3, \".attempts(5)\");"
        )
        .is_empty()
    );
    // A write inside a branch is not straight-line.
    assert!(
        overridden(
            "    let mut builder = RetryBuilder::new();\n    if flag { builder.attempts = 5; }\n    let retry = builder.build();\n    assert_eq!(retry.attempts, 3);"
        )
        .is_empty()
    );
}

#[test]
fn an_unlocatable_assertion_keeps_the_credit() {
    // Two assertions on the oracle's line: which one the fact is cannot
    // be read, so nothing is overridden.
    assert!(
        overridden(
            "    let retry = RetryBuilder::new().attempts(5).build();\n    assert_eq!(retry.attempts, 5); assert!(true);"
        )
        .is_empty()
    );
}

#[test]
fn assertion_macro_line_index_matches_zero_based_body_line() {
    use crate::analysis::syntax::{parse_clean_source_file, ra::LineIndex};
    use ra_ap_syntax::{AstNode, ast};

    for body in [
        "fn case() { assert_eq!(1, 1); }\n",
        "fn case() {\nassert_eq!(1, 1);\n}\n",
        "assert_eq!(1, 1);\n",
    ] {
        let lines = LineIndex::new(body);
        let parsed = parse_clean_source_file(body);
        assert!(
            parsed.is_some(),
            "fixture body must parse cleanly: {body:?}"
        );
        let Some(parse) = parsed else {
            return;
        };
        for call in parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
        {
            let start = call
                .path()
                .map(|path| path.syntax().text_range().start())
                .unwrap_or_else(|| call.syntax().text_range().start());
            let offset = usize::from(start);
            let old = body
                .get(..offset)
                .map(|prefix| prefix.matches('\n').count());
            let new = lines.line(start).saturating_sub(1);
            assert_eq!(old, Some(new), "macro at offset {offset} in {body:?}");
            if offset == 0 {
                assert_eq!(new, 0, "offset zero must be body line zero");
            }
        }
    }
}

#[test]
fn overridden_fields_read_parses_each_test_body_once_per_thread() {
    clear_overridden_test_body_cache();
    let body = concat!(
        "fn case() {\n",
        "    let retry = RetryBuilder::new().attempts(5).build();\n",
        "    assert_eq!(retry.attempts, 5);\n",
        "    assert_eq!(retry.delay_ms, 100);\n",
        "}"
    );
    let test = TestSummary {
        name: "case".to_string(),
        file: PathBuf::from("src/settings.rs"),
        start_line: 10,
        end_line: 14,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let setters = setter_names("attempts");
    let resolve_owner = || OwnerCall::from_symbol(OWNER).map(|owner| owner.with_setters(&setters));
    let assertion_first = OracleFact {
        line: 12,
        text: "assert_eq!(retry.attempts, 5);".to_string(),
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    let assertion_second = OracleFact {
        line: 13,
        text: "assert_eq!(retry.delay_ms, 100);".to_string(),
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    let before = overridden_test_body_parse_count();
    for _ in 0..3 {
        if let Some(owner) = resolve_owner() {
            let _ = overridden_fields_read(&test, &assertion_first, owner, &fields());
            let _ = overridden_fields_read(&test, &assertion_second, owner, &fields());
        }
    }
    let parses = overridden_test_body_parse_count() - before;
    assert!(
        resolve_owner().is_some(),
        "OWNER must resolve for this fixture"
    );
    assert_eq!(
        parses, 1,
        "one parser-backed read of the test body across assertions and calls"
    );
}

#[test]
fn overridden_fields_read_rereads_when_body_text_changes_under_same_identity() {
    clear_overridden_test_body_cache();
    let file = PathBuf::from("src/settings.rs");
    let setters = setter_names("attempts");
    let resolve_owner = || OwnerCall::from_symbol(OWNER).map(|owner| owner.with_setters(&setters));
    let body_v1 = concat!(
        "fn case() {\n",
        "    let retry = RetryBuilder::new().attempts(5).build();\n",
        "    assert_eq!(retry.attempts, 5);\n",
        "}"
    );
    let body_v2 = concat!(
        "fn case() {\n",
        "    let retry = RetryBuilder::new().build();\n",
        "    assert_eq!(retry.delay_ms, 100);\n",
        "}"
    );
    let shared = |body: &str| TestSummary {
        name: "case".to_string(),
        file: file.clone(),
        start_line: 10,
        end_line: 12,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let assertion_v1 = OracleFact {
        line: 12,
        text: "assert_eq!(retry.attempts, 5);".to_string(),
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    let assertion_v2 = OracleFact {
        line: 12,
        text: "assert_eq!(retry.delay_ms, 100);".to_string(),
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    let Some(owner) = resolve_owner() else {
        return;
    };
    assert_eq!(
        overridden_fields_read(&shared(body_v1), &assertion_v1, owner, &fields()),
        attempts()
    );
    let before = overridden_test_body_parse_count();
    let _ = overridden_fields_read(&shared(body_v1), &assertion_v1, owner, &fields());
    assert_eq!(
        overridden_test_body_parse_count() - before,
        0,
        "same body text must not re-parse"
    );
    let _ = overridden_fields_read(&shared(body_v2), &assertion_v2, owner, &fields());
    assert_eq!(
        overridden_test_body_parse_count() - before,
        1,
        "edited body under the same identity must re-parse"
    );
}

#[test]
fn overridden_fields_read_clears_cache_when_identity_capacity_exceeded() {
    clear_overridden_test_body_cache();
    let setters = setter_names("attempts");
    let resolve_owner = || OwnerCall::from_symbol(OWNER).map(|owner| owner.with_setters(&setters));
    let Some(owner) = resolve_owner() else {
        return;
    };
    for index in 0..4 {
        let name = format!("case_{index}");
        let body = format!("fn {name}() {{ assert!(true); }}");
        let line = 100 + index;
        let test = TestSummary {
            name,
            file: PathBuf::from("src/settings.rs"),
            start_line: line,
            end_line: line,
            body: body.as_str().into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        };
        let assertion = OracleFact {
            line,
            text: "assert!(true);".to_string(),
            kind: OracleKind::ExactValue,
            strength: OracleStrength::Strong,
            observed_tokens: Vec::new(),
            ok_value_observed: None,
        };
        let _ = overridden_fields_read(&test, &assertion, owner, &fields());
    }
    assert_eq!(
        overridden_test_body_cache_len(),
        4,
        "test builds use a capacity of four identities"
    );
    let overflow = TestSummary {
        name: "case_overflow".to_string(),
        file: PathBuf::from("src/settings.rs"),
        start_line: 200,
        end_line: 200,
        body: "fn case_overflow() { assert!(true); }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let assertion = OracleFact {
        line: 200,
        text: "assert!(true);".to_string(),
        kind: OracleKind::ExactValue,
        strength: OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    let _ = overridden_fields_read(&overflow, &assertion, owner, &fields());
    assert_eq!(
        overridden_test_body_cache_len(),
        1,
        "a fifth identity clears the map before insert"
    );
}
