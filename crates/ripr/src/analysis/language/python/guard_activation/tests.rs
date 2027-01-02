#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::owners_tests::extract_owners;
use super::*;

fn quote_owner(source: &str) -> Result<PythonOwner, String> {
    extract_owners(std::path::Path::new("src/subject.py"), source)
        .into_iter()
        .find(|owner| owner.name == "quote")
        .ok_or_else(|| "quote owner must parse".to_string())
}

fn test_row(bindings: &[(&str, &str)]) -> CallRow {
    use super::super::boundary::Binding;
    CallRow {
        expansion: None,
        file: std::path::PathBuf::from("tests/test_subject.py"),
        line: 1,
        text: "quote(..)".to_string(),
        elements: std::collections::BTreeMap::new(),
        dict_keys: std::collections::BTreeMap::new(),
        lengths: Default::default(),
        call_start: None,
        bindings: bindings
            .iter()
            .map(|(parameter, value)| {
                (
                    (*parameter).to_string(),
                    Binding {
                        value: (*value).to_string(),
                        from_default: false,
                    },
                )
            })
            .collect(),
    }
}

#[test]
fn folding_letters_count_in_code_and_not_in_comments_or_strings() {
    for (text, folds) in [
        (
            "def f():\n    return 1  # \u{2192} 5 \u{20ac}, \u{ff4b}\n",
            false,
        ),
        (
            "def f():\n    '''\u{2192} \u{ff4b}'''\n    return '\u{ff4b}'\n",
            false,
        ),
        ("stra\u{df}e = 1\n", false),
        ("\u{ff4b} = 1\n", true),
        ("x = '#'; \u{ff4b} = 1\n", true),
        ("x = f'{\u{ff4b}}'\n", true),
        ("x = f'''{\n\u{ff4b}}'''\n", true),
        ("x = '''a''' ; \u{ff4b} = 1\n", true),
        // The quote inside the field cannot be paired for certain.
        ("x = f'{d['a']}'\n\u{ff4b} = 1\n", true),
    ] {
        assert_eq!(super::folding_code_in(text), folds, "{text}");
    }
}

/// #15292: parameters of a multi-line `def` header (`max_age: int | None =
/// None,`) are not body rebindings, while a real rebinding in the body is.
#[test]
fn multiline_signature_parameters_are_not_rebinding() -> Result<(), String> {
    let header =
        "def quote(\n    self,\n    total: int | None = None,\n    rate: float = 1.0,\n) -> int:\n";
    let clean = format!("{header}    age = self.now() - 1\n    return age > total\n");
    let owner = quote_owner(&clean)?;
    assert!(!name_rebound_in_owner(&clean, &owner, "total"));
    assert!(!name_rebound_in_owner(&clean, &owner, "rate"));
    // The body binding of a local is still read, and so is a body rebinding
    // of a header parameter.
    assert!(name_rebound_in_owner(&clean, &owner, "age"));
    let rebound = format!("{header}    total = total or 0\n    return total > 1\n");
    let owner = quote_owner(&rebound)?;
    assert!(name_rebound_in_owner(&rebound, &owner, "total"));
    // A single-line header with a default keeps reading as before.
    let single = "def quote(total=5):\n    return total > 1\n";
    let owner = quote_owner(single)?;
    assert!(!name_rebound_in_owner(single, &owner, "total"));
    // Brackets, `#` and an escaped quote inside string defaults, a
    // decorator and `async` keep the header end, and a body rebinding
    // after such a header is still read.
    let quoted = "@cached\nasync def quote(\n    sep: str = \"(#\\\"\",\n    total: int = 0,\n) -> dict[str, int]:\n    return total > 1\n";
    let owner = quote_owner(quoted)?;
    assert!(!name_rebound_in_owner(quoted, &owner, "sep"));
    assert!(!name_rebound_in_owner(quoted, &owner, "total"));
    let rebound = format!("{quoted}    total = 1\n");
    let owner = quote_owner(&rebound)?;
    assert!(name_rebound_in_owner(&rebound, &owner, "total"));
    // A header the span search does not recognize never borrows a later
    // nested definition's span: the body rebinding before it is read.
    let tabbed = "def\tquote(total):\n    total = 10\n    def helper(\n        x,\n    ):\n        return x\n    return total > helper(1)\n";
    let owner = quote_owner(tabbed)?;
    assert!(name_rebound_in_owner(tabbed, &owner, "total"));
    // Nor a later sibling definition's span at the owner's indentation.
    let sibling = "def\tquote(total):\n    total = 10\n    return total > 1\n\n\ndef other(\n    x,\n):\n    return x\n";
    let owner = quote_owner(sibling)?;
    assert!(name_rebound_in_owner(sibling, &owner, "total"));
    Ok(())
}

#[test]
fn owner_binding_lines_scan_each_name_once_per_owner_text() -> Result<(), String> {
    let source = "def quote(x, y):\n    if x > 0:\n        x -= 1\n    for y in range(3):\n        pass\n    return x\n\ndef other(x):\n    return x\n";
    let owner = quote_owner(source)?;
    let other = extract_owners(std::path::Path::new("src/subject.py"), source)
        .into_iter()
        .find(|owner| owner.name == "other")
        .ok_or("other owner must parse")?;
    let scans = || OWNER_BINDING_SCANS.with(std::cell::Cell::get);
    let _ = owner_binding_lines("def quote(x):\n    return x\n", &owner, "x");
    let start = scans();
    for _ in 0..8 {
        assert_eq!(
            owner_binding_lines(source, &owner, "x"),
            vec![(2, "x -= 1")]
        );
        assert_eq!(
            owner_binding_lines(source, &owner, "y"),
            vec![(3, "for y in range(3):")]
        );
        assert!(owner_binding_lines(source, &owner, "z").is_empty());
    }
    assert_eq!(scans() - start, 3);

    // Another owner of the same text and an edited text are both read anew.
    assert!(owner_binding_lines(source, &other, "x").is_empty());
    let edited = source.replace("        x -= 1\n", "        pass\n");
    assert!(owner_binding_lines(&edited, &owner, "x").is_empty());
    // Cached byte ranges keep `str::lines` trimming on CRLF text.
    let crlf = source.replace('\n', "\r\n");
    assert_eq!(owner_binding_lines(&crlf, &owner, "x"), vec![(2, "x -= 1")]);
    assert_eq!(scans() - start, 6);
    Ok(())
}

#[test]
fn guarding_conditions_reads_enclosing_if_arm() -> Result<(), String> {
    let source = "def quote(total):\n    if total > 1000:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n";
    let owner = quote_owner(source)?;
    let conditions = guarding_conditions(&owner, source, 3)
        .ok_or_else(|| "guarded line must yield conditions".to_string())?;
    assert_eq!(conditions, vec![(1, "total > 1000".to_string())]);
    Ok(())
}

#[test]
fn guarding_conditions_walks_nested_arms_outermost_first() -> Result<(), String> {
    let source = "def quote(total):\n    if total > 0:\n        if total > 1000:\n            return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n";
    let owner = quote_owner(source)?;
    let conditions = guarding_conditions(&owner, source, 4)
        .ok_or_else(|| "nested guarded line must yield conditions".to_string())?;
    assert_eq!(
        conditions,
        vec![
            (1, "total > 0".to_string()),
            (2, "total > 1000".to_string())
        ]
    );
    Ok(())
}

#[test]
fn guarding_conditions_reads_elif_arm_without_its_chain_head() -> Result<(), String> {
    // The chain head at the same indent is a sibling line for the walk:
    // the elif arm's reach is approximated by its own condition only,
    // which never excludes a row the arm would genuinely take.
    let source = "def quote(total):\n    if total > 1000:\n        return round(total * 1.02, 2)\n    elif total > 0:\n        return round(total * 1.05, 2)\n    return total\n";
    let owner = quote_owner(source)?;
    let conditions = guarding_conditions(&owner, source, 5)
        .ok_or_else(|| "elif arm line must yield conditions".to_string())?;
    assert_eq!(conditions, vec![(3, "total > 0".to_string())]);
    Ok(())
}

#[test]
fn guarding_conditions_fails_open_on_else_and_unguarded_lines() -> Result<(), String> {
    let source = "def quote(total):\n    if total > 1000:\n        return round(total * 1.02, 2)\n    else:\n        return round(total * 1.05, 2)\n";
    let owner = quote_owner(source)?;
    assert!(guarding_conditions(&owner, source, 3).is_some());
    // An `else` arm is taken whenever the chain is reached, so no row can
    // ever be provably excluded.
    assert!(guarding_conditions(&owner, source, 5).is_none());
    let unguarded = "def quote(total):\n    return round(total * 1.05, 2)\n";
    let owner = quote_owner(unguarded)?;
    assert!(guarding_conditions(&owner, unguarded, 2).is_none());
    Ok(())
}

#[test]
fn walk_guards_reads_the_if_elif_chain_of_an_else_arm() -> Result<(), String> {
    let source = "def quote(total):\n    if total > 1000:\n        return 1\n    elif total > 10:\n        return 2\n    else:\n        return 3\n";
    let owner = quote_owner(source)?;
    let walk = walk_guards(&owner, source, 7).ok_or_else(|| "else arm must be read".to_string())?;
    assert!(walk.conditions.is_empty());
    assert_eq!(
        walk.else_chains,
        vec![
            (1, "total > 1000".to_string()),
            (3, "total > 10".to_string())
        ]
    );
    Ok(())
}

#[test]
fn walk_guards_never_bridges_unrelated_headers_into_a_chain() -> Result<(), String> {
    // The shapes below are not valid Python, so the chain reader is driven
    // directly with a parsed dummy owner instead of through the AST.
    let owner = quote_owner("def quote(total):\n    return total\n")?;
    let chain = |source: &str, else_index: usize| {
        let lines = super::super::line_index::line_index(source);
        else_chain_conditions(&lines, else_index, owner.start_line)
    };
    // Blank lines and comments between arms belong to the chain.
    let chained = "def quote(total):\n    if total > 1:\n        return 1\n\n    # note\n    elif total > 0:\n        return 2\n    else:\n        return 3\n";
    assert_eq!(
        chain(chained, 7).map(|c| c.into_iter().map(|(_, t)| t).collect::<Vec<_>>()),
        Some(vec!["total > 0".to_string(), "total > 1".to_string()])
    );
    // An unrelated same-indent statement between the head and the `else`.
    let statement = "def quote(total):\n    if total > 1:\n        return 1\n    total = 2\n    else:\n        return 3\n";
    assert_eq!(chain(statement, 4), None);
    // Header text that only appears in a comment is not a header.
    let comment = "def quote(total):\n    # if total > 1:\n    else:\n        return 3\n";
    assert_eq!(chain(comment, 2), None);
    // A header with no indented body is not a block opener.
    let no_body = "def quote(total):\n    if total > 1:\n    elif total > 0:\n        return 2\n    else:\n        return 3\n";
    assert_eq!(chain(no_body, 4), None);
    Ok(())
}

#[test]
fn conditional_expressions_are_not_a_single_comparison() {
    assert!(has_boolean_operator("x > 1 if flag else 0"));
    assert!(has_boolean_operator("(x > 1) if flag else (x > 2)"));
    assert!(has_boolean_operator("x > 1 or flag"));
    assert!(!has_boolean_operator("total > 1000 and kind == 'else if'"));
    assert!(!has_boolean_operator("elsewhere > 1 and iffy < 2"));
}

#[test]
fn walk_guards_fails_open_on_loop_else() -> Result<(), String> {
    let source = "def quote(xs):\n    for x in xs:\n        if x > 1000:\n            return 1\n    else:\n        return 3\n";
    let owner = quote_owner(source)?;
    assert!(walk_guards(&owner, source, 6).is_none());
    Ok(())
}

#[test]
fn compare_literal_values_uses_python_scalar_semantics() {
    assert_eq!(compare_literal_values("100", "==", "100.0"), Some(true));
    assert_eq!(compare_literal_values("100", ">", "1000"), Some(false));
    assert_eq!(compare_literal_values("2000", ">", "1000"), Some(true));
    assert_eq!(compare_literal_values("1", "<=", "1.0"), Some(true));
    assert_eq!(compare_literal_values("\"a\"", "==", "\"a\""), Some(true));
    assert_eq!(compare_literal_values("1", "!=", "2"), Some(true));
    // A number against a string is unreadable, which fails open.
    assert_eq!(compare_literal_values("100", ">", "\"a\""), None);
    assert_eq!(compare_literal_values("\"a\"", "<", "\"b\""), None);
}

/// #13769: Python orders an int against a float exactly. Beyond 2**53 the
/// integer has no exact f64, so the rounded comparison is refused.
#[test]
fn compare_literal_values_refuses_an_inexact_integer_against_a_float() {
    for op in ["<", "<=", ">", ">="] {
        assert_eq!(
            compare_literal_values("9007199254740993", op, "9007199254740992.0"),
            None,
            "{op}"
        );
        assert_eq!(
            compare_literal_values("9007199254740992.0", op, "9007199254740993"),
            None,
            "{op}"
        );
        assert_eq!(
            compare_literal_values("-9007199254740993", op, "-9007199254740992.0"),
            None,
            "{op}"
        );
    }
    // 2**53 itself and every smaller integer is an exact f64.
    assert_eq!(
        compare_literal_values("9007199254740992", ">=", "9007199254740992.0"),
        Some(true)
    );
    assert_eq!(
        compare_literal_values("9007199254740992", ">", "4503599627370496.5"),
        Some(true)
    );
    assert_eq!(
        compare_literal_values("-9007199254740992", "<", "0.5"),
        Some(true)
    );
    assert_eq!(compare_literal_values("3", ">", "2.5"), Some(true));
    assert_eq!(compare_literal_values("2.5", ">", "3"), Some(false));
    assert_eq!(
        compare_literal_values("3", "<", "9007199254740993.0"),
        Some(true)
    );
    // Two integers keep the exact integer path, two floats the f64 path.
    assert_eq!(
        compare_literal_values("9007199254740993", ">", "9007199254740992"),
        Some(true)
    );
    assert_eq!(
        compare_literal_values("9007199254740993.0", ">", "9007199254740992.0"),
        Some(false)
    );
}

/// #19502: a `with` item that is not the last, a parenthesized `with` item,
/// a `case` capture and an `async for` target bind the parameter before the
/// guard; the assignment reading misses each, and the guard then trusted the
/// call-site value.
#[test]
fn rebound_scan_reads_header_targets_as_rebindings() -> Result<(), String> {
    let guard = "    if x > 3:\n        return 1\n    return 0\n";
    for header in [
        "    with first() as x, second():\n        pass\n",
        "    with (\n        first() as x,\n        second(),\n    ):\n        pass\n",
        "    match (\"text\",):\n        case (x,):\n            pass\n",
        "    match [1, 2]:\n        case [_, *x]:\n            pass\n",
        "    match {\"k\": 1}:\n        case {\"k\": x}:\n            pass\n",
        "    match 1:\n        case int() as x if x > 0:\n            pass\n",
        "    async for x in rows():\n        pass\n",
        "    async for _, x in rows():\n        pass\n",
        "    for (\n        x,\n    ) in rows():\n        pass\n",
        "    async for (\n        x,\n    ) in rows():\n        pass\n",
        // Bracketed `as` targets and function-local imports.
        "    with pair() as (x, other):\n        pass\n",
        "    with pair() as (other, x):\n        pass\n",
        "    with one() as [x]:\n        pass\n",
        "    with (first() as (x, other), second()):\n        pass\n",
        "    from os import sep as x\n",
        "    from text import x\n",
        "    import x\n",
        // Review on #19574: unspaced and nested spellings, one-line suites.
        "    match [5]:\n        case[x]:\n            pass\n",
        "    match {\"k\": 5}:\n        case{\"k\": x}:\n            pass\n",
        "    with one() as[x]:\n        pass\n",
        "    with pair() as  (x, other):\n        pass\n",
        "    with pair() as ((first, second), x):\n        pass\n",
        "    if True: from text import x\n",
    ] {
        let source = format!("def kind(x):\n{header}{guard}");
        let guard_line = source
            .lines()
            .position(|line| line.trim_start().starts_with("if x > 3"))
            .ok_or("fixture has a guard")?;
        assert!(
            parameter_rebound_before(&source, 1, guard_line, "x"),
            "{header}"
        );
        // The gate's own reading: the row's `5` no longer excludes the arm.
        let row = test_row(&[("x", "5")]);
        assert_eq!(
            condition_holds("x > 3", guard_line, &row, &[], &source, 1),
            None,
            "{header}"
        );
    }
    // Headers that bind another name, or only read this one, bind nothing.
    for header in [
        "    with first() as y, second(x):\n        pass\n",
        "    with first(x) as taxes:\n        pass\n",
        "    match 1:\n        case y.x:\n            pass\n",
        "    async for y in rows(x):\n        pass\n",
        "    has = x\n",
        "    with pair() as (y, other), second(x):\n        pass\n",
        "    from text import y\n",
        "    import y.x\n",
        "    with pair() as ((first, second), y), other(x):\n        pass\n",
        "    if True: from text import y\n",
        "    casex = x\n",
    ] {
        let source = format!("def kind(x):\n{header}{guard}");
        let guard_line = source
            .lines()
            .position(|line| line.trim_start().starts_with("if x > 3"))
            .ok_or("fixture has a guard")?;
        assert!(
            !parameter_rebound_before(&source, 1, guard_line, "x"),
            "{header}"
        );
        let row = test_row(&[("x", "5")]);
        assert_eq!(
            condition_holds("x > 3", guard_line, &row, &[], &source, 1),
            Some(true),
            "{header}"
        );
    }
    Ok(())
}

/// #13769: an NFKC spelling binds the parameter without containing its text,
/// so the refusing scans read a non-ASCII character in code as a rebinding;
/// the same letters in a string, docstring or comment are not code.
#[test]
fn rebound_scan_reads_a_non_ascii_identifier_as_a_rebinding() -> Result<(), String> {
    let nfkc = "def quote(kind, x):\n    \u{1d4f4}\u{1d4f2}\u{1d4f7}\u{1d4ed} = \"error\"\n    if kind == \"error\":\n        return x + 1\n    return x\n";
    assert!(parameter_rebound_before(nfkc, 1, 2, "kind"));
    assert!(parameter_rebound_before(nfkc, 1, 2, "x"));
    let owner = quote_owner(nfkc)?;
    assert!(name_may_be_rebound_in_owner(nfkc, &owner, "kind"));
    // The gate's own reading: the row's `"ok"` no longer excludes the arm.
    let row = test_row(&[("kind", "\"ok\"")]);
    assert_eq!(
        condition_holds("kind == \"error\"", 2, &row, &[], nfkc, 1),
        None
    );
    let plain = "def quote(kind, x):\n    y = \"error\"\n    if kind == \"error\":\n        return x + 1\n    return x\n";
    assert_eq!(
        condition_holds("kind == \"error\"", 2, &row, &[], plain, 1),
        Some(false)
    );

    for hidden in [
        "def quote(kind, x):\n    \"\"\"R\u{e9}sum\u{e9} of the quote.\"\"\"\n    if kind == \"error\":\n        return x + 1\n    return x\n",
        "def quote(kind, x):\n    \"\"\"\n    \u{1d4f4}\u{1d4f2}\u{1d4f7}\u{1d4ed} = 1\n    \"\"\"\n    if kind == \"error\":\n        return x + 1\n    return x\n",
        "def quote(kind, x):\n    label = \"caf\u{e9}\"  # \u{1d4f4} = 1\n    if kind == \"error\":\n        return x + 1\n    return x\n",
    ] {
        let guard_line = hidden
            .lines()
            .position(|line| line.trim_start().starts_with("if "))
            .ok_or("fixture has a guard")?;
        assert!(
            !parameter_rebound_before(hidden, 1, guard_line, "kind"),
            "{hidden}"
        );
        let owner = quote_owner(hidden)?;
        assert!(
            !name_may_be_rebound_in_owner(hidden, &owner, "kind"),
            "{hidden}"
        );
    }
    // A fullwidth low line folds to `_`: `max\u{ff3f}age` binds `max_age`.
    let low_line = "def quote(max_age, x):\n    max\u{ff3f}age = 5\n    if max_age > 3:\n        return x + 1\n    return x\n";
    assert!(parameter_rebound_before(low_line, 1, 2, "max_age"));
    // A non-ASCII line after the guard is outside the linear scan, while an
    // ASCII line before the guard is scanned and binds nothing. The whole-owner
    // reading still sees it.
    let later = "def quote(kind, x):\n    y = x\n    if kind == \"error\":\n        return y + 1\n    caf\u{1d4ee} = x\n    return caf\u{1d4ee}\n";
    assert!(!parameter_rebound_before(later, 1, 2, "kind"));
    let owner = quote_owner(later)?;
    assert!(name_may_be_rebound_in_owner(later, &owner, "kind"));
    // Inside a loop the scan covers the whole owner, so the later line counts.
    let looped = "def quote(kind, x):\n    for y in range(x):\n        if kind == \"error\":\n            return y + 1\n        caf\u{1d4ee} = y\n    return 0\n";
    assert!(parameter_rebound_before(looped, 1, 2, "kind"));
    // Non-ASCII code in another function of the module is outside the range.
    let sibling = "def other(x):\n    caf\u{1d4ee} = x\n    return caf\u{1d4ee}\n\ndef quote(kind, x):\n    if kind == \"error\":\n        return x + 1\n    return x\n";
    assert!(!parameter_rebound_before(sibling, 5, 5, "kind"));
    let owner = quote_owner(sibling)?;
    assert!(!name_may_be_rebound_in_owner(sibling, &owner, "kind"));
    Ok(())
}

/// #13769 review: the exact binding lines carry no invented binding. Their
/// readers report a gap on a rebinding they do not model (the membership
/// rule, the boundary rule's unread input), so an owner that only names a
/// non-ASCII local must read as never rebinding its parameter there.
#[test]
fn exact_binding_lines_do_not_take_a_non_ascii_local_for_a_rebinding() -> Result<(), String> {
    let source = "def quote(kind, x):\n    gr\u{f6}\u{df}e = x * 2\n    if kind in (\"error\", \"fatal\"):\n        return gr\u{f6}\u{df}e + 1\n    return x\n";
    let owner = quote_owner(source)?;
    assert!(owner_binding_lines(source, &owner, "kind").is_empty());
    assert!(!name_rebound_in_owner(source, &owner, "kind"));
    // Neither do the refusing scans: `größe` has one spelling, so it cannot
    // name `kind` (#21281).
    assert!(!parameter_rebound_before(source, 1, 2, "kind"));
    assert!(!name_may_be_rebound_in_owner(source, &owner, "kind"));
    // A separate accent is a second spelling, and they still refuse on it.
    let accent = source.replace("gr\u{f6}", "gro\u{308}");
    let owner = quote_owner(&accent)?;
    assert!(parameter_rebound_before(&accent, 1, 2, "kind"));
    assert!(name_may_be_rebound_in_owner(&accent, &owner, "kind"));
    Ok(())
}

/// #13769 review: when the string reader cannot follow the text to its end,
/// a non-ASCII character it took for string text counts as code. A missed
/// rebinding here is the wrong gap the scan exists to refuse.
#[test]
fn rebound_scan_counts_non_ascii_text_the_string_reader_cannot_follow() {
    // Same-quote nesting in an f-string field (valid from Python 3.12).
    let nested = "def quote(kind, x):\n    label = f\"{x[\"a\"]}\"\n    \u{1d4f4}\u{1d4f2}\u{1d4f7}\u{1d4ed} = \"error\"\n    if kind == \"error\":\n        return x[\"a\"] + 1\n    return 0\n";
    assert!(parameter_rebound_before(nested, 1, 3, "kind"));
    // A field of a triple-quoted f-string that holds an f-string of its own.
    let triple = "def quote(kind, x):\n    label = f\"\"\"{f'{x}'}\"\"\"\n    \u{1d4f4}\u{1d4f2}\u{1d4f7}\u{1d4ed} = \"error\"\n    if kind == \"error\":\n        return 1\n    return 0\n";
    assert!(parameter_rebound_before(triple, 1, 3, "kind"));
}

#[test]
fn compare_literal_values_fails_open_on_undecoded_literals() {
    // Hex / escaped text compares on its source, not its value (#9919).
    assert_eq!(compare_literal_values("0x10", "==", "16"), None);
    assert_eq!(compare_literal_values("16", "!=", "0x10"), None);
    assert_eq!(compare_literal_values("0x10", "==", "0x10"), None);
    assert_eq!(compare_literal_values("1e3", "==", "1000"), None);
    assert_eq!(compare_literal_values("\"\\x41\"", "==", "\"A\""), None);
    assert_eq!(compare_literal_values("\"A\"", "!=", "'\\x41'"), None);
    // Prefixed strings are not plain strings.
    for prefixed in ["r\"A\"", "b\"A\"", "f\"A\""] {
        assert_eq!(compare_literal_values(prefixed, "==", "\"A\""), None);
    }
    assert_eq!(compare_literal_values("1000", "==", "1000.0"), Some(true));
    // Plain decimals and plain strings still evaluate.
    assert_eq!(compare_literal_values("16", "==", "16.0"), Some(true));
    assert_eq!(compare_literal_values("\"A\"", "==", "'A'"), Some(true));
    assert_eq!(compare_literal_values("\"A\"", "==", "\"B\""), Some(false));
    assert_eq!(compare_literal_values("None", "!=", "0"), Some(true));
    assert_eq!(compare_literal_values("0", "!=", "None"), Some(true));
    assert_eq!(compare_literal_values("None", "==", "0"), Some(false));
    assert_eq!(compare_literal_values("None", "==", "None"), Some(true));
    // Ordering still refuses to compare across kinds.
    assert_eq!(compare_literal_values("None", "<", "0"), None);
    // The shared boundary equality keeps the pair unknown.
    assert_eq!(literals_equal("None", "0"), None);
}

#[test]
fn walks_fail_open_on_a_header_that_opens_a_multiline_string() -> Result<(), String> {
    let owner = quote_owner("def quote(total):\n    return total\n")?;
    // for/else after an `if`: the `for` header line is masked string text.
    let source = "def quote(total):\n    if total > 1:\n        y = 1\n    for s in (\"\"\"\na\"\"\", \"b\"):\n        pass\n    else:\n        return 3\n";
    let lines = super::super::line_index::line_index(source);
    assert_eq!(else_chain_conditions(&lines, 6, owner.start_line), None);
    // Line 8 is the `return 3` inside the loop's `else`; line 7 is the
    // `else:` itself.
    assert!(walk_guards(&owner, source, 8).is_none());
    // Control: a plain `if`/`else` chain is still read.
    let plain =
        "def quote(total):\n    if total > 1:\n        return 1\n    else:\n        return 3\n";
    let lines = super::super::line_index::line_index(plain);
    assert!(else_chain_conditions(&lines, 3, owner.start_line).is_some());
    // A loop body under a string-opening header is not under the `if`.
    let body = "def quote(total):\n    if total > 1:\n        return 1\n    for s in (\"\"\"\na\"\"\", \"b\"):\n        return 2\n";
    assert!(walk_guards(&owner, body, 6).is_none());
    // Every block keyword that can open a string on its header fails open.
    for header in [
        "while x and ",
        "if x == ",
        "elif x == ",
        "async for s in ",
        "async with ",
        "match ",
        "case ",
    ] {
        let source = format!(
            "def quote(total):\n    if total > 1:\n        return 1\n    {header}(\"\"\"\na\"\"\"):\n        return 2\n"
        );
        assert!(walk_guards(&owner, &source, 6).is_none(), "{header}");
    }
    // Control: a docstring continuation line that merely starts with a
    // block keyword begins inside the string and does not fail open.
    let docstring = "def quote(total):\n    if total > 1:\n        \"\"\"\n    for each item\n        \"\"\"\n        return 1\n";
    let walk = walk_guards(&owner, docstring, 6)
        .ok_or_else(|| "docstring text must not fail the walk open".to_string())?;
    assert_eq!(walk.conditions, vec![(1, "total > 1".to_string())]);
    Ok(())
}

#[test]
fn compare_literal_values_equates_bool_like_python() {
    // Python compares `True == 1` and `False == 0`; boundary and guard
    // paths share [`literals_equal`] for that semantics.
    assert_eq!(compare_literal_values("True", "==", "1"), Some(true));
    assert_eq!(compare_literal_values("1", "==", "True"), Some(true));
    assert_eq!(compare_literal_values("False", "==", "0"), Some(true));
    assert_eq!(compare_literal_values("2", "==", "True"), Some(false));
    assert_eq!(compare_literal_values("True", "!=", "1"), Some(false));
    assert_eq!(compare_literal_values("True", "==", "False"), Some(false));
}

#[test]
fn keyword_outside_quotes_respects_word_boundaries() {
    assert!(keyword_outside_quotes("total > 1000 or force", "or"));
    assert!(keyword_outside_quotes("not total > 1000", "not"));
    assert!(!keyword_outside_quotes("notary > 100", "not"));
    assert!(!keyword_outside_quotes("total > \"or\"", "or"));
    assert!(!keyword_outside_quotes("force_flag > 0", "or"));
}

#[test]
fn condition_holds_fails_open_on_or_guard() {
    // `total > 1000 or force` is entered through `force` alone; reading
    // only the comparison would exclude a row that entered the arm.
    let source = "def quote(total, force):\n    if total > 1000 or force:\n        return 42\n";
    let row = test_row(&[("total", "100.0"), ("force", "True")]);
    assert_eq!(
        condition_holds("total > 1000 or force", 1, &row, &[], source, 0),
        None
    );
}

#[test]
fn condition_holds_fails_open_on_not_guard() {
    // `not total > 1000` reverses the comparison; a row the comparison
    // fails enters the arm, so the raw comparison must not exclude it.
    let source = "def quote(total):\n    if not total > 1000:\n        return 42\n";
    let row = test_row(&[("total", "2000.0")]);
    assert_ne!(
        condition_holds("not total > 1000", 1, &row, &[], source, 0),
        Some(false)
    );
}

#[test]
fn condition_holds_still_excludes_simple_false_comparison() {
    let source = "def quote(total):\n    if total > 1000:\n        return 42\n";
    let row = test_row(&[("total", "100.0")]);
    assert_eq!(
        condition_holds("total > 1000", 1, &row, &[], source, 0),
        Some(false)
    );
}

#[test]
fn eval_comparison_fails_open_on_rebound_parameter() {
    // `total = 2000` between the header and the guard means the guard
    // reads 2000 regardless of the call binding, so the binding cannot
    // exclude the row.
    let source = "def quote(total):\n    total = 2000\n    if total > 1000:\n        return 42\n";
    let row = test_row(&[("total", "100.0")]);
    assert_eq!(
        eval_comparison("total > 1000", 2, &row, &[], source, 0),
        None
    );
    // Without the rebinding the same binding honestly excludes the row.
    let plain = "def quote(total):\n    if total > 1000:\n        return 42\n";
    assert_eq!(
        eval_comparison("total > 1000", 1, &row, &[], plain, 0),
        Some(false)
    );
}

#[test]
fn condition_holds_fails_open_on_or_after_a_false_conjunct() {
    // #7874: `total > 1000 and ready or force` parses as
    // `(total > 1000 and ready) or force`. The whole-condition boolean
    // check must run before any conjunct is evaluated, so the first
    // conjunct returning false cannot exclude a row that enters through
    // `force`.
    let source = "def quote(total, force, ready):\n    if total > 1000 and ready or force:\n        return 42\n";
    let row = test_row(&[("total", "100.0"), ("force", "True"), ("ready", "False")]);
    assert_eq!(
        condition_holds("total > 1000 and ready or force", 1, &row, &[], source, 0),
        None
    );
}

#[test]
fn condition_holds_fails_open_on_leading_or_operand_order() {
    // The reversed operand order names `force` first; it is the same
    // whole-condition `or` and must fail open the same way (#7874).
    let source = "def quote(total, force, ready):\n    if force or total > 1000 and ready:\n        return 42\n";
    let row = test_row(&[("total", "100.0"), ("force", "True"), ("ready", "False")]);
    assert_eq!(
        condition_holds("force or total > 1000 and ready", 1, &row, &[], source, 0),
        None
    );
}

#[test]
fn condition_holds_reads_a_false_conjunct_past_an_unreadable_one() {
    // #11889: `A and B` is false whenever either side is, so an unreadable
    // conjunct hides neither a false one before it nor after it; a true
    // comparison beside an unreadable one stays undecided.
    let source = "def quote(total, force):\n    if force and total > 1000:\n        return 42\n";
    let small = test_row(&[("total", "5")]);
    let large = test_row(&[("total", "2000")]);
    for condition in ["force and total > 1000", "total > 1000 and force"] {
        assert_eq!(
            condition_holds(condition, 1, &small, &[], source, 0),
            Some(false),
            "{condition}"
        );
        assert_eq!(
            condition_holds(condition, 1, &large, &[], source, 0),
            None,
            "{condition}"
        );
    }
}

#[test]
fn condition_holds_confirms_simple_true_comparison() {
    // The passing sibling of the #7874 controls: a plain true guard
    // still holds, so a discriminating row keeps its credit.
    let source = "def quote(total):\n    if total > 1000:\n        return 42\n";
    let row = test_row(&[("total", "2000.0")]);
    assert_eq!(
        condition_holds("total > 1000", 1, &row, &[], source, 0),
        Some(true)
    );
}

#[test]
fn eval_comparison_fails_open_on_multi_character_augmented_rebinding() {
    // #7874: `**=`, `//=`, shifts and bitwise augmented assignments
    // rebind the parameter exactly like `+=`, so the call binding cannot
    // exclude the row.
    for assignment in [
        "total **= 2",
        "total //= 2",
        "total >>= 1",
        "total <<= 1",
        "total |= 1",
        "total &= 1",
        "total ^= 1",
    ] {
        let source = format!(
            "def quote(total):\n    {assignment}\n    if total > 1000:\n        return 42\n"
        );
        let row = test_row(&[("total", "100.0")]);
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], &source, 0),
            None,
            "{assignment} must fail open"
        );
    }
}

#[test]
fn eval_comparison_fails_open_on_tuple_rebinding() {
    // #7874: `total, other = 2000, 0` rebinds `total` through a
    // destructuring target.
    let source =
        "def quote(total):\n    total, other = 2000, 0\n    if total > 1000:\n        return 42\n";
    let row = test_row(&[("total", "100.0")]);
    assert_eq!(
        eval_comparison("total > 1000", 2, &row, &[], source, 0),
        None
    );
}

/// #15292: the guard-side scan starts below a multi-line `def` header, so
/// its annotated defaults are not rebindings, while body rebindings and
/// headers the span search does not recognize keep the refusal.
#[test]
fn rebound_scan_starts_below_a_multi_line_header() {
    let header =
        "def quote(\n    self,\n    total: int | None = None,\n    rate: float = 1.0,\n) -> int:\n";
    let clean = format!("{header}    if total > 1000:\n        return 42\n");
    assert!(!parameter_rebound_before(&clean, 1, 5, "total"));
    assert!(!parameter_rebound_before(&clean, 1, 5, "rate"));
    let rebound =
        format!("{header}    total = total or 0\n    if total > 1000:\n        return 42\n");
    assert!(parameter_rebound_before(&rebound, 1, 6, "total"));
    assert!(!parameter_rebound_before(&rebound, 1, 6, "rate"));
    // A decorator, `async` and brackets inside a string default keep the
    // header end.
    let quoted = "@cached\nasync def quote(\n    sep: str = \"(#\\\"\",\n    total: int = 0,\n) -> int:\n    if total > 1000:\n        return 42\n";
    assert!(!parameter_rebound_before(quoted, 1, 5, "total"));
    assert!(!parameter_rebound_before(quoted, 1, 5, "sep"));
    // An unrecognized header never borrows a later nested definition's
    // span: the rebinding above that definition is still read.
    let tabbed = "def\tquote(total):\n    total = 10\n    def helper(\n        x,\n    ):\n        return x\n    if total > 1000:\n        return 42\n";
    assert!(parameter_rebound_before(tabbed, 1, 6, "total"));
    // The last target of a parenthesized or bracketed tuple is a
    // rebinding; a parenthesized read in a comparison is not.
    for target in ["(_, total) = (0, 2000)", "[_, total] = [0, 2000]"] {
        let unpacked = format!("{header}    {target}\n    if total > 1000:\n        return 42\n");
        assert!(
            parameter_rebound_before(&unpacked, 1, 6, "total"),
            "{target}"
        );
    }
    let grouped =
        format!("{header}    seen = (total) == 2000\n    if total > 1000:\n        return 42\n");
    assert!(!parameter_rebound_before(&grouped, 1, 6, "total"));
    // A loop above the guard still widens the scan to the whole owner.
    let looped = format!(
        "{header}    for step in range(3):\n        if total > 1000:\n            return 42\n        total = step\n"
    );
    assert!(parameter_rebound_before(&looped, 1, 6, "total"));
    assert!(!parameter_rebound_before(&looped, 1, 6, "rate"));
}

#[test]
fn rebound_scan_keeps_comparison_lines_readable() {
    // Negative controls for the conservative scan: comparisons and
    // unrelated assignments never rebind the parameter.
    let source =
        "def quote(total):\n    seen = total != 2000\n    if total > 1000:\n        return 42\n";
    let row = test_row(&[("total", "100.0")]);
    assert_eq!(
        eval_comparison("total > 1000", 2, &row, &[], source, 0),
        Some(false)
    );
    // A destructuring comparison (`==`) is not an assignment either.
    let tuple_compare = "def quote(total, other):\n    if total > 1000:\n        return 42\n";
    assert_eq!(
        eval_comparison("total > 1000", 1, &row, &[], tuple_compare, 0),
        Some(false)
    );
}

#[test]
fn compare_literal_values_orders_large_integers_exactly() {
    // #7874: integers beyond 2^53 keep exact Python ordering instead of
    // collapsing to the same f64.
    assert_eq!(
        compare_literal_values("9007199254740993", ">", "9007199254740992"),
        Some(true)
    );
    assert_eq!(
        compare_literal_values("9007199254740992", "<", "9007199254740993"),
        Some(true)
    );
    assert_eq!(
        compare_literal_values("9007199254740992", ">=", "9007199254740992"),
        Some(true)
    );
    // Float literals round at parse time in Python too: both become
    // 9007199254740992.0, so the f64 path keeps them unordered.
    assert_eq!(
        compare_literal_values("9007199254740993.0", ">", "9007199254740992.0"),
        Some(false)
    );
    // Mixed integer/float forms still order by value.
    assert_eq!(compare_literal_values("100", ">", "99.5"), Some(true));
}

#[test]
fn rebinding_scan_finds_parameter_later_on_the_line() {
    // The parameter is an assignment target even when it is not the
    // first token: reversed destructuring, parenthesized/bracketed
    // targets, chained assignments, and the walrus operator all rebind
    // it before the guard reads it.
    let row = test_row(&[("total", "100.0")]);
    for assignment in [
        "other, total = 2000, 0",
        "(total, other) = (2000, 0)",
        "[total, other] = [2000, 0]",
        "other = total = 2000",
        "x = (total := 2000)",
    ] {
        let source = format!(
            "def quote(total):\n    {assignment}\n    if total > 1000:\n        return 42\n"
        );
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], &source, 0),
            None,
            "{assignment} must fail open"
        );
    }
}

/// #23254: a call argument followed by a comma on an assignment line is no
/// target. Only a name held by a call's own parentheses on the line is let
/// go; every other spelling keeps the refusal.
#[test]
fn rebinding_scan_leaves_call_arguments_on_assignment_lines_alone() {
    for (line, binds) in [
        ("value = lookup(total, {})", false),
        ("value = lookup(total, key=1)", false),
        ("value = lookup(g(total), 1)", false),
        ("value = 'a=b' if lookup(total, 1) else 0", false),
        ("value = lookup(total,  # a = b", false),
        ("value = lookup(total, 1) + \\", false),
        ("value = rows[0](total, 1)", false),
        ("value = make()(total, key=1)", false),
        ("d[g(total, 1)] = 2", false),
        ("show(total, file=out)", false),
        ("total, other = 1, 2", true),
        ("(total, other) = (1, 2)", true),
        ("value = (other, total), rest = pair()", true),
        ("[(total, other), rest] = pair()", true),
        ("first = total, other = 1, 2", true),
        // A display on the value side reads like a target list.
        ("value = [total, 1]", true),
        ("value = (total, 1) if flag(k=1) else 0", true),
        // A statement that goes on below: the list may be a target whatever
        // `=` stands before the name (review on #23716).
        ("(total,  # a = b", true),
        (" total,  # n=1", true),
        ("total, d[\"a=b\"], \\", true),
        ("total, d[g(k=1)[1]], \\", true),
        ("first = (total,", true),
        ("first = total, \\", true),
        ("    total, row[idx(i=0)],", true),
        ("    row[idx(i=0)], (total, _),", true),
        ("x = 0; total, \\", true),
        ("x = 0; (total,", true),
        // Headers bind without an `=`; a keyword's parenthesis is no call.
        ("for total, other in zip(rows, strict=True):", true),
        ("for(total, _) in zip(rows, cols, strict=False):", true),
        ("for\ttotal, _ in zip(rows, cols, strict=False):", true),
        ("with open_pair(mode=1) as (total, other):", true),
        ("    open_one() as total, open_two(mode=1) as other,", true),
        ("case Point(x=total, y=1):", true),
        // The scan cannot place a name behind an open string or a comment.
        ("value = lookup('open, total, 1)", true),
        ("value = 1  # lookup(total, 1)", true),
        ("see g(\" \"\"\"; total, y = 1, 2", true),
    ] {
        assert_eq!(line_rebinds(line, "total", true), binds, "{line}");
        // A reader that has not ruled out a `case` header keeps every one
        // of these spellings but a statement with no `=` at all.
        if line_is_assignment(line) && !line.contains('#') && !line.contains('\'') {
            assert!(line_rebinds_parameter(line, "total"), "strict: {line}");
        }
    }
    // A source with a `case` line keeps the call argument as a possible
    // target: a class pattern captures inside what reads as a call.
    let matched = "def quote(total):\n    value = lookup(total, {})\n    match value:\n        case 1:\n            pass\n    if total > 1000:\n        return 42\n";
    assert!(parameter_rebound_before(matched, 1, 5, "total"));
    let carriage = "def quote(total):\n    match value():\r        case Point(x=total, y=1):\n            pass\n    if total > 1000:\n        return 42\n";
    assert!(parameter_rebound_before(carriage, 1, 3, "total"));
    // A bare carriage return joins a call to the tuple target after it.
    let joined = "def quote(total):\n    noop()\r    (total, other) = (2000, 0)\n    if total > 1000:\n        return 42\n";
    assert!(parameter_rebound_before(joined, 1, 2, "total"));
    // A `case` pattern split over lines keeps its capture, whatever its
    // lines hold (review on #23716).
    let split = "def quote(total):\n    match rows():\n        case {\n            \"a\": 1,\n            \"b\": Point(x=total, y=1),\n        }:\n            pass\n    if total > 1000:\n        return 42\n";
    assert!(parameter_rebound_before(split, 1, 7, "total"));
    for comment in [
        "# it's the box",
        "# 12\" ruler",
        "# see (note",
        "# 1) the pair",
    ] {
        let commented = split.replacen("case {", &format!("case {{  {comment}"), 1);
        assert!(
            parameter_rebound_before(&commented, 1, 7, "total"),
            "{comment}"
        );
    }
    let keyed = split.replacen("\"a\": 1,", "\"\"\"a#\"\"\": 1, \"\"\"}:\"\"\": 2,", 1);
    assert!(parameter_rebound_before(&keyed, 1, 7, "total"));
    let mentioned = split.replacen(
        "    match rows():",
        "    # never use ''' here\n    match rows():",
        1,
    );
    assert!(parameter_rebound_before(&mentioned, 1, 8, "total"));
    let continued = split.replacen("        case {", "        \\\n        case {", 1);
    assert!(parameter_rebound_before(&continued, 1, 8, "total"));
    // The guard stays readable below such a call.
    let row = test_row(&[("total", "100.0")]);
    let source = "def quote(total):\n    value = lookup(total, {})\n    if total > 1000:\n        return 42\n";
    assert_eq!(
        eval_comparison("total > 1000", 2, &row, &[], source, 0),
        Some(false)
    );
}

#[test]
fn rebinding_after_guard_inside_loop_fails_open() {
    // A rebinding later in the loop body changes what the guard reads
    // on the next iteration; linear scanning cannot prove execution
    // order there, so the whole owner is scanned and the row stays.
    let source = "def quote(total):\n    for _ in range(3):\n        if total > 1000:\n            return 42\n        total *= 20\n";
    let row = test_row(&[("total", "100.0")]);
    assert_eq!(
        eval_comparison("total > 1000", 2, &row, &[], source, 0),
        None
    );
}

#[test]
fn eval_comparison_fails_open_on_parenthesized_loop_target() {
    // A parenthesized tuple loop target (`for (other, total) in ..`)
    // binds `total` before the guard runs; the closing parenthesis and
    // a star-prefixed target must not hide the rebinding from the scan.
    let row = test_row(&[("total", "100.0")]);
    for header in [
        "    for (other, total) in [(0, 2000)]:",
        "    for other, *total in [(0, 2000)]:",
    ] {
        let source = format!(
            "def quote(total):\n{header}\n        if total > 1000:\n            return 42\n"
        );
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], &source, 0),
            None,
            "{header} must fail open"
        );
    }
}

#[test]
fn rebinding_scan_keeps_reads_and_attributes_readable() {
    // Reading the parameter, comparisons, and attribute access on a
    // same-named field never rebind the parameter.
    let row = test_row(&[("total", "100.0")]);
    let read =
        "def quote(total):\n    other = total + 1\n    if total > 1000:\n        return 42\n";
    assert_eq!(
        eval_comparison("total > 1000", 2, &row, &[], read, 0),
        Some(false)
    );
    let compare = "def quote(total):\n    total == 2000\n    if total > 1000:\n        return 42\n";
    assert_eq!(
        eval_comparison("total > 1000", 2, &row, &[], compare, 0),
        Some(false)
    );
}

/// The colon that ends a header is no annotation (#22125).
#[test]
fn rebinding_scan_reads_a_name_before_the_header_colon() {
    let row = test_row(&[("total", "100.0")]);
    for (above, bound) in [
        (
            "    match total:\n        case 0:\n            return 1\n",
            false,
        ),
        ("    if total:\n        print(1)\n", false),
        ("    if not total:\n        return 1\n", false),
        (
            "    if rate:\n        pass\n    elif total:\n        pass\n",
            false,
        ),
        ("    while not total:\n        break\n", false),
        ("    for _ in range(3) or total:\n        pass\n", false),
        // These bind the name.
        ("    total: float = 2000\n", true),
        ("    if rate: total: float = 2000\n", true),
        ("    if (total := 2000):\n        pass\n", true),
        ("    if total: total = 2000\n", true),
        (
            "    match rate:\n        case total:\n            pass\n",
            true,
        ),
        ("    with rate as total:\n        pass\n", true),
        ("    for total in [2000]:\n        pass\n", true),
    ] {
        let source =
            format!("def quote(total, rate):\n{above}    if total > 1000:\n        return 42\n");
        let line = source.lines().count() - 2;
        let expected = if bound { None } else { Some(false) };
        assert_eq!(
            eval_comparison("total > 1000", line, &row, &[], &source, 0),
            expected,
            "{above}"
        );
    }
}

#[test]
fn entered_guard_stops_at_the_queried_line() -> Result<(), String> {
    let source = "def quote(x):\n    if x > 0:\n        first = 1\n        a = 1; b = 2\n        next = 2\n        return first\n        late = 3\n";
    let owner = quote_owner(source)?;
    let guard = Some(vec![(1, "x > 0".to_owned())]);
    assert_eq!(entered_if_conditions(&owner, source, 3, false), guard);
    assert_eq!(entered_if_conditions(&owner, source, 4, false), None);
    assert_eq!(entered_if_conditions(&owner, source, 5, false), guard);
    assert_eq!(entered_if_conditions(&owner, source, 7, false), None);
    let broken = format!("{source}    '''unterminated\n");
    assert!(
        rustpython_parser::lexer::lex(&broken, rustpython_parser::Mode::Module)
            .any(|token| token.is_err())
    );
    assert_eq!(entered_if_conditions(&owner, &broken, 3, false), guard);
    Ok(())
}

#[test]
fn owner_binding_lines_cache_ignores_the_module_tail() -> Result<(), String> {
    let owner_text = "def quote(total, rate):\n    rate = rate + 1\n    return rate\n";
    let short = format!("{owner_text}\nNOTE = \"{}\"\n", "a".repeat(64));
    let long = format!("{owner_text}\nOTHER = \"{}\"\n", "b".repeat(64 * 1024));
    let owner = quote_owner(&short)?;
    let scans = || OWNER_BINDING_SCANS.with(std::cell::Cell::get);
    let start = scans();
    let expected = vec![(1, "rate = rate + 1")];
    assert_eq!(owner_binding_lines(&short, &owner, "rate"), expected);
    // A different, much longer tail after the owner reuses the same answer:
    // the tail is neither part of the key nor copied into the cache.
    assert_eq!(owner_binding_lines(&long, &owner, "rate"), expected);
    assert_eq!(scans() - start, 1);
    assert_eq!(cached_owner_binding_source_len(), Some(owner_text.len()));
    // Text inside the owner still keys the cache.
    let edited = long.replace("rate = rate + 1", "pass");
    assert!(owner_binding_lines(&edited, &owner, "rate").is_empty());
    assert_eq!(scans() - start, 2);
    Ok(())
}

/// #20731: a docstring's `depth : int` is text, not an annotated assignment.
#[test]
fn a_line_inside_a_string_binds_nothing() -> Result<(), String> {
    let source = "def quote(depth=None):\n    \"\"\"Clip.\n\n    depth : int\n        Maximum depth.\n    \"\"\"\n    return depth\n";
    let owner = quote_owner(source)?;
    assert!(owner_binding_lines(source, &owner, "depth").is_empty());
    assert!(!name_rebound_in_owner(source, &owner, "depth"));
    // The same text as code, and code after the closing quotes, still bind.
    let code = source.replace("    return depth", "    depth : int = 3\n    return depth");
    let owner = quote_owner(&code)?;
    assert_eq!(
        owner_binding_lines(&code, &owner, "depth"),
        vec![(6, "depth : int = 3")]
    );
    let closing = "def quote(depth=None):\n    note = \"\"\"\n    depth : int\n    \"\"\"; depth = 3\n    return depth\n";
    let owner = quote_owner(closing)?;
    let lines: Vec<usize> = owner_binding_lines(closing, &owner, "depth")
        .into_iter()
        .map(|(index, _)| index)
        .collect();
    assert!(!lines.contains(&2), "{lines:?}");
    Ok(())
}
