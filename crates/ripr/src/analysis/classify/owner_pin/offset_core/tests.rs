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
    let reads = |core: &str| core_is_integer(core, &params, Some(&fields), body, &unbound);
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
        &|name| name != "Vec"
    ));
    for rebinding in [
        "{\n    let n = Score(n);\n    Err(E::V(n + 1))\n}",
        "{\n    match x {\n        Some(n) => Err(E::V(n + 1)),\n        None => Ok(0),\n    }\n}",
        "{\n    for n in rows {\n        return Err(E::V(n + 1));\n    }\n    Ok(0)\n}",
        "{\n    let f = |n: Score| n;\n    Err(E::V(n + 1))\n}",
    ] {
        assert!(
            !core_is_integer("n", &params, None, rebinding, &unbound),
            "{rebinding}"
        );
    }
    // A logical `||` is not a closure.
    assert!(core_is_integer(
        "n",
        &params,
        None,
        "{\n    if n > 3 || n == 0 {\n        return Err(E::V(n + 1));\n    }\n    Ok(n)\n}",
        &unbound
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
    assert!(!core_is_integer("n", &params, None, body, &generic));
    assert!(!core_is_integer(
        "rows.len()",
        &params,
        None,
        body,
        &generic
    ));
    let free = |_: &str| true;
    assert!(core_is_integer("n", &params, None, body, &free));
    assert!(core_is_integer("rows.len()", &params, None, body, &free));
}
