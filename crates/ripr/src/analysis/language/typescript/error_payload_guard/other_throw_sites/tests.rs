use super::other_throw_sites as other_throw_sites_at;
use super::site_may_carry;

fn other_throw_sites(
    owner_source: &str,
    owner_params: &[String],
    changed_line: &str,
) -> Option<Vec<String>> {
    other_throw_sites_at(owner_source, owner_params, changed_line, None, None)
}

fn other_throw_sites_with_line(
    owner_source: &str,
    owner_params: &[String],
    changed_line: &str,
    changed_file_line: usize,
    owner_source_start_line: usize,
) -> Option<Vec<String>> {
    other_throw_sites_at(
        owner_source,
        owner_params,
        changed_line,
        Some(changed_file_line),
        Some(owner_source_start_line),
    )
}

const OWNER: &str = "function parse (header) {\n  if (header.length === 0) {\n    throw new TypeError('invalid media type')\n  }\n  if (!header.includes('/')) {\n    throw new TypeError('invalid media-type')\n  }\n  return header\n}";

const OWNER_HELPER_DUPLICATE: &str = "function parse (header) {\n  if (header.length === 0) {\n    fail('invalid media type')\n  }\n  if (!header.includes('/')) {\n    throw new TypeError('invalid media-type')\n  }\n  return header.toLowerCase()\n}";

#[test]
fn a_helper_call_with_the_pinned_literal_is_another_site() {
    let sites = other_throw_sites(
        OWNER_HELPER_DUPLICATE,
        &[],
        "throw new TypeError('invalid media-type')",
    );
    assert_eq!(sites, Some(vec!["fail('invalid media type')".to_string()]));
    assert!(site_may_carry(
        "fail('invalid media type')",
        "invalid media type"
    ));
    assert!(!site_may_carry(
        "fail('invalid media type')",
        "invalid media-type"
    ));
}

#[test]
fn a_helper_call_with_a_distinct_literal_does_not_carry_the_pin() {
    let owner = "function parse (header) {\n  if (header.length === 0) {\n    fail('empty header')\n  }\n  if (!header.includes('/')) {\n    throw new TypeError('invalid media-type')\n  }\n  return header\n}";
    let sites = other_throw_sites(owner, &[], "throw new TypeError('invalid media-type')")
        .unwrap_or_default();
    assert_eq!(sites, vec!["fail('empty header')".to_string()]);
    assert!(!site_may_carry(&sites[0], "invalid media type"));
}

#[test]
fn a_template_or_unknown_helper_argument_may_carry_the_pin() {
    assert!(site_may_carry(
        "fail(`invalid ${kind}`)",
        "invalid media type"
    ));
    assert!(site_may_carry("fail(kind)", "invalid media type"));
}

#[test]
fn custom_or_factory_throw_sites_fail_closed_under_site_may_carry() {
    for site in [
        "throw new CustomError('other')",
        "throw makeError('other')",
        "reject(new CustomError('other'))",
    ] {
        assert!(site_may_carry(site, "other"), "{site}");
    }
}

#[test]
fn a_zero_argument_helper_call_fails_closed() {
    assert!(site_may_carry("fail()", "invalid media type"));
}

#[test]
fn a_helper_after_a_nested_control_block_in_the_outer_arm_is_still_a_site() {
    let owner = "function parse (header, a, b) {\n  if (a) {\n    if (b) { return header }\n    fail('invalid media type')\n  }\n  throw new TypeError('invalid media-type')\n}";
    let sites = other_throw_sites(owner, &[], "throw new TypeError('invalid media-type')")
        .unwrap_or_default();
    assert!(
        sites
            .iter()
            .any(|site| site == "fail('invalid media type')"),
        "sites: {sites:?}"
    );
}

#[test]
fn a_braceless_else_helper_call_on_the_same_line_is_a_site() {
    let owner = "function parse (header) {\n  if (header.length) {\n    return header\n  } else fail('invalid media type');\n  throw new TypeError('invalid media-type')\n}";
    let sites = other_throw_sites(owner, &[], "throw new TypeError('invalid media-type')")
        .unwrap_or_default();
    assert_eq!(sites, vec!["fail('invalid media type')".to_string()]);
}

#[test]
fn else_if_condition_calls_are_not_misclassified_as_arm_calls() {
    let condition_only = "function f (a) {\n  if (a) throw new TypeError('skip')\n  else if (check('invalid media type')) throw new Error('new')\n}";
    let sites =
        other_throw_sites(condition_only, &[], "throw new Error('new')").unwrap_or_default();
    assert!(
        !sites.iter().any(|site| site.contains("check(")),
        "sites: {sites:?}"
    );
    let with_arm = "function f (a) {\n  if (a) { return a }\n  else fail('invalid media type')\n  throw new Error('new')\n}";
    let sites = other_throw_sites(with_arm, &[], "throw new Error('new')").unwrap_or_default();
    assert_eq!(sites, vec!["fail('invalid media type')".to_string()]);
}

#[test]
fn utf8_before_a_helper_call_keeps_the_site_on_owner_source_bytes() {
    let owner = "function parse (header) {\n  // note 🎬\n  const label = '🎬'\n  if (header.length === 0) {\n    fail('invalid media type')\n  }\n  throw new TypeError('invalid media-type')\n}";
    let sites = other_throw_sites(owner, &[], "throw new TypeError('invalid media-type')");
    assert!(
        sites.as_ref().is_some_and(|sites| {
            sites
                .iter()
                .any(|site| site == "fail('invalid media type')")
        }),
        "sites: {sites:?}"
    );
}

#[test]
fn pure_math_calls_are_not_other_throw_sites() {
    let owner = "function parse (n) {\n  if (n < 0) {\n    Math.floor(n)\n  }\n  throw new TypeError('invalid media-type')\n}";
    let sites = other_throw_sites(owner, &[], "throw new TypeError('invalid media-type')")
        .unwrap_or_default();
    assert!(sites.is_empty());
}

#[test]
fn the_changed_throw_is_left_out_and_the_other_kept() {
    let sites = other_throw_sites(OWNER, &[], "throw new TypeError('invalid media-type')");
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
    let sites = other_throw_sites(owner, &[], "throw new Error('y');");
    let sites = sites.unwrap_or_default();
    assert!(sites.iter().any(|site| site_may_carry(site, "bad")));
    assert!(!sites.iter().any(|site| site_may_carry(site, "y")));
}

#[test]
fn a_second_identical_changed_line_counts_as_another_site() {
    let owner =
        "function f (a) {\n  if (a) {\n    throw new Error('x')\n  }\n  throw new Error('x')\n}";
    let sites = other_throw_sites(owner, &[], "throw new Error('x')").unwrap_or_default();
    assert_eq!(sites.len(), 1);
}

#[test]
fn words_in_strings_and_comments_are_not_sites() {
    let owner = "function f () {\n  // throw new Error('x')\n  const s = 'throw reject'\n  throw new Error('y')\n}";
    assert_eq!(
        other_throw_sites(owner, &[], "throw new Error('y')"),
        Some(Vec::new())
    );
}

#[test]
fn a_reject_call_is_a_site() {
    let owner = "function f () {\n  return new Promise((resolve, reject) => { reject(new Error('x')); throw new Error('y') })\n}";
    let sites = other_throw_sites(owner, &[], "nothing").unwrap_or_default();
    assert!(sites.iter().any(|site| site == "reject(new Error('x'))"));
}

#[test]
fn a_call_argument_before_a_block_on_the_next_line_stays_a_site() {
    // `g(reject)` hands the reference on; the `{` that opens a block
    // statement on the next line does not make `(reject)` a parameter list.
    let owner = "function f (v) {\n  return new Promise((resolve, reject) => {\n    const g = (h: any) => h(new Error(\"one\")); g(reject)\n    { resolve(v); }\n  })\n}";
    let sites = other_throw_sites(owner, &[], "nothing").unwrap_or_default();
    assert_eq!(sites, vec!["reject".to_string()]);
    assert!(sites.iter().all(|site| site_may_carry(site, "one")));
}

#[test]
fn an_executor_parameter_named_reject_is_not_a_site() {
    // #19416: the parameter rejects nothing; only the call below does.
    for head in [
        "new Promise((resolve, reject) => {",
        "new Promise(function (resolve, reject) {",
        "new Promise((resolve: Done, reject: Fail) => {",
        // #22004: the brace can stand on the next line, or behind a type.
        "new Promise(function (resolve, reject)\n  {",
        "new Promise(function run(resolve, reject)\n  {",
        "new Promise(function (resolve, reject): void {",
        "new Promise(function run<T extends () => void>(resolve, reject)\n  {",
    ] {
        let owner = format!(
            "function f (a) {{\n  return {head}\n    if (a) reject(new Error('x'))\n    resolve(a)\n  }})\n}}"
        );
        let sites = other_throw_sites(&owner, &[], "nothing").unwrap_or_default();
        assert!(!sites.is_empty(), "{head}: the call is still a site");
        assert!(
            sites.iter().all(|site| site == "reject(new Error('x'))"),
            "{head}: {sites:?}"
        );
    }
}

#[test]
fn a_reject_reference_handed_on_stays_a_site_that_may_carry_any_message() {
    // `.catch(reject)` forwards an error ripr cannot read, like `throw err`.
    for forward in [
        "run().then(resolve).catch(reject)",
        "run().then(resolve, reject)",
        "stream.on('error', reject)",
        "o. function(reject)",
        "run<T>(reject)",
        "listen((ok, fail = reject) => fail(ok))",
    ] {
        let owner = format!(
            "function f (run, stream) {{\n  return new Promise((resolve, reject) => {{\n    {forward}\n  }})\n}}"
        );
        let sites = other_throw_sites(&owner, &[], "nothing").unwrap_or_default();
        assert_eq!(sites, vec!["reject".to_string()], "{forward}");
        assert!(
            sites.iter().all(|site| site_may_carry(site, "x")),
            "{forward}"
        );
    }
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

#[test]
fn an_unrelated_literal_does_not_rule_out_an_unread_alternative() {
    // Review of #18977: `supplied` may be the pinned message; `'fallback'`
    // says nothing about it.
    for site in [
        "throw new Error(select ? supplied : 'fallback')",
        "throw new Error(supplied || 'fallback')",
        "throw new Error(supplied ?? 'fallback')",
        "throw new Error(format('fallback', supplied))",
        "throw new Error(messages['fallback'])",
        "throw new RangeError(supplied, 'E_FALLBACK')",
        "throw new RangeError(prefix + detail, 'E_FALLBACK')",
        // A user class or factory may build any message from a literal.
        "throw new MediaError('type')",
        "throw new errors.HttpError(400, 'fallback')",
        "throw createError('fallback')",
        "reject(new MediaError('type'))",
        "throw new Error((select ? supplied : 'fall') + 'back')",
        "throw new Error('fallback', { cause: supplied })",
        "throw select ? supplied : 'fallback'",
        "reject(new Error(select ? supplied : 'fallback'))",
        "reject(select ? supplied : new Error('fallback'))",
        "throw wrap(new Error('fallback'))",
    ] {
        assert!(site_may_carry(site, "old"), "{site}");
    }
}

#[test]
fn a_fully_read_distinct_message_is_ruled_out() {
    for site in [
        "throw new Error('fallback')",
        "throw new Error('fallback');",
        "throw new TypeError(\n    'fallback'\n  )",
        "throw Error('fallback')",
        "throw new RangeError(400, 'fallback')",
        "throw new Error('fall' + 'back')",
        "throw new Error('fallback: ' + supplied)",
        "throw new Error(supplied + ' fallback ' + other.detail)",
        "throw 'fallback'",
        "throw 400",
        "reject(new Error('fallback'))",
        "reject('fallback')",
    ] {
        assert!(!site_may_carry(site, "old"), "{site}");
    }
    assert!(site_may_carry("throw new RangeError(400, 'old')", "old"));
    assert!(site_may_carry("throw new Error('o' + 'ld')", "old"));
    assert!(site_may_carry("throw new Error('ol' + suffix)", "old"));
    assert!(site_may_carry("reject('old')", "old"));
    assert!(site_may_carry("throw 400", "400"));
}

#[test]
fn a_number_is_compared_only_when_plain_decimal() {
    // Review of #18977: `new Error(0x10)` has the message "16".
    for (site, message) in [
        ("throw new Error(0x10)", "16"),
        ("throw new Error(1e3)", "1000"),
        ("throw new Error(1_000)", "1000"),
        ("throw new Error(1.0)", "1"),
        ("throw new Error(010)", "8"),
        ("throw 0b11", "3"),
    ] {
        assert!(site_may_carry(site, message), "{site}");
    }
    assert!(site_may_carry("throw new Error(16)", "16"));
    assert!(!site_may_carry("throw new Error(16)", "17"));
    assert!(!site_may_carry("throw new Error(0)", "17"));
}

#[test]
fn a_line_that_continues_the_expression_belongs_to_the_site() {
    // Review of #18977: a line break ends a throw only when the next line
    // cannot continue it.
    let owner = |tail: &str| {
        format!(
            "function f (a, kind, supplied) {{\n  if (a) throw 'invalid '\n    {tail}\n  throw new Error('new')\n}}"
        )
    };
    let sites = |tail: &str| {
        other_throw_sites(&owner(tail), &[], "throw new Error('new')").unwrap_or_default()
    };
    assert_eq!(
        sites("+ kind"),
        vec!["throw 'invalid '\n    + kind".to_string()]
    );
    assert!(
        sites("+ kind")
            .iter()
            .any(|site| site_may_carry(site, "invalid media"))
    );
    assert!(
        sites("&& supplied")
            .iter()
            .any(|site| site_may_carry(site, "old"))
    );
    assert!(
        sites("? supplied : a")
            .iter()
            .any(|site| site_may_carry(site, "old"))
    );
    // A word operator continues the expression too (second reviewer's
    // `node --test` repro): `.. instanceof Error && supplied` throws
    // `supplied`.
    for tail in [
        "instanceof Error && supplied",
        "instanceof Error ? supplied : a",
        "in supplied && supplied",
        "as unknown && supplied",
        "satisfies unknown && supplied",
    ] {
        let wordy = format!(
            "function f (a, supplied) {{\n  if (a) throw new TypeError('empty media type')\n    {tail}\n  throw new Error('new')\n}}"
        );
        let sites = other_throw_sites(&wordy, &[], "throw new Error('new')").unwrap_or_default();
        assert_eq!(sites.len(), 1, "{tail}");
        assert!(sites[0].ends_with(tail), "{tail}");
        assert!(site_may_carry(&sites[0], "invalid media type"), "{tail}");
    }
    // A next statement that merely starts with those letters is no continuation.
    for next in ["instanceofCheck(a)", "index(a)", "assert(a)"] {
        let plain = format!(
            "function f (a) {{\n  if (a) throw new TypeError('empty media type')\n  {next}\n  throw new Error('new')\n}}"
        );
        assert_eq!(
            other_throw_sites(&plain, &[], "throw new Error('new')"),
            Some(vec!["throw new TypeError('empty media type')".to_string()]),
            "{next}"
        );
    }
    // A comment before the joined line must not hide the continuation.
    for tail in ["// note\n    + kind", "/* note */\n    + kind"] {
        let commented = format!(
            "function f (a, kind) {{\n  if (a) throw 'invalid ' {tail}\n  throw new Error('new')\n}}"
        );
        let sites =
            other_throw_sites(&commented, &[], "throw new Error('new')").unwrap_or_default();
        assert_eq!(sites, vec!["throw".to_string()], "{tail}");
        assert!(site_may_carry(&sites[0], "invalid media"), "{tail}");
    }
    // A commented throw with no continuation is still read.
    let plain = "function f (a) {\n  if (a) throw new Error('fallback') // note\n  throw new Error('new')\n}";
    assert!(
        !other_throw_sites(plain, &[], "throw new Error('new')")
            .unwrap_or_default()
            .iter()
            .any(|site| site_may_carry(site, "old"))
    );
    // One line and a semicolon-terminated or plain next statement.
    assert_eq!(sites("log(a)"), vec!["throw 'invalid '".to_string()]);
    assert!(
        !sites("log(a)")
            .iter()
            .any(|site| site_may_carry(site, "old"))
    );
    let one_line = "function f (a, supplied) {\n  if (a) throw new Error('fallback') && supplied;\n  throw new Error('new')\n}";
    assert!(
        other_throw_sites(one_line, &[], "throw new Error('new')")
            .unwrap_or_default()
            .iter()
            .any(|site| site_may_carry(site, "old"))
    );
    let terminated = "function f (a) {\n  if (a) throw new Error('fallback');\n  +a;\n  throw new Error('new')\n}";
    assert_eq!(
        other_throw_sites(terminated, &[], "throw new Error('new')"),
        Some(vec!["throw new Error('fallback')".to_string()])
    );
}

#[test]
fn an_owner_that_rebinds_a_builtin_error_class_is_unread() {
    // Review of #18977: a parameter named `Error` is whatever the caller
    // passes.
    let owner = "function f (Error, a) {\n  if (a) throw new Error('fallback')\n  throw new TypeError('new')\n}";
    let changed = "throw new TypeError('new')";
    assert_eq!(
        other_throw_sites(owner, &["Error".to_string(), "a".to_string()], changed),
        None
    );
    for declaration in [
        "class RangeError extends Base {}",
        "const TypeError = require('./errors').TypeError",
        "function Error (message) { this.message = 'x' + message }",
        "const { Error } = errors",
    ] {
        let owner = format!(
            "function f (a) {{\n  {declaration}\n  if (a) throw new Error('fallback')\n  throw new TypeError('new')\n}}"
        );
        assert_eq!(
            other_throw_sites(&owner, &[], changed),
            None,
            "{declaration}"
        );
    }
    // The global built-in control: a use is not a declaration.
    let control = "function f (a) {\n  if (a instanceof Error) throw new Error('fallback')\n  throw new TypeError('new')\n}";
    assert_eq!(
        other_throw_sites(control, &["a".to_string()], changed),
        Some(vec!["throw new Error('fallback')".to_string()])
    );
}

#[test]
fn a_one_line_exported_owner_skips_the_changed_throw_by_file_line() {
    let owner = "function parse() { throw new Error('new'); }";
    let changed_full = "export function parse() { throw new Error('new'); }";
    assert_eq!(
        other_throw_sites_with_line(owner, &[], changed_full, 1, 1),
        Some(Vec::new())
    );
    for owner in [
        "default function parse() { throw new Error('new'); }",
        "const parse = () => { throw new Error('new'); }",
    ] {
        assert_eq!(
            other_throw_sites_with_line(owner, &[], changed_full, 1, 1),
            Some(Vec::new()),
            "{owner}"
        );
    }
}

#[test]
fn two_throws_on_the_changed_line_fail_closed_when_mapped_by_position() {
    let owner = "function parse(a) { if (a) throw new Error('old'); throw new Error('new'); }";
    let changed_full =
        "export function parse(a) { if (a) throw new Error('old'); throw new Error('new'); }";
    assert_eq!(
        other_throw_sites_with_line(owner, &[], changed_full, 1, 1),
        None
    );
}

#[test]
fn unicode_throw_line_mapping_does_not_panic() {
    let owner = "function parse(supplied) {\n  if (a) throw erreurÉ\n  throw new Error('new')\n}";
    let changed = "export function parse(supplied) { if (a) throw erreurÉ";
    assert!(
        other_throw_sites_with_line(owner, &[], changed, 1, 1).is_some(),
        "expected readable owner line mapping"
    );
}

#[test]
fn a_throw_continuing_past_the_changed_line_fails_closed_by_position() {
    let owner = "function parse(supplied) { throw new Error('new')\n    && supplied; }";
    let changed = "export function parse(supplied) { throw new Error('new')";
    assert_eq!(other_throw_sites_with_line(owner, &[], changed, 1, 1), None);
}

#[test]
fn another_line_still_carries_the_pinned_message() {
    let owner =
        "function parse(a) {\n  if (a) throw new Error('old');\n  throw new Error('new');\n}";
    let changed = "  throw new Error('new');";
    let sites = other_throw_sites_with_line(owner, &[], changed, 3, 1).unwrap_or_default();
    assert_eq!(sites.len(), 1);
    assert!(site_may_carry(&sites[0], "old"));
}

#[test]
fn control_arms_are_read_once_across_all_calls() {
    let body = "{ a(); if (x) { b(); { c(); } } else { d(); } e(); while (y) { g(); } h(); }"
        .chars()
        .collect::<Vec<_>>();
    let mut arms = super::BracedControlArms::new(&body);
    let mut inside = String::new();
    for (at, ch) in body.iter().enumerate() {
        if *ch != '(' || body[at + 1] != ')' {
            continue;
        }
        if arms.enclose(at) {
            inside.push(body[at - 1]);
        }
        assert_eq!(arms.read, at);
    }
    assert_eq!(inside, "bcdg");
}

#[test]
fn a_word_is_matched_only_where_it_starts() {
    let text = "else if (a) iffy".chars().collect::<Vec<_>>();
    assert!(super::word_at(&text, 5, "if"));
    assert!(!super::word_at(&text, 4, "if"));
    assert!(!super::word_at(&text, 12, "if"));
    assert!(!super::word_at(&text, 15, "if"));
}
