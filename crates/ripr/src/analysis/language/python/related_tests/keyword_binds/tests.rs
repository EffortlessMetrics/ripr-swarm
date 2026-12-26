#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;

/// The per-keyword forward search this module replaced, kept as the
/// reference the name-first scan must agree with.
fn reference(body: &str, name: &str, import_as_binds: bool) -> bool {
    BINDING_KEYWORDS.into_iter().any(|keyword| {
        body.match_indices(keyword).any(|(idx, _)| {
            let after_keyword = idx + keyword.len();
            let spaced = &body[after_keyword..];
            let rest = skip_blank_forward(spaced, false);
            let name_at = body.len() - rest.len();
            let line_start = body[..idx].rfind('\n').map_or(0, |offset| offset + 1);
            let line = body[line_start..].trim_start();
            let import_line = line.starts_with("import ") || line.starts_with("from ");
            rest.len() != spaced.len()
                && rest.starts_with(name)
                && python_callee_start_has_boundary(body, idx)
                && !next_char_is_identifier(body, name_at + name.len())
                && !python_text_hides_code(body, idx)
                && (import_as_binds || !matches!(keyword, "as" | "import") || !import_line)
        })
    })
}

#[test]
fn name_first_scan_agrees_with_the_keyword_search() {
    let prefixes = [
        "",
        "x",
        "x.",
        "# ",
        "s = '",
        "from m ",
        "import a, ",
        "    ",
        "with f() ",
        "a\n",
    ];
    let blanks = [
        "", " ", "  ", "\t", " \\\n ", "\\\n", "\\\r\n\t", "\n", "\r\n", " \\ ", "(",
    ];
    let names = ["row", "r", "as", "rowrow", "\u{e9}t\u{e9}", ""];
    let suffixes = [
        "",
        "s",
        " ",
        ":",
        " in rows:",
        "\u{e9}",
        ", row",
        "\nfor row in x",
    ];
    let (mut compared, mut bound) = (0usize, 0usize);
    for prefix in prefixes {
        for keyword in BINDING_KEYWORDS {
            for blank in blanks {
                for spelled in names {
                    for suffix in suffixes {
                        let body = format!("{prefix}{keyword}{blank}{spelled}{suffix}");
                        for name in names {
                            for import_as_binds in [false, true] {
                                let expected = reference(&body, name, import_as_binds);
                                assert_eq!(
                                    keyword_binds_name(&body, name, import_as_binds),
                                    expected,
                                    "{body:?} {name:?} {import_as_binds}"
                                );
                                compared += 1;
                                bound += usize::from(expected);
                            }
                        }
                    }
                }
            }
        }
    }
    // The corpus exercises both answers, not one constant.
    assert!(bound > compared / 50, "{bound} of {compared} bind");
    assert!(bound < compared / 2, "{bound} of {compared} bind");
}

#[test]
fn each_binding_form_binds_and_its_lookalikes_do_not() {
    for body in [
        "def row():",
        "class row:",
        "for row in rows:",
        "with f() as row:",
        "import row",
        "nonlocal row",
        "global row",
        "del row",
        "type row = int",
        "for \\\n    row in rows:",
        "for\trow in rows:",
    ] {
        assert!(keyword_binds_name(body, "row", true), "{body:?}");
    }
    for body in [
        "for rows in row:",
        "format row",
        "x.for row",
        "# for row in rows",
        "s = 'for row in rows'",
        "forrow",
        "for\nrow",
        "for (row) in rows:",
    ] {
        assert!(!keyword_binds_name(body, "row", true), "{body:?}");
    }
    assert!(!keyword_binds_name("from m import row", "row", false));
    assert!(!keyword_binds_name("import m as row", "row", false));
    assert!(keyword_binds_name("with f() as row:", "row", false));
}
