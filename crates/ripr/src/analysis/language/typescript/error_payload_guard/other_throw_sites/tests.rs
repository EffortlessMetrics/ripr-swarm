use super::*;

const OWNER: &str = "function parse (header) {\n  if (header.length === 0) {\n    throw new TypeError('invalid media type')\n  }\n  if (!header.includes('/')) {\n    throw new TypeError('invalid media-type')\n  }\n  return header\n}";

#[test]
fn the_changed_throw_is_left_out_and_the_other_kept() {
    let sites = other_throw_sites(OWNER, "throw new TypeError('invalid media-type')");
    assert_eq!(
        sites,
        Some(vec![
            "throw new TypeError('invalid media type')".to_string()
        ])
    );
}

#[test]
fn a_multi_line_throw_keeps_its_message_argument() {
    let owner = "function f (a) {\n  if (a) throw new TypeError(\n    'bad'\n  );\n  throw new Error('x');\n}";
    let sites = other_throw_sites(owner, "throw new Error('y');");
    let sites = sites.unwrap_or_default();
    assert!(sites.iter().any(|site| site_may_carry(site, "bad")));
    assert!(!sites.iter().any(|site| site_may_carry(site, "y")));
}

#[test]
fn a_second_identical_changed_line_counts_as_another_site() {
    let owner =
        "function f (a) {\n  if (a) {\n    throw new Error('x')\n  }\n  throw new Error('x')\n}";
    let sites = other_throw_sites(owner, "throw new Error('x')").unwrap_or_default();
    assert_eq!(sites.len(), 1);
}

#[test]
fn words_in_strings_and_comments_are_not_sites() {
    let owner = "function f () {\n  // throw new Error('x')\n  const s = 'throw reject'\n  throw new Error('y')\n}";
    assert_eq!(
        other_throw_sites(owner, "throw new Error('y')"),
        Some(Vec::new())
    );
}

#[test]
fn a_reject_call_is_a_site() {
    let owner = "function f () {\n  return new Promise((resolve, reject) => { reject(new Error('x')); throw new Error('y') })\n}";
    let sites = other_throw_sites(owner, "nothing").unwrap_or_default();
    assert!(sites.iter().any(|site| site == "reject(new Error('x'))"));
}

#[test]
fn unreadable_or_built_messages_may_carry_any_message() {
    assert!(site_may_carry("throw err", "x"));
    assert!(site_may_carry("throw new Error(msg)", "x"));
    assert!(site_may_carry("throw new Error(`bad ${a}`)", "bad 1"));
    assert!(site_may_carry("throw new Error('bad ' + a)", "bad 1"));
    assert!(!site_may_carry("throw new Error('bad ' + a)", "worse"));
    assert!(site_may_carry("throw new Error('x')", "x"));
    assert!(!site_may_carry("throw new Error('y')", "x"));
}
