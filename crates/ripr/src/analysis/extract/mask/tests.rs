#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::*;

/// The quote-free shortcut in `scan` reads exactly what the state
/// machine reads, on every line and fragment of real
/// source, including lines with comments, strings and character literals.
#[test]
fn the_quote_free_shortcut_reads_what_the_state_machine_reads() {
    let sources = [
        include_str!("../mask.rs"),
        include_str!("../literals.rs"),
        include_str!("../oracles/bool_operands.rs"),
        include_str!("../oracles/arguments.rs"),
    ];
    let mut shortcut = 0usize;
    for source in sources {
        for line in source.lines() {
            for fragment in [line, line.trim(), line.get(line.len() / 2..).unwrap_or("")] {
                let fast = scan(fragment);
                let slow = scan_bytewise(fragment);
                assert_eq!(fast.masked, slow.masked, "{fragment}");
                assert_eq!(fast.char_literals, slow.char_literals, "{fragment}");
                assert_eq!(fast.string_quotes, slow.string_quotes, "{fragment}");
                assert_eq!(fast.string_spans, slow.string_spans, "{fragment}");
                assert_eq!(fast.line_comment_ends, slow.line_comment_ends, "{fragment}");
                assert_eq!(
                    fast.line_comment_starts, slow.line_comment_starts,
                    "{fragment}"
                );
                if !fragment.contains(['/', '"', '\'']) {
                    shortcut += 1;
                }
            }
        }
    }
    assert!(shortcut > 100, "the corpus must exercise the shortcut");
}

/// A large file is masked once while it stays among the recent files,
/// every hit equals a fresh scan, and an edited file is scanned again.
#[test]
fn large_files_are_masked_once_and_never_stale() {
    let misses = || MASK_MEMO_MISSES.with(std::cell::Cell::get);
    let file =
        |n: usize| format!("fn f{n}() {{ \"text {n}\" }} // note\n").repeat(MEMO_MIN_BYTES / 20);
    let (first, second) = (file(1), file(2));
    let before = misses();
    for _ in 0..5 {
        assert_eq!(
            mask_comments_and_strings(&first),
            mask_with_char_literals(&first).0
        );
        assert_eq!(
            mask_comments_and_strings(&second),
            mask_with_char_literals(&second).0
        );
    }
    assert_eq!(misses() - before, 2);
    let edited = first.replacen("text 1", "text 9", 1);
    assert_eq!(
        mask_comments_and_strings(&edited),
        mask_with_char_literals(&edited).0
    );
    assert_eq!(misses() - before, 3);
    for n in 10..10 + MEMO_CAPACITY {
        mask_comments_and_strings(&file(n));
    }
    mask_comments_and_strings(&second);
    assert_eq!(
        misses() - before,
        4 + MEMO_CAPACITY,
        "evicted file rescanned"
    );
}

/// The memo covers exactly `MEMO_MIN_BYTES..=MEMO_MAX_BYTES`: a text one
/// byte outside either end is scanned every time without touching it,
/// and a text at either end is remembered.
#[test]
fn memo_bounds_are_inclusive_and_outside_texts_bypass_it() {
    let misses = || MASK_MEMO_MISSES.with(std::cell::Cell::get);
    let sized = |len: usize| "y".repeat(len);
    for len in [MEMO_MIN_BYTES - 1, MEMO_MAX_BYTES + 1] {
        let text = sized(len);
        let before = misses();
        for _ in 0..2 {
            assert_eq!(
                mask_comments_and_strings(&text),
                mask_with_char_literals(&text).0
            );
        }
        assert_eq!(misses(), before, "{len} bytes bypasses the memo");
    }
    for len in [MEMO_MIN_BYTES, MEMO_MAX_BYTES] {
        let text = sized(len);
        let before = misses();
        for _ in 0..2 {
            assert_eq!(
                mask_comments_and_strings(&text),
                mask_with_char_literals(&text).0
            );
        }
        assert_eq!(misses() - before, 1, "{len} bytes is remembered");
    }
}

#[test]
fn block_comments_and_strings_are_masked_with_lines_preserved() {
    let text = "fn check() {\n    /* other_call(9); */\n    let note = \"value 7\";\n    live_call(3); // trailing 5\n}";
    let masked = mask_comments_and_strings(text);
    assert!(!masked.contains("other_call"));
    assert!(!masked.contains("value 7"));
    assert!(!masked.contains("trailing"));
    assert!(masked.contains("live_call(3);"));
    assert_eq!(masked.lines().count(), text.lines().count());
}

#[test]
fn char_literal_double_quote_does_not_cascade() {
    // `'"'` contains a double quote; without the char-literal state
    // the whole-body masker opened an unclosed string there and
    // swallowed every following line. Both calls stay live.
    let text =
        "fn check() {\n    match ch {\n        '\"' => first(),\n        _ => second(),\n    }\n}";
    let masked = mask_comments_and_strings(text);
    assert!(masked.contains("first(),"), "{masked}");
    assert!(masked.contains("second(),"), "{masked}");
}

#[test]
fn multiline_plain_strings_stay_masked_across_newlines() {
    // #3728 round-5 review (devin): ordinary Rust string literals may
    // span lines; the masker used to close `Str` at every newline and
    // exposed the string's continuation lines as code, so shadow- or
    // call-shaped string text could impersonate live source.
    let text = "let note = \"first\nfn phantom_shape();\";\nlive_call();";
    let masked = mask_comments_and_strings(text);
    assert!(!masked.contains("phantom_shape"), "{masked}");
    assert!(masked.contains("live_call();"), "{masked}");
    assert_eq!(masked.lines().count(), text.lines().count());
}

#[test]
fn char_literal_r_does_not_open_a_raw_string() {
    let text = "fn check(delim: char) {\n    let d = 'r';\n    live(d);\n}";
    let masked = mask_comments_and_strings(text);
    assert!(masked.contains("live(d);"), "{masked}");
}

#[test]
fn raw_strings_are_masked_across_lines_and_close_exactly() {
    let text = "fn check() {\n    let raw = r#\"line1(7)\nline2(8)\"#;\n    after(9);\n}";
    let masked = mask_comments_and_strings(text);
    assert!(!masked.contains("line1"), "{masked}");
    assert!(!masked.contains("line2"), "{masked}");
    assert!(masked.contains("after(9);"), "{masked}");
}

#[test]
fn lifetime_apostrophes_stay_code() {
    let text = "fn check<'a>(value: &'a str) {\n    keep(value);\n}";
    let masked = mask_comments_and_strings(text);
    assert!(masked.contains("keep(value);"), "{masked}");
}

#[test]
fn lifetimes_and_labels_never_mask_live_content() {
    // #3633 review (devin LYzZ + coderabbit LtlJ): the bounded
    // next-apostrophe heuristic paired the lifetime apostrophe of
    // `'a>(){x(7);'b'` with the char-literal quote 10 bytes away,
    // erasing `>(){x(7);` from extraction. Syntactic recognition
    // keeps lifetimes (`'a`, `'static`), labels (`'lbl:`), and the
    // code they guard in place.
    let text = "fn x(_: i32) {} fn f<'a>(){x(7);'b';}\nfn g() { 'lbl: loop { keep(2); } }\n";
    let masked = mask_comments_and_strings(text);
    assert!(masked.contains("x(7);"), "{masked}");
    assert!(masked.contains("keep(2);"), "{masked}");
}

#[test]
fn escaped_char_literals_still_mask() {
    // `'\''`, `'\n'`, and `'\u{1F600}'` keep their escape-form
    // masking under the syntactic recognition.
    let text = "fn check() {\n    let a = '\\'';\n    let b = '\\n';\n    let c = '\\u{1F600}';\n    live(4);\n}";
    let masked = mask_comments_and_strings(text);
    assert!(masked.contains("live(4);"), "{masked}");
    assert_eq!(masked.lines().count(), text.lines().count());
}

#[test]
fn underscore_padded_unicode_char_literals_mask_their_braces() {
    // #20160: Rust allows underscores inside a `\u{..}` escape, so a
    // valid literal can exceed the old 13-byte escape window. Giving up
    // on it paired its closing quote with the next literal's opening
    // quote and leaked the braces into masked text.
    let padded = r"'\u{7b__________}'";
    assert_eq!(
        char_literal_close(padded.as_bytes(), 0),
        Some(padded.len() - 1),
        "{padded}"
    );
    let text = r"let a = '\u{7b__________}'; let b = '{'; let c = '}'; live();";
    let masked = mask_comments_and_strings(text);
    assert!(!masked.contains('{'), "{masked}");
    assert!(!masked.contains('}'), "{masked}");
    assert!(masked.contains("live();"), "{masked}");
    // Malformed unicode escapes stay unrecognized, so their text
    // remains code rather than being masked as a literal.
    for malformed in [r"'\u{}'", r"'\u{zz}'", r"'\u{7b__________}"] {
        assert_eq!(
            char_literal_close(malformed.as_bytes(), 0),
            None,
            "{malformed}"
        );
    }
    assert_eq!(char_literal_close(b"'\\u{7b\n}'", 0), None);
}

#[test]
fn raw_string_termination_keeps_surplus_hashes_as_code() -> Result<(), String> {
    for prefix in ["r", "br", "cr"] {
        for count in [0, 1, 3] {
            for surplus in [1, 2] {
                let hashes = "#".repeat(count);
                let extra = "#".repeat(surplus);
                let text = format!("{prefix}{hashes}\"a  b\"{hashes}{extra} + live()");
                let open = text.find('"').ok_or("raw fixture has no opening quote")?;
                let close = text.rfind('"').ok_or("raw fixture has no closing quote")?;
                assert_eq!(
                    rust_identity_spans(&text).literal_ranges,
                    vec![(open, close)],
                    "raw literal must end before surplus tokens: {text:?}"
                );
                assert!(
                    mask_comments_and_strings(&text).ends_with(&format!("{extra} + live()")),
                    "surplus hashes and following code must remain visible: {text:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn raw_string_termination_requires_the_opening_hash_count() -> Result<(), String> {
    for prefix in ["r", "br", "cr"] {
        for count in [1, 3] {
            let hashes = "#".repeat(count);
            let short = "#".repeat(count - 1);
            let text = format!("{prefix}{hashes}\"a \"{short} b\"{hashes}# + live()");
            let open = text.find('"').ok_or("raw fixture has no opening quote")?;
            let close = text.rfind('"').ok_or("raw fixture has no closing quote")?;
            assert_eq!(
                rust_identity_spans(&text).literal_ranges,
                vec![(open, close)],
                "a shorter delimiter belongs to the raw contents: {text:?}"
            );
            assert!(mask_comments_and_strings(&text).ends_with("# + live()"));

            let unclosed = format!("{prefix}{hashes}\"a \"{short} + hidden()");
            assert!(rust_identity_spans(&unclosed).literal_ranges.is_empty());
            assert!(!mask_comments_and_strings(&unclosed).contains("hidden"));
        }
    }
    Ok(())
}

#[test]
fn string_literal_spans_follow_the_shared_scan() {
    let contents = |text: &str| -> Vec<String> {
        string_literal_spans(text)
            .into_iter()
            .map(|(open, close, _)| text[open + 1..close].to_string())
            .collect()
    };
    // A nested block comment hides the literal inside it; only the
    // live literal remains.
    assert_eq!(
        contents("vec![\"other\" /* a /* b */ \"audited 42\" */]"),
        vec!["other".to_string()]
    );
    assert_eq!(
        contents("f('\"', \"a\\\"b\", r#\"c\"d\"#) // \"gone\""),
        vec!["a\\\"b".to_string(), "c\"d".to_string()]
    );
    assert!(contents("open(\"never closed").is_empty());
    let raw: Vec<bool> = string_literal_spans("f(\"a\", r#\"b\"#)")
        .into_iter()
        .map(|(_, _, raw)| raw)
        .collect();
    assert_eq!(raw, vec![false, true]);
}

#[test]
fn string_delimiter_quotes_count_only_delimiters() {
    // #7130 review: the delimiter count is what an unbalanced-fragment
    // fallback keys on, so a quote inside a comment, a character
    // literal, an escaped string byte or a raw string's hashes must
    // not count; only true string delimiters do.
    assert_eq!(
        mask_with_string_delimiter_quotes("return Ok(0); // diagnostic \" Err(E::V)").1,
        0
    );
    assert_eq!(mask_with_string_delimiter_quotes("/* \" */ live(1);").1, 0);
    assert_eq!(mask_with_string_delimiter_quotes("let q = '\"';").1, 0);
    assert_eq!(
        mask_with_string_delimiter_quotes("let s = \"a\\\"b\";").1,
        2
    );
    assert_eq!(mask_with_string_delimiter_quotes("let r = r#\"x\"#;").1, 2);
    assert_eq!(
        mask_with_string_delimiter_quotes("let s = \"a\"; let t = \"b\";").1,
        4
    );
    // A fragment closing a string begun on an earlier line counts its
    // lone delimiter, so the caller's fallback still fires for it.
    assert_eq!(mask_with_string_delimiter_quotes("second\", live(2))").1, 1);
}
/// Only a `//` read in code opens a line comment: one inside a string, a
/// raw string, a character literal, a block comment or an open line
/// comment does not.
#[test]
fn line_comment_starts_name_only_actual_line_comments() {
    let text = concat!(
        "let url = \"http://x\"; // one\n",
        "let raw = r#\"// no\"#;\n",
        "/* // no */ call(); // two // still two\n",
        "let multi = \"open\n",
        "  // inside the string\"; // three\n",
        "let slash = '/'; let other = '/';\n",
    );
    let starts = line_comment_starts(text);
    let tails = starts
        .iter()
        .map(|&at| text[at..].lines().next().unwrap_or(""))
        .collect::<Vec<_>>();
    assert_eq!(tails, ["// one", "// two // still two", "// three"]);
    assert!(line_comment_starts("let a = b / c;").is_empty());
}

/// A fragment cut out of a larger text masks only when it leaves no string or
/// block comment open: an unclosed opening would hide the rest of it (#19606).
#[test]
fn a_closed_fragment_masks_and_an_open_one_is_left_to_the_caller() {
    let masked = mask_closed_fragment("(\"as\", x as u32).1").unwrap_or_default();
    assert_eq!(masked.len(), "(\"as\", x as u32).1".len());
    assert!(!masked.contains("\"as\""));
    assert!(masked.contains("x as u32"));
    assert!(mask_closed_fragment("/* as */ x as u32").is_some());
    assert!(mask_closed_fragment("x as u32 // as").is_some());
    assert!(mask_closed_fragment("/* , as").is_none());
    assert!(mask_closed_fragment("\"as, x as u32").is_none());
    assert!(mask_closed_fragment("r#\"as").is_none());
}
