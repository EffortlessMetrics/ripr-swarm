use super::*;

fn params(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, ty)| ((*name).to_string(), (*ty).to_string()))
        .collect()
}

/// #15274 review: a core is credited only from terms the owner declares as
/// primitive integers; a constructor, a call, a local, an unknown field or a
/// rebound name refuses.
#[test]
fn an_offset_core_needs_declared_primitive_integer_terms() {
    let params = params(&[
        ("n", "u32"),
        ("name", "&str"),
        ("rows", "&[Row]"),
        ("queue", "&mut std::collections::VecDeque<u8>"),
        ("score", "Score"),
        ("named", "&'a String"),
    ]);
    let fields = params_fields();
    let body = "{\n    if n > 3 {\n        return Err(E::V(n + 1));\n    }\n    Ok(n)\n}";
    let unbound = |_: &str| true;
    let reads = |core: &str| {
        core_is_integer(
            core,
            &params,
            Some(&fields),
            body,
            &unbound,
            &BTreeSet::new(),
        )
    };
    for core in [
        "n",
        "7",
        "n * 2",
        "(n % 3)",
        "-n",
        "self.items.len()",
        "self.items.len() * 2",
        "name.len()",
        "rows.len()",
        "queue.len()",
        "named.len()",
    ] {
        assert!(reads(core), "{core}");
    }
    for core in [
        "Score(self.items.len())",
        "score",
        "score.len()",
        "value()",
        "self.total",
        "self.items.len().min(3)",
        "m",
        "n << 1",
        "self.items.iter().count()",
        "",
    ] {
        assert!(!reads(core), "{core}");
    }
    // A rebound collection name or a rebinding of the parameter refuses.
    assert!(!core_is_integer(
        "self.items.len()",
        &params,
        Some(&fields),
        body,
        &|name| name != "Vec",
        &BTreeSet::new()
    ));
    for rebinding in [
        "{\n    let n = Score(n);\n    Err(E::V(n + 1))\n}",
        "{\n    match x {\n        Some(n) => Err(E::V(n + 1)),\n        None => Ok(0),\n    }\n}",
        "{\n    for n in rows {\n        return Err(E::V(n + 1));\n    }\n    Ok(0)\n}",
        "{\n    let f = |n: Score| n;\n    Err(E::V(n + 1))\n}",
    ] {
        assert!(
            !core_is_integer("n", &params, None, rebinding, &unbound, &BTreeSet::new()),
            "{rebinding}"
        );
    }
    // A logical `||` is not a closure.
    assert!(core_is_integer(
        "n",
        &params,
        None,
        "{\n    if n > 3 || n == 0 {\n        return Err(E::V(n + 1));\n    }\n    Ok(n)\n}",
        &unbound,
        &BTreeSet::new(),
    ));
}

fn params_fields() -> BTreeMap<String, String> {
    params(&[("items", "Vec<u32>"), ("total", "Score")])
}

/// The signature reader keeps parameter types and the receiver, and stops the
/// body at the signature's own `{`.
#[test]
fn the_signature_reads_parameters_and_the_receiver() {
    let signature = Signature::read(
        "pub fn add(&mut self, mut n: u32, rows: &[Vec<u8>], (a, b): (u8, u8)) -> Result<(), E> {\n    Ok(())\n}",
        "add",
    );
    assert!(signature.is_some(), "the signature must read");
    let Some(signature) = signature else {
        return;
    };
    assert!(signature.has_self);
    assert_eq!(signature.params.get("n").map(String::as_str), Some("u32"));
    assert_eq!(
        signature.params.get("rows").map(String::as_str),
        Some("&[Vec<u8>]")
    );
    assert!(!signature.params.contains_key("a"));
    assert!(signature.body.starts_with('{'));
}

/// #17209 review: a primitive integer or collection name that the owner's
/// scope rebinds, such as a generic parameter named `u32` or `Vec`, refuses
/// the term it types.
#[test]
fn a_rebound_integer_or_collection_name_refuses_its_term() {
    let params = params(&[("n", "u32"), ("rows", "&Vec")]);
    let body = "{\n    Ok(())\n}";
    let generic = |name: &str| name != "u32" && name != "Vec";
    assert!(!core_is_integer(
        "n",
        &params,
        None,
        body,
        &generic,
        &BTreeSet::new()
    ));
    assert!(!core_is_integer(
        "rows.len()",
        &params,
        None,
        body,
        &generic,
        &BTreeSet::new(),
    ));
    let free = |_: &str| true;
    assert!(core_is_integer(
        "n",
        &params,
        None,
        body,
        &free,
        &BTreeSet::new()
    ));
    assert!(core_is_integer(
        "rows.len()",
        &params,
        None,
        body,
        &free,
        &BTreeSet::new()
    ));
}

/// #17227 review: an index bound once by `for (idx, item) in ...enumerate()`
/// is a `usize`, so `idx + 1` is integer arithmetic. A second binding of the
/// name, a `mut` or `ref` binder, an iterator other than `enumerate()` or a
/// macro that spells the name refuses.
#[test]
fn an_enumerate_index_is_an_integer_term() {
    let reads = |definition: &str| enumerate_indices(definition).contains("idx");
    assert!(reads(
        "fn f(text: &str) -> Result<(), E> {\n    for (idx, raw) in text.lines().enumerate() {\n        if raw.is_empty() {\n            return Err(E::V { line: idx + 1 });\n        }\n        let _ = [1].iter().any(|seen| *seen == 1);\n    }\n    Ok(())\n}"
    ));
    for definition in [
        "fn f(idx: Score, text: &str) {\n    for (idx, raw) in text.lines().enumerate() {}\n}",
        "fn f(text: &str) {\n    for (idx, raw) in text.lines().enumerate() {\n        let idx = Score(idx);\n    }\n}",
        "fn f(text: &str) {\n    for (mut idx, raw) in text.lines().enumerate() {}\n}",
        "fn f(text: &str) {\n    for (raw, idx) in pairs(text) {}\n}",
        "fn f(text: &str) {\n    for (idx, raw) in text.lines().zip(scores()) {}\n}",
        "fn f(text: &str) {\n    for (idx, raw) in text.lines().enumerate() {\n        rebind!(idx);\n    }\n}",
        "fn f(text: &str) {\n    for (idx, raw) in text.lines().enumerate() {}\n    for (idx, raw) in text.lines().enumerate() {}\n}",
        "fn f(text: &str) {\n    let check = |idx: Score| idx;\n    for (idx, raw) in text.lines().enumerate() {}\n}",
        // 7471503529: a receiver that is not a std iterator source may be a
        // workspace type whose own `enumerate` yields a capping `Score`.
        "fn f(xs: &Coll) {\n    for (idx, v) in xs.enumerate() {}\n}",
        "fn f(xs: &[u8]) {\n    for (idx, v) in xs.iter().map(step).enumerate() {}\n}",
        // 4820835895: a block item after the loop is another `idx`.
        "fn f(text: &str) {\n    for (idx, raw) in text.lines().enumerate() {}\n    {\n        const idx: Score = Score(5);\n    }\n}",
        "fn f(text: &str) {\n    for (idx, raw) in text.lines().enumerate() {}\n    {\n        static idx: Score = Score(5);\n    }\n}",
        "fn f(text: &str) {\n    for (idx, raw) in text.lines().enumerate() {}\n    {\n        use crate::scores::idx;\n    }\n}",
    ] {
        assert!(!reads(definition), "{definition}");
    }
    assert!(reads(
        "fn f(xs: &[usize]) {\n    for (idx, v) in xs.iter().enumerate() {}\n}"
    ));
    let indices: BTreeSet<String> = ["idx".to_string()].into_iter().collect();
    let params = params(&[]);
    assert!(core_is_integer(
        "idx + 1",
        &params,
        None,
        "{}",
        &|_| true,
        &indices
    ));
    assert!(!core_is_integer(
        "raw + 1",
        &params,
        None,
        "{}",
        &|_| true,
        &indices
    ));
}

#[test]
fn any_workspace_enumerate_outside_a_method_call_is_found() {
    for source in [
        "impl Coll {\n    pub fn enumerate(&self) -> It { todo() }\n}",
        "trait Indexed { fn enumerate(self) -> It; }",
        // 7472701422: a raw identifier and a macro argument both declare it.
        "impl It {\n    pub fn r#enumerate(self) -> Pairs { todo() }\n}",
        "macro_rules! en { ($n:ident) => { impl It { pub fn $n(self) -> Pairs { todo() } } } }\nen!(enumerate);",
        "fn f(xs: It) { for (i, v) in Iterator::enumerate(xs) {} }",
    ] {
        assert!(
            source_names_outside_method_calls(source, "enumerate"),
            "{source}"
        );
    }
    for source in [
        "fn parse(text: &str) { for (i, l) in text.lines().enumerate() {} }",
        "fn parse(text: &str) { for (i, l) in text.lines()\n    .enumerate ()\n {} }",
        "// fn enumerate(self)\nfn other() {}",
        "fn other() -> &'static str { \"fn enumerate\" }",
    ] {
        assert!(
            !source_names_outside_method_calls(source, "enumerate"),
            "{source}"
        );
    }
}
