use super::RUNS_LAST_ARGUMENT;
use crate::analysis::extract::calls::extract_call_facts;

/// `(line, name, text)` of every fact that this module added.
fn passed(body: &str) -> Vec<(usize, String, String)> {
    extract_call_facts(body, 1)
        .into_iter()
        .filter(|call| call.text.ends_with("(_)"))
        .map(|call| (call.line, call.name.clone(), call.text.to_string()))
        .collect()
}

#[test]
fn a_function_handed_to_a_method_that_runs_it_is_called_there() {
    for (expression, path) in [
        ("v.iter().map(price).sum()", "price"),
        ("v.first().map( price )", "price"),
        ("v.sort_by(by_len)", "by_len"),
        ("r.map_err(Self::wrap)", "Self::wrap"),
        ("v.iter().fold(0, pricing::add)", "pricing::add"),
        ("v.iter().map(f(1, 2)).filter(keep)", "keep"),
        ("o.map_or(0, größe)", "größe"),
        ("v.iter()\n .map(price)\n .sum()", "price"),
    ] {
        let body = format!("fn total(v: &[u32]) -> u32 {{ {expression} }}");
        let line = if expression.contains('\n') { 2 } else { 1 };
        let name = path.rsplit("::").next().unwrap_or(path);
        assert_eq!(
            passed(&body),
            [(line, name.to_string(), format!("{path}(_)"))],
            "{expression}"
        );
    }
    let both = passed("fn t(o: Option<u32>) -> u32 { o.map_or_else(missing, price) }");
    let names: Vec<_> = both.iter().map(|call| call.1.as_str()).collect();
    assert_eq!(names, ["missing", "price"]);
}

#[test]
fn any_other_mention_of_the_name_is_no_call() {
    for body in [
        // Not known to run it.
        "fn t() { registry.register(price); }",
        "fn t() { map(price); }",
        // Not the function.
        "fn t(price: fn(&u32) -> u32) { v.iter().map(price); }",
        "fn t() { let price = |n| n; v.iter().map(price); }",
        "fn t() { v.iter().map(|price| price); }",
        // The value beside the function, and values that are no function.
        "fn t() { v.iter().fold(price, |a, b| a + b); }",
        "fn t() { o.map_or(price, |n| n); }",
        "fn t() { o.map(Some); r.map_err(Error::Io); o.map_or(0, 5); }",
        "fn t() { v.iter().map(&price); v.iter().map(price::<u8>); }",
        // Text, comments and tokens that never run.
        "fn t() { log(\"v.map(price)\"); /* v.map(price) */ }",
        "fn t() { stringify!(v.map(price)); }",
        // Not closed on its line.
        "fn t() { v.iter().map(price",
    ] {
        assert_eq!(passed(body), [], "{body}");
    }
}

#[test]
fn a_fact_that_shows_the_argument_is_kept_instead() {
    let body = "fn t() { let v = [1, 2].iter().map(twice).collect::<Vec<u32>>(); }";
    let calls = extract_call_facts(body, 1);
    let twice: Vec<_> = calls.iter().filter(|call| call.name == "twice").collect();
    assert_eq!(twice.len(), 1);
    assert_eq!(&*twice[0].text, "twice(1)");
}

#[test]
fn the_method_names_are_sorted_for_the_search() {
    assert!(RUNS_LAST_ARGUMENT.is_sorted());
}
