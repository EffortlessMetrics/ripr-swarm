#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

/// #15302: a Python record's project-relative verify command runs from
/// its confined `verify_cwd`; an unconfinable one withholds the verify
/// forms instead of rooting a command that cannot find its test.
#[cfg(not(windows))]
#[test]
fn python_verify_cwd_roots_verify_or_withholds_it() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-md-verify-cwd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("py")).map_err(|e| e.to_string())?;
    let verify = "python -m pytest tests/test_price.py::test_discount";
    let nested = serde_json::json!({"verify_cwd": "py"});
    let context =
        selected_nested_verify_command_context(&root, &nested, verify, "ripr receipt write");
    let bash = context["verify"]["bash"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let receipt = context["receipt"]["bash"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let withheld: Vec<serde_json::Value> = ["missing", "../py", "/py", "."]
        .iter()
        .map(|cwd| {
            selected_nested_verify_command_context(
                &root,
                &serde_json::json!({"verify_cwd": cwd}),
                verify,
                "ripr receipt write",
            )
        })
        .collect();
    let rooted = selected_nested_verify_command_context(
        &root,
        &serde_json::json!({}),
        verify,
        "ripr receipt write",
    );
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        bash.contains("ripr-md-verify-cwd-")
            && bash.contains("/py")
            && bash.ends_with("&& python -m pytest tests/test_price.py::test_discount)"),
        "{bash}"
    );
    assert!(
        receipt.contains("ripr-md-verify-cwd-") && !receipt.contains("/py"),
        "receipt stays rooted at the workspace: {receipt}"
    );
    for context in withheld {
        assert!(context["verify"]["bash"].is_null(), "{context}");
        assert!(context["cwd"].is_string(), "{context}");
        assert!(
            context["verify"]["recovery"]
                .as_str()
                .is_some_and(|text| text.contains("verify_cwd")),
            "{context}"
        );
    }
    assert!(
        rooted["verify"]["bash"].as_str().is_some(),
        "no cwd keeps the root form: {rooted}"
    );
    Ok(())
}

#[test]
fn rooted_bash_accepts_literal_argument_equals_without_powershell_translation() {
    let command = "cargo test example -- --test-threads=1";
    assert!(powershell_command(command).is_none());
    let forms = rooted_command_forms(Some("/selected repo"), command);
    // The root token follows the host's quoting form (#7729); the
    // surrounding `(cd -P -- ...)` wrapper stays bash source on both
    // hosts, so double-quoted roots remain valid bash there.
    let quoted_root = crate::agent::loop_commands::shell_arg("/selected repo");
    assert_eq!(
        forms["bash"],
        format!("(cd -P -- {quoted_root} && cargo test example -- --test-threads=1)")
    );
    assert!(forms["powershell"].is_null());
    assert!(
        forms["recovery"]
            .as_str()
            .is_some_and(|text| text.contains("exit-status"))
    );
}

#[test]
fn rooted_bash_withholds_unbounded_or_malformed_commands() {
    for command in [
        "",
        "   ",
        "cargo test\nexample",
        "cargo test\rexample",
        "cargo test && true",
        "cargo test || true",
        "cargo test; true",
        "cargo test &",
        "cargo test | cat",
        "cargo test > out",
        "cargo test 2>out",
        "cargo test < input",
        "cargo test $(true)",
        "cargo test `true`",
        "cargo test $HOME",
        "cargo test *.rs",
        "cargo test 'unterminated",
        "cargo test \"unterminated",
        "cargo test # comment",
        "MODE=1 cargo test",
        " MODE=1 cargo test",
    ] {
        let forms = rooted_command_forms(Some("/selected"), command);
        assert!(forms["bash"].is_null(), "must withhold {command:?}");
        assert!(forms["powershell"].is_null());
    }
    for command in [
        "cargo test -- --test-threads=1",
        "cargo test 'literal=two words'",
        "cargo test 'it'\\''s=value'",
        "cargo test \"literal=two words\"",
    ] {
        assert!(rooted_command_forms(Some("/selected"), command)["bash"].is_string());
    }
}

#[cfg(unix)]
#[test]
fn rooted_bash_executes_from_selected_directory_preserving_arguments_and_status()
-> Result<(), Box<dyn std::error::Error>> {
    let selected = native_proof_root("rooted-bash-selected").map_err(std::io::Error::other)?;
    let _selected_guard = RemoveOnDrop(selected.clone());
    let foreign = native_proof_root("rooted-bash-foreign").map_err(std::io::Error::other)?;
    let _foreign_guard = RemoveOnDrop(foreign.clone());
    std::fs::write(
        selected.join("verify"),
        "printf '%s\\n' \"$PWD\" \"$1\" \"$2\"\nexit 23\n",
    )?;
    let command = "bash ./verify --test-threads=1 'literal=two words'";
    let root = selected.canonicalize()?;
    let forms = rooted_command_forms(root.to_str(), command);
    let bash = forms["bash"].as_str().ok_or("missing Bash form")?;
    let stdout_path = foreign.join("stdout");
    let mut command = std::process::Command::new("bash");
    command
        .args(["-c", bash])
        .current_dir(&foreign)
        .stdout(std::fs::File::create(&stdout_path)?)
        .stderr(std::fs::File::create(foreign.join("stderr"))?);
    let mut child = crate::process_owner::OwnedProcess::spawn(command)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            child.terminate_tree().map_err(std::io::Error::other)?;
            return Err("rooted Bash fixture exceeded its deadline".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!(status.code(), Some(23));
    assert_eq!(
        std::fs::read_to_string(stdout_path)?,
        format!("{}\n--test-threads=1\nliteral=two words\n", root.display())
    );
    assert!(forms["powershell"].is_null());
    Ok(())
}

#[test]
fn rooted_bash_withholds_unquoted_tildes_in_equals_arguments() {
    // A failed guarded `~` arm still reaches the scanner's final rejection.
    // Keep these as parser data: no shell invocation is needed to pin it.
    for command in ["tool KEY=~", "tool KEY=before:~", "tool MODE=~/fixture"] {
        let forms = rooted_command_forms(Some("/selected"), command);
        assert!(forms["bash"].is_null(), "must withhold {command:?}");
    }
    for command in [
        "tool --test-threads=1",
        "tool 'KEY=~'",
        "tool KEY='~'",
        "tool \"KEY=~\"",
    ] {
        assert!(rooted_command_forms(Some("/selected"), command)["bash"].is_string());
    }
}

/// Every case must read back unchanged, and its span must hold no
/// backtick run as long as its fence (else the span closes early).
fn assert_code_span(text: &str, expected: &str) {
    let rendered = code_span(text);
    assert_eq!(rendered, expected, "code span for {text:?}");
    let fence_len = rendered.chars().take_while(|ch| *ch == '`').count();
    let inner = rendered
        .get(fence_len..rendered.len() - fence_len)
        .unwrap_or_default();
    let mut run = 0usize;
    for ch in inner.chars().chain(std::iter::once(' ')) {
        if ch == '`' {
            run += 1;
        } else {
            assert_ne!(run, fence_len, "inner run closes {rendered:?}");
            run = 0;
        }
    }
    let one_line = text.replace("\r\n", " ").replace(['\r', '\n'], " ");
    let expected_content = if one_line.is_empty() {
        " ".to_string()
    } else {
        one_line
    };
    assert_eq!(
        code_span_content(&rendered),
        Some(expected_content),
        "round trip for {text:?}"
    );
}

#[test]
fn code_span_keeps_plain_text_byte_identical() {
    assert_code_span(
        "amount >= discount_threshold",
        "`amount >= discount_threshold`",
    );
    assert_code_span("src/lib.rs:12", "`src/lib.rs:12`");
    assert_code_span("a | b", "`a | b`");
}

#[test]
fn code_span_single_backtick_cannot_close_the_span() {
    assert_code_span(
        "\"x` @octocat <img src=x onerror=alert(1)> | y\" (equality boundary)",
        "``\"x` @octocat <img src=x onerror=alert(1)> | y\" (equality boundary)``",
    );
}

#[test]
fn code_span_double_backtick_run_gets_a_longer_fence() {
    assert_code_span("a``b @octocat", "```a``b @octocat```");
    assert_code_span("a`b``c```d", "````a`b``c```d````");
}

#[test]
fn code_span_pads_text_that_starts_or_ends_with_a_backtick() {
    assert_code_span("`x", "`` `x ``");
    assert_code_span("x`", "`` x` ``");
    assert_code_span("`", "`` ` ``");
    assert_code_span("``x``", "``` ``x`` ```");
}

#[test]
fn code_span_replaces_line_endings_with_spaces() {
    assert_code_span("a\nb\r\nc\rd", "`a b c d`");
    assert_code_span("x\n\n@octocat <img>", "`x  @octocat <img>`");
}

#[test]
fn code_span_preserves_an_edge_space_pair_and_empty_text() {
    assert_code_span(" a ", "`  a  `");
    assert_code_span("", "` `");
    assert_eq!(code_span_content("plain"), None);
    assert_eq!(code_span_content("`a` and `b`"), None);
    assert_eq!(code_span_content("``a`"), None);
    assert_eq!(code_span_content("`é"), None);
}

#[test]
fn table_code_span_escapes_pipes_after_choosing_the_fence() {
    assert_eq!(table_code_span("a | b"), "`a \\| b`");
    assert_eq!(table_code_span("x`|@y"), "``x`\\|@y``");
    assert_eq!(table_code_span("plain"), "`plain`");
}

#[test]
fn prose_neutralises_mentions_and_raw_html() {
    assert_eq!(prose("ping @octocat now"), "ping @\u{2060}octocat now");
    assert_eq!(prose("@org/team"), "@\u{2060}org/team");
    assert_eq!(prose("<script>x</script>"), "&lt;script>x&lt;/script>");
    // `@` without a username character after it stays as written.
    assert_eq!(prose("a @ b, a@"), "a @ b, a@");
    assert_eq!(prose("line\n@octocat"), "line\n@\u{2060}octocat");
    // An escaped `@` still renders as a mention, so it is neutralised.
    assert_eq!(prose("\\@octocat"), "\\@\u{2060}octocat");
}

#[test]
fn prose_leaves_text_inside_code_spans_untouched() {
    let span = code_span("a` @octocat <img>");
    let text = format!("Add an assertion for {span} and tell @octocat <b>");
    assert_eq!(
        prose(&text),
        format!("Add an assertion for {span} and tell @\u{2060}octocat &lt;b>")
    );
    // An unclosed backtick run is literal text, so what follows it is not
    // protected by it.
    assert_eq!(prose("a ` @octocat"), "a \\` @\u{2060}octocat");
    assert_eq!(prose("``x` @octocat"), "\\`\\`x\\` @\u{2060}octocat");
    // An escaped backtick opens no span.
    assert_eq!(prose("\\`@octocat`"), "\\`@\u{2060}octocat\\`");
}

#[test]
fn prose_is_idempotent() {
    let once = prose("@octocat <img> `@x` \\@y");
    assert_eq!(prose(&once), once);
    for source in [
        "prefix `left\n\n@octocat <img>` tail",
        "prefix `left\n<div> @octocat ` tail",
        "prefix `left\n# @octocat <img>` tail",
        "prefix `left\n@octocat <img>` tail",
        "lead\n\n```text\n@octocat <img>\n```",
    ] {
        let once = prose(source);
        assert_eq!(prose(&once), once, "{source:?}");
    }
}

/// RIPR-SPEC-0025: link destinations and titles are syntax, not prose.
#[test]
fn given_link_destinations_when_prose_is_neutralized_then_values_are_preserved() {
    for source in [
        "[link](<https://example.test>)",
        "[**link**](<https://example.test/@owner>)",
        "[link](https://example.test/@owner)",
        "[a\\]](<https://example.test/a`b> \"title <x> @owner\")",
        "[](<https://example.test>)",
        "[link][ref]\n\n[ref]: <https://example.test/@owner> \"title <x>\"",
        "[link][r\\]ef]\n\n[r\\]ef]: <https://example.test>",
    ] {
        assert_eq!(prose(source), source, "{source:?}");
    }
}

/// RIPR-SPEC-0025: preserving destinations must not protect visible labels.
#[test]
fn given_link_labels_when_prose_is_neutralized_then_only_visible_text_is_escaped() {
    for (source, expected) in [
        (
            "[**@octocat** <img src=x>](<https://example.test/@owner>)",
            "[**@\u{2060}octocat** &lt;img src=x>](<https://example.test/@owner>)",
        ),
        (
            "[`@octocat <img src=x>`](<https://example.test>)",
            "[`@octocat <img src=x>`](<https://example.test>)",
        ),
        (
            "[@octocat]\n\n[@octocat]: <https://example.test/@owner>",
            "[@\u{2060}octocat]\n\n[@\u{2060}octocat]: <https://example.test/@owner>",
        ),
        (
            "<https://example.test/@octocat>",
            "&lt;https://example.test/@\u{2060}octocat>",
        ),
        (
            "[broken](<@octocat <img src=x>>)",
            "[broken](&lt;@\u{2060}octocat &lt;img src=x>>)",
        ),
        // The outer spelling is not a link when the image text already
        // contains a link; the trailing HTML must remain ordinary prose.
        (
            "[outer ![[inner](<inside>)](image)](<outside>)",
            "[outer ![[inner](<inside>)](image)](&lt;outside>)",
        ),
    ] {
        let rendered = prose(source);
        assert_eq!(rendered, expected, "{source:?}");
        assert_eq!(prose(&rendered), rendered);
    }
}

/// RIPR-SPEC-0025: hidden reference labels must match visible code labels.
#[test]
fn given_reference_code_labels_when_neutralized_then_links_still_resolve() {
    use pulldown_cmark::{Event, Options, Parser, Tag};

    for label in ["`code`", "`@octocat`", "`<img src=x>`", "``a`b``"] {
        for usage in [
            format!("[{label}]"),
            format!("[{label}][]"),
            format!("[**shown**][{label}]"),
        ] {
            let source =
                format!("{usage}\n\n[{label}]: <https://example.test/@owner> \"title <x>\"");
            let rendered = prose(&source);
            assert_eq!(rendered, source);
            assert_eq!(prose(&rendered), rendered);
            let links = Parser::new_ext(&rendered, Options::ENABLE_TABLES)
                .filter_map(|event| match event {
                    Event::Start(Tag::Link {
                        dest_url, title, ..
                    }) => Some((dest_url.to_string(), title.to_string())),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(
                links,
                vec![(
                    "https://example.test/@owner".to_string(),
                    "title <x>".to_string()
                )]
            );
        }
    }
}

/// RIPR-SPEC-0025: code in reference identifiers must not shelter prose.
#[test]
fn given_reference_label_prose_when_neutralized_then_matching_and_safety_hold() {
    use pulldown_cmark::{Event, Options, Parser, Tag};

    for label in [
        "**@octocat**",
        "\\`@octocat\\`",
        "`code` @octocat <img>",
        "`unclosed @octocat",
    ] {
        for usage in [
            format!("[{label}]"),
            format!("[{label}][]"),
            format!("[**@octocat**][{label}]"),
        ] {
            let source = format!("{usage}\n\n[{label}]: <https://example.test>");
            let rendered = prose(&source);
            assert_eq!(prose(&rendered), rendered);
            let mut links = 0;
            for event in Parser::new_ext(&rendered, Options::ENABLE_TABLES) {
                match event {
                    Event::Start(Tag::Link { dest_url, .. }) => {
                        assert_eq!(dest_url.as_ref(), "https://example.test");
                        links += 1;
                    }
                    Event::Html(html) | Event::InlineHtml(html) => {
                        assert!(html.is_empty(), "raw HTML: {rendered}")
                    }
                    Event::Text(text) => {
                        assert!(!text.contains("@octocat"), "live mention: {rendered}")
                    }
                    _ => {}
                }
            }
            assert_eq!(links, 1, "{source:?} -> {rendered:?}");
        }
    }
    for source in [
        "[@octocat <img>]",
        "[label]\n\n[label]: <bad <img>> @octocat",
    ] {
        let rendered = prose(source);
        assert_eq!(prose(&rendered), rendered);
        assert!(!rendered.contains("@octocat"));
        assert!(
            !Parser::new_ext(&rendered, Options::ENABLE_TABLES).any(|event| matches!(
                event,
                Event::Start(Tag::Link { .. }) | Event::Html(_) | Event::InlineHtml(_)
            ))
        );
    }
}

/// RIPR-SPEC-0025: definitions shared by links and images must stay usable.
#[test]
fn given_reference_images_when_code_labels_are_preserved_then_existing_images_still_resolve() {
    use pulldown_cmark::{Event, Options, Parser, Tag};

    for usage in [
        "![shown][`code`]",
        "[![shown][`code`]](https://outer.test)",
        "[![shown][`code`]][`code`]",
        "![![shown][`code`]][`code`]",
        "![][`code`]",
    ] {
        let source = format!("{usage}\n\n[`code`]: <https://example.test>");
        let rendered = prose(&source);
        assert_eq!(rendered, source, "{usage}");
        assert_eq!(prose(&rendered), rendered);
        let images = Parser::new_ext(&rendered, Options::ENABLE_TABLES)
            .filter_map(|event| match event {
                Event::Start(Tag::Image { dest_url, .. }) => Some(dest_url.to_string()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!images.is_empty());
        assert!(images.iter().all(|url| url == "https://example.test"));
    }
}

#[test]
fn inline_and_table_prose_stay_on_one_line_and_in_one_cell() {
    assert_eq!(inline_prose("a\r\n# b\n@c"), "a # b @\u{2060}c");
    assert_eq!(table_cell_text("a | @b\n<i>"), "a \\| @\u{2060}b &lt;i>");
    assert_eq!(
        inline_prose_literal("*a* [l](u) `*k*` snake_case"),
        "\\*a\\* \\[l\\](u) `*k*` snake\\_case"
    );
}

const MIXED_BACKTICK_CASES: &[&str] = &[
    "gap [x](a`b) <b>bold</b> then `end` is invalid",
    "gap [x](u \"a`b\") <b>bold</b> then `end` is invalid",
    "gap <http://a`b> <b>bold</b> then `end` is invalid",
    "gap [x](a`b) @octocat then `end` is invalid",
    "[x](a`b) @octocat <b>bold</b> `end` and `<i>` too",
    "[x](a`b) <b>bold</b> ``end`` then `more` and `x",
    // Text that would start a block at line start stays inline.
    "# [x](a`b) <b>h</b> `end`",
    "> [x](a`b) @octocat `end`",
    "1. [x](a`b) <i>i</i> `end`",
    "- [x](a`b) <b>b</b> `end`",
    "    [x](a`b) <b>b</b> `end`",
    "[r]: a`b <b>b</b> `end`",
    "[x][r] `a`b <b>b</b> `end`",
];

type Helper = fn(&str) -> String;

/// Raw HTML events and live mentions in the parsed rendering of `rendered`.
fn live_html_and_mentions(rendered: &str) -> (Vec<String>, Vec<String>) {
    use pulldown_cmark::{Event, Parser};
    let mut html = Vec::new();
    let mut mentions = Vec::new();
    for event in Parser::new_ext(rendered, pulldown_cmark::Options::ENABLE_TABLES) {
        match event {
            Event::Html(raw) | Event::InlineHtml(raw) => html.push(raw.to_string()),
            Event::Text(text) => {
                let chars: Vec<char> = text.chars().collect();
                for (index, ch) in chars.iter().enumerate() {
                    let next = chars.get(index + 1);
                    if *ch == '@' && next.is_some_and(|c| c.is_ascii_alphanumeric()) {
                        mentions.push(text.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    (html, mentions)
}

#[test]
fn single_line_prose_keeps_only_parser_confirmed_code_spans() {
    let helpers: [(&str, Helper); 3] = [
        ("inline_prose", inline_prose),
        ("inline_prose_literal", inline_prose_literal),
        ("table_cell_text", table_cell_text),
    ];
    for (name, helper) in helpers {
        for input in MIXED_BACKTICK_CASES {
            let once = helper(input);
            let (html, mentions) = live_html_and_mentions(&once);
            assert!(html.is_empty(), "{name} left raw HTML {html:?}: {once}");
            assert!(mentions.is_empty(), "{name} left a mention: {once}");
            assert_eq!(helper(&once), once, "{name} is not idempotent for {input}");
        }
        let repro = helper(MIXED_BACKTICK_CASES[0]);
        assert!(repro.contains("&lt;b>bold&lt;/b>"), "{name}: {repro}");
    }
}

#[test]
fn single_line_prose_keeps_a_genuine_code_span_verbatim() {
    for helper in [inline_prose, inline_prose_literal, table_cell_text] {
        assert_eq!(helper("use `<b>` here"), "use `<b>` here");
        assert_eq!(helper("`@user` and ``a`b``"), "`@user` and ``a`b``");
    }
}

#[test]
fn single_line_prose_maps_code_spans_after_multibyte_text() {
    // Parser offsets are bytes; multibyte text before and between spans
    // must not shift which bytes are copied verbatim.
    let input = "é ✓ <b> `<i>` 日本 @octocat `@u` end";
    let expected = "é ✓ &lt;b> `<i>` 日本 @\u{2060}octocat `@u` end";
    for helper in [inline_prose, inline_prose_literal, table_cell_text] {
        let once = helper(input);
        assert_eq!(once, expected);
        assert_eq!(helper(&once), once);
    }
}

#[test]
fn table_cell_text_escapes_a_pipe_inside_a_code_span() {
    // GFM splits table cells before inline parsing, so a raw `|` inside a
    // code span would still end the cell; `\|` renders as `|` in the code.
    let cell = table_cell_text("run `a|b` then a|b");
    assert_eq!(cell, "run `a\\|b` then a\\|b");
    let table = format!("| h |\n| --- |\n| {cell} |\n");
    let codes = pulldown_cmark::Parser::new_ext(&table, pulldown_cmark::Options::ENABLE_TABLES)
        .filter_map(|event| match event {
            pulldown_cmark::Event::Code(code) => Some(code.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(codes, vec!["a|b".to_owned()]);
}

#[test]
fn markdown_text_escapes_backslashes() {
    assert_eq!(markdown_text("a\\b"), "a\\\\b");
    assert_eq!(markdown_text("no backslash"), "no backslash");
}

#[test]
fn render_string_section_lists_values_or_none() {
    let mut out = String::new();
    render_string_section(&mut out, "Example", &[]);
    assert_eq!(out, "\n## Example\n\n- none\n");

    let mut out = String::new();
    render_string_section(&mut out, "Example", &["a\\b".to_string()]);
    assert_eq!(out, "\n## Example\n\n- a\\\\b\n");
}

#[test]
fn powershell_command_rebuilds_control_arguments_as_one_expression() {
    // `shell_arg` spells control characters as `"$(printf '\033')"`; the
    // translation rebuilds the same argument as one parenthesized string
    // expression (#6309).
    assert_eq!(
        powershell_command("ripr explain --root 'esc'\"$(printf '\\033')\"'dir' --base main")
            .as_deref(),
        Some("ripr explain --root ('' + 'esc' + [char]0x1b + 'dir') --base main")
    );
    // Multi-byte bidi characters decode from their UTF-8 octets, a leading
    // control character keeps the concatenation string-typed, and an
    // apostrophe inside a run doubles.
    assert_eq!(
        powershell_command("ripr x \"$(printf '\\342\\200\\256')\"'it'\\''s'").as_deref(),
        Some("ripr x ('' + [char]0x202e + 'it''s')")
    );
}

#[test]
fn powershell_command_rebuilds_several_and_awkward_control_arguments() {
    // Two control arguments, a non-BMP character, a typographic quote, and
    // literal `$`/backtick text all survive as separate exact expressions.
    assert_eq!(
        powershell_command(
            "ripr x \"$(printf '\\033')\"'a' \"$(printf '\\360\\237\\230\\200')\"'it\u{2019}s $(calc) `x'"
        )
        .as_deref(),
        Some(
            "ripr x ('' + [char]0x1b + 'a') ('' + [char]::ConvertFromUtf32(0x1f600) + 'it\u{2019}\u{2019}s $(calc) `x')"
        )
    );
    // User text equal to the lifting placeholder withholds rather than
    // being substituted.
    assert_eq!(
        powershell_command("ripr x RIPRCONTROLARG0X \"$(printf '\\033')\"'a'"),
        None
    );
}

#[test]
fn powershell_command_withholds_control_arguments_it_cannot_rebuild_exactly() {
    for command in [
        // program position, with or without leading whitespace
        "\"$(printf '\\033')\"ripr x",
        "  'ab'\"$(printf '\\033')\"'cd.exe' --help",
        // not an octal escape
        "ripr x 'a'\"$(printf '%s' x)\"'b'",
        // invalid UTF-8
        "ripr x \"$(printf '\\377')\"",
        // a control argument as the redirect target
        "ripr x > 'out'\"$(printf '\\033')\"'.json'",
        // trailing junk after a segment
        "ripr x \"$(printf '\\033')\"y",
    ] {
        assert_eq!(powershell_command(command), None, "{command}");
    }
}

/// #12217: pilot's seam-limited snapshot commands start with
/// `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0`, which cmd.exe cannot run. The Windows
/// disclosure must say so and give the cmd.exe route instead of promising
/// that every command without a PowerShell form runs unchanged there.
#[test]
fn windows_disclosure_routes_an_env_prefixed_command_away_from_cmd_exe() {
    let windows = COMMAND_SHELL_DISCLOSURE_WINDOWS;
    assert!(
        windows.contains("begins with a `NAME=value` environment assignment")
            && windows.contains("is Bash syntax only")
            && windows.contains("cmd.exe rejects it")
            && windows.contains("`set NAME=value` on its own line"),
        "{windows}"
    );
    // The Bash variant already says cmd.exe is unsupported; it must not
    // grow a cmd.exe route it does not honor.
    assert!(COMMAND_SHELL_DISCLOSURE.contains("cmd.exe is not supported"));
    assert!(!COMMAND_SHELL_DISCLOSURE.contains("set NAME=value"));
}

/// #13242: the `ripr status` default poll note is one line on both hosts,
/// keeps the host shell boundary claim the status tests pin, and names
/// the `-v`/`--verbose` route back to the full disclosure.
#[test]
fn status_poll_shell_note_is_one_line_and_keeps_the_boundary_claim() {
    for windows_host in [true, false] {
        let note = status_poll_shell_note(windows_host);
        assert!(!note.trim_end().contains('\n'), "one line: {note}");
        assert!(
            note.contains("`-v`/`--verbose`"),
            "route to the full disclosure: {note}"
        );
        if windows_host {
            assert!(note.contains("Windows console"), "{note}");
        } else {
            assert!(note.contains("cmd.exe is not supported."), "{note}");
        }
        // Materially smaller than the essay it replaces (at least 3x on
        // both hosts; the Bash essay is already the shorter one).
        let essay = if windows_host {
            COMMAND_SHELL_DISCLOSURE_WINDOWS
        } else {
            COMMAND_SHELL_DISCLOSURE
        };
        assert!(
            note.len() * 3 < essay.len(),
            "poll note must be a small fraction of the essay: {} vs {}",
            note.len(),
            essay.len()
        );
    }
}

/// #13242: `-v`/`--verbose` restores the legacy disclosure bytes exactly
/// (full essay for a command with a second form, the short note for one
/// that runs unchanged); the default demotes both to the one-line note.
/// Host is a parameter so both hosts pin on any machine.
#[test]
fn agent_status_shell_disclosure_verbose_restores_legacy_bytes() {
    for windows_host in [true, false] {
        let full = if windows_host {
            COMMAND_SHELL_DISCLOSURE_WINDOWS
        } else {
            COMMAND_SHELL_DISCLOSURE
        };
        let short = if windows_host {
            COMMAND_SHELL_DISCLOSURE_WINDOWS
        } else {
            "This command is written for Bash and runs unchanged in PowerShell. cmd.exe is not supported.\n\n"
        };
        assert_eq!(
            agent_status_shell_disclosure(false, windows_host, true),
            full
        );
        assert_eq!(
            agent_status_shell_disclosure(true, windows_host, true),
            short
        );
        assert_eq!(
            agent_status_shell_disclosure(false, windows_host, false),
            status_poll_shell_note(windows_host)
        );
        assert_eq!(
            agent_status_shell_disclosure(true, windows_host, false),
            status_poll_shell_note(windows_host)
        );
    }
}

#[test]
fn powershell_command_scopes_a_leading_environment_assignment() {
    let line = powershell_command("RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 ripr check --root .")
        .unwrap_or_default();
    assert_eq!(
        line,
        "$riprPriorEnv = $env:RIPR_REPO_EXPOSURE_SEAM_LIMIT; $env:RIPR_REPO_EXPOSURE_SEAM_LIMIT = '0'; try { ripr check --root . } finally { $env:RIPR_REPO_EXPOSURE_SEAM_LIMIT = $riprPriorEnv }"
    );
    // A quoted or expanding value is not guessed at.
    for command in [
        "RIPR_X='a b' ripr check",
        "RIPR_X=$HOME ripr check",
        "lower=0 ripr check",
    ] {
        assert_eq!(powershell_command(command), None, "{command}");
    }
}

#[test]
fn powershell_command_handles_unredirected_quoted_and_unicode_commands() {
    assert_eq!(
        powershell_command("ripr check --root 'a > b'"),
        Some("ripr check --root 'a > b'".to_string())
    );
    assert_eq!(
        powershell_command("ripr check --root 'café' > 'résumé.json'"),
        Some("$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((ripr check --root 'café') | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('résumé.json'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }".to_string())
    );
}

#[test]
fn powershell_command_preserves_quoted_redirect_tokens_without_a_write() {
    for command in [
        "cargo test \"a > b\"",
        "cargo test \"owner's > case\"",
        "cargo test 'a \" > b'",
        "cargo test \"résumé > café\"",
    ] {
        assert_eq!(powershell_command(command).as_deref(), Some(command));
    }
}

#[test]
fn powershell_command_finds_real_redirect_after_double_quoted_argument() {
    assert_eq!(
        powershell_command("ripr check --root \"café > owner's repo\" > 'résumé.json'"),
        Some("$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((ripr check --root \"café > owner's repo\") | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('résumé.json'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }".to_string())
    );
}

#[test]
fn powershell_command_keeps_double_quote_literal_inside_single_quotes() {
    assert_eq!(
        powershell_command("cargo test 'a \" > b' > evidence.txt"),
        Some("$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((cargo test 'a \" > b') | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('evidence.txt'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }".to_string())
    );
}

/// #3625 review (CWE-78): bash treats `\$` inside double quotes as
/// literal data, but PowerShell evaluates `$(...)` as a subexpression —
/// the same pasted text changes meaning across shells, so a
/// double-quoted backslash under-emits to bash-only.
#[test]
fn powershell_command_rejects_double_quoted_backslash_escapes() {
    assert_eq!(
        powershell_command("echo \"\\$(Write-Output injected)\""),
        None
    );
    // Bash-form text (windows_form = false): the blanket #3625 withhold
    // is unchanged on every host, pinned through the pure core.
    assert!(has_unsupported_shell_syntax_for(
        r#"echo "a\b""#,
        false,
        false
    ));
    // Windows console form (windows_form = true): a literal path
    // separator translates, because the running host renders this text
    // and PowerShell reads the token the same way.
    assert!(!has_unsupported_shell_syntax_for(
        r#"echo "a\b""#,
        false,
        true
    ));
    assert_eq!(
        powershell_command("echo \"a\\b\""),
        if cfg!(windows) {
            Some("echo \"a\\b\"".to_string())
        } else {
            None
        }
    );
}

/// #8152 review: on Windows the renderer double-quotes spaced paths whose
/// backslashes are literal separators, and the redirect twin must stay
/// available — withholding it sent Windows readers to a raw `>` paste,
/// which Windows PowerShell 5.1 writes as UTF-16 that the JSON consumer
/// rejects. The twin keeps the double-quoted target as-is (PowerShell
/// parses it natively) instead of wrapping the quotes into the path.
#[test]
fn powershell_command_translates_windows_form_redirect_with_backslash_target() -> Result<(), String>
{
    let spaced_root = format!("C:{}work{}space{}repo", '\\', '\\', '\\');
    let before_json = format!("{spaced_root}{}before.json", '\\');
    let windows_command = format!(
        "ripr check --root \"{spaced_root}\" --format repo-exposure-json > \"{before_json}\""
    );
    assert!(!has_unsupported_shell_syntax_for(
        &windows_command,
        false,
        true
    ));
    let translated = powershell_command_for(&windows_command, true)
        .ok_or_else(|| "Windows redirect form must translate to the guarded write".to_string())?;
    let expected_write = format!(
        "WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath(\"{before_json}\")"
    );
    if !translated.contains(&expected_write) {
        return Err(format!(
            "double-quoted redirect target must pass through unchanged: {translated}"
        ));
    }
    if !translated.contains("throw \"ripr exited with code $LASTEXITCODE\"") {
        return Err(format!(
            "guarded write must keep its fail-loud exit path: {translated}"
        ));
    }
    // The same text is bash form off Windows and keeps its conservative
    // withhold there.
    assert!(has_unsupported_shell_syntax_for(
        &windows_command,
        false,
        false
    ));
    // A doubled trailing separator (the renderer's escape for a path
    // ending in `\`) passes through and is un-doubled by the native argv
    // parser at run time.
    let trailing = format!(
        "ripr check --root \"C:{}repo{}{}\" > out.json",
        '\\', '\\', '\\'
    );
    assert!(!has_unsupported_shell_syntax_for(&trailing, false, true));
    // An odd backslash run before a quote is an argv-escaped quote the
    // shells read differently: withhold in the Windows form too.
    assert!(has_unsupported_shell_syntax_for(
        r#"ripr check --root "a\"b""#,
        false,
        true
    ));
    // `$` and backtick inside double quotes expand in PowerShell: withheld
    // in both forms.
    assert!(has_unsupported_shell_syntax_for(
        "ripr check --root \"$(whoami)\"",
        false,
        true
    ));
    assert!(has_unsupported_shell_syntax_for(
        "ripr check --root \"a`$b\"",
        false,
        true
    ));
    Ok(())
}

/// #8260: the public Windows quoting producer (`shell_arg_for(..., true)`)
/// double-quotes a path whose component boundary is apostrophe, separator,
/// apostrophes (`stores\repo'\''child` = `stores` / `repo'` / `''child`).
/// A global `'\\''` → `''` rewrite before translation dropped that
/// separator. Host is passed explicitly so Linux CI covers the Windows form.
#[test]
fn powershell_command_preserves_windows_quoted_separator_adjacent_to_apostrophes()
-> Result<(), String> {
    use crate::agent::loop_commands::shell_arg_for;

    let path = format!("stores{}repo'{}''child", '\\', '\\');
    let quoted = shell_arg_for(&path, true);
    assert_eq!(quoted, format!("\"{path}\""));
    if !quoted.contains("'\\''") {
        return Err(format!(
            "public Windows producer must emit the four-character sequence the translator rewrote globally: {quoted}"
        ));
    }

    let command = format!(
        "ripr agent repair --root . --store {quoted} --seam-id from-receipt --phase before"
    );
    let translated = powershell_command_for(&command, true)
        .ok_or_else(|| format!("Windows console form must stay translatable: {command}"))?;
    if !translated.contains(&path) {
        return Err(format!(
            "original store path including the separator must survive translation: {translated}"
        ));
    }
    let dropped = format!("stores{}repo''child", '\\');
    if translated.contains(&dropped) {
        return Err(format!(
            "unconditional '\\'' rewrite dropped the directory separator: {translated}"
        ));
    }

    let apostrophe_only = shell_arg_for("it's", true);
    assert_eq!(apostrophe_only, "\"it's\"");
    let apostrophe_translated =
        powershell_command_for(&format!("ripr x --store {apostrophe_only}"), true)
            .ok_or_else(|| "apostrophe-only Windows form must stay translatable".to_string())?;
    if !apostrophe_translated.contains("it's") {
        return Err(format!(
            "apostrophe-only path must survive translation: {apostrophe_translated}"
        ));
    }

    let separator_only = format!("stores{}repo{}child", '\\', '\\');
    let separator_quoted = shell_arg_for(&separator_only, true);
    assert_eq!(separator_quoted, format!("\"{separator_only}\""));
    let separator_translated =
        powershell_command_for(&format!("ripr x --store {separator_quoted}"), true)
            .ok_or_else(|| "separator-only Windows form must stay translatable".to_string())?;
    if !separator_translated.contains(&separator_only) {
        return Err(format!(
            "separator-only path must survive translation: {separator_translated}"
        ));
    }

    // Windows still emits the Bash close-escape-reopen form for `$`
    // values; that conversion must keep working.
    let dollar = shell_arg_for("it's $100", true);
    assert_eq!(dollar, "'it'\\''s $100'");
    assert_eq!(
        powershell_command_for(&format!("ripr x --store {dollar}"), true).as_deref(),
        Some("ripr x --store 'it''s $100'")
    );

    // Mixed: convert the Bash idiom outside quotes and keep the Windows
    // double-quoted separator.
    let mixed = format!("ripr x --gap {dollar} --store {quoted}");
    let mixed_translated = powershell_command_for(&mixed, true)
        .ok_or_else(|| format!("mixed Windows form must stay translatable: {mixed}"))?;
    if !mixed_translated.contains("'it''s $100'") {
        return Err(format!(
            "Bash apostrophe idiom must still convert outside double quotes: {mixed_translated}"
        ));
    }
    if !mixed_translated.contains(&path) {
        return Err(format!(
            "mixed command dropped the Windows store path: {mixed_translated}"
        ));
    }
    if mixed_translated.contains(&dropped) {
        return Err(format!(
            "mixed command dropped the directory separator: {mixed_translated}"
        ));
    }
    Ok(())
}

/// The PowerShell single-quote round-trip: bash's close-escape-reopen idiom
/// (`'\''`) is rewritten to PowerShell's doubled quote (`''`), and
/// PowerShell reads `it''s` back as the original bytes `it's`. An embedded
/// quote left as `'\''` would be a syntax error at the copy site.
#[test]
fn powershell_command_round_trips_embedded_quotes_through_doubling() {
    let bash = "ripr receipt write --gap 'it'\\''s'";
    assert_eq!(
        powershell_command(bash),
        Some("ripr receipt write --gap 'it''s'".to_string())
    );
    // A bare escaped apostrophe outside the idiom is one Bash argument
    // (`a'b`) but an unmatched quote in PowerShell: withhold it.
    assert_eq!(powershell_command("cargo test a\\'b"), None);
    assert_eq!(powershell_command("cargo test 'a'\\'b"), None);
    // A quoted `>` inside an argument must not be mistaken for a redirect.
    assert_eq!(
        powershell_command("ripr receipt write --gap 'gap > file'"),
        Some("ripr receipt write --gap 'gap > file'".to_string())
    );
}

/// A quoted program path in command position needs the call operator:
/// PowerShell reads a bare quoted string as a string expression, so the
/// translated line would echo the path and exit 0 without executing
/// anything (native proof, #1672). Unquoted program names invoke
/// directly and keep the line unchanged.
#[test]
fn powershell_command_invokes_quoted_program_paths_with_call_operator() {
    assert_eq!(
        powershell_command("'my tools\\recorder.exe' --gap 'it''s'"),
        Some("& 'my tools\\recorder.exe' --gap 'it''s'".to_string())
    );
    assert_eq!(
        powershell_command("'my tools\\recorder.exe' --gap > 'out\\after.json'"),
        Some("$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((& 'my tools\\recorder.exe' --gap) | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('out\\after.json'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }".to_string())
    );
    assert_eq!(
        powershell_command("cargo test --gap"),
        Some("cargo test --gap".to_string())
    );
    // Leading whitespace does not hide the quoted program: the operator
    // still applies and the spacing is preserved.
    assert_eq!(
        powershell_command("  'my tools\\recorder.exe' --gap"),
        Some("&   'my tools\\recorder.exe' --gap".to_string())
    );
}

/// PowerShell parses method-call arguments in expression mode, where a
/// bare path like `target/ripr/out.json` is a parse error before anything
/// runs (PR #3617 review, gemini HIGH + codex P1): the redirect target
/// must arrive as a quoted literal even when the bash form left it
/// unquoted. This is the default pilot path shape.
#[test]
fn powershell_command_quotes_the_default_unquoted_redirect_target() {
    assert_eq!(
        powershell_command(
            "ripr check --root . --mode draft --format repo-exposure-json > target/ripr/pilot/after.repo-exposure.json"
        ),
        Some("$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((ripr check --root . --mode draft --format repo-exposure-json) | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('target/ripr/pilot/after.repo-exposure.json'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }".to_string())
    );
}

/// An embedded quote in an unwrapped target must survive the literal: the
/// wrapper doubles it. A target the bash form already single-quoted passes
/// through with its interior `''` doubling intact.
#[test]
fn powershell_command_redirect_target_escapes_embedded_quotes() {
    // An unbalanced quote withholds: the bash form is malformed there
    // (the `'` opens a quote that never closes), so there is no honest
    // line to translate — the caller discloses instead.
    assert_eq!(powershell_command("ripr check --root . > it's.json"), None);
    assert_eq!(
        powershell_command("ripr check --root . > 'it'\\''s.json'"),
        Some("$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((ripr check --root .) | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('it''s.json'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }".to_string())
    );
}

/// Fail-closed shell-expansion guards: forms PowerShell would read
/// differently never ship a translated line. Quoted forms stay data and
/// keep translating.
#[test]
fn powershell_command_withholds_shell_expansion_forms() {
    for command in [
        "ripr check {a,b}",
        "ripr check (echo literal)",
        "ripr check @missing",
        "ripr check --% data",
        "ripr check KEY=value",
        "ripr check --root ~/report",
        "ripr check ~",
        "ripr check # diagnostic",
        "ripr check $HOME",
        "cargo test \"prefix $HOME suffix\"",
        "cargo test \"$HOME\"",
        "ripr check *.rs",
        "ripr check a?b",
        "ripr check 2>err.json",
        "ripr check a>b.json",
        "ripr check > first.json > second.json",
        "ripr check !important",
    ] {
        assert_eq!(
            powershell_command(command),
            None,
            "must withhold {command:?}"
        );
    }
    // Quoted expansion characters are argument data, not shell syntax.
    for command in [
        "cargo test '{a,b}'",
        "cargo test '(echo literal)'",
        "ripr receipt write --gap 'a;b'",
        "cargo test '$HOME'",
    ] {
        assert!(
            powershell_command(command).is_some(),
            "must translate quoted data {command:?}"
        );
    }
}

/// The artifact write must sit inside the success branch, and a nonzero
/// invocation must abort without publishing it (PR #3625 review, codex
/// P1): without the guard, a nonzero `ripr` exit still published the
/// artifact and exited 0, so a failed step advanced as if it had
/// completed. The failure surfaces as `throw`, not `exit` (PR #3625
/// follow-up review): `throw` aborts a pasted or scripted block — in a
/// composed fence a failed snapshot stops the sequence before its outcome
/// command — while leaving an interactive session open, where `exit`
/// would close the reader's shell. String-pinned here; the native
/// execution of the guard is covered by
/// `powershell_translation_preserves_native_argv_and_artifact_bytes`.
#[test]
fn powershell_command_guard_only_writes_the_artifact_on_success() -> Result<(), String> {
    let line = powershell_command(
        "ripr agent packet --root . --json > target/ripr/workflow/agent-packet.json",
    )
    .ok_or_else(|| "simple command must translate".to_string())?;
    // The write is textually inside the success branch, and the failure
    // branch throws with the invocation's exit status instead of exiting.
    assert!(
        line.contains(
            "if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('target/ripr/workflow/agent-packet.json'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) }"
        ),
        "write must be guarded by the success branch:\n{line}"
    );
    assert!(
        line.ends_with("} else { throw \"ripr exited with code $LASTEXITCODE\" }"),
        "failure must abort the block with throw, preserving the session:\n{line}"
    );
    assert!(
        !line.contains("exit $LASTEXITCODE"),
        "exit would terminate an interactive session:\n{line}"
    );
    assert!(
        !line.contains("WriteAllText")
            || line.contains("if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText("),
        "no unguarded WriteAllText may appear:\n{line}"
    );
    Ok(())
}

/// The redirect write must restore LF bytes before writing (issue #3966):
/// `Out-String` reflows captured producer stdout to CRLF, which rewrote
/// every byte of a pasted snapshot and broke `agent verify` content
/// commitments, while the bash `>` form preserves bytes. Producers emit
/// LF-only stdout, so collapsing CRLF pairs restores the exact producer
/// bytes. String-pinned here; the executed proof lives in the #3937
/// native PowerShell packet (V1 row on the fixed template).
#[test]
fn powershell_command_redirect_write_restores_lf_bytes() -> Result<(), String> {
    let line = powershell_command("ripr check --root . --json > out.json")
        .ok_or_else(|| "simple redirect must translate".to_string())?;
    if !line.contains("$ripr.Replace(\"`r`n\", \"`n\")") {
        return Err(format!(
            "redirect write must collapse Out-String CRLF reflow back to LF:\n{line}"
        ));
    }
    Ok(())
}

/// Compound bash commands have no honest PowerShell translation: they must
/// return [`None`] so the caller under-emits (bash form plus a disclosure)
/// instead of shipping an invalid or semantically different line (PR
/// #3625 review, devin BUG). A single `|` or `&` is as compound as its
/// doubled form (PR #3625 review round 3, coderabbit), and input
/// redirection `<` is included: PowerShell defines no `<` operator, so it
/// would be a parse error at the copy site. Backslash escapes outside
/// quotes under-emit too: PowerShell does not treat backslash as an
/// escape, so `echo a\;b` would execute `b` as a separate command — only
/// the `'\''` idiom's `\'` keeps translating. Quoted separators stay
/// simple: `;` inside a single-quoted token is data, and `&&` inside a
/// double-quoted token is data.
#[test]
fn powershell_command_rejects_compound_commands() {
    assert_eq!(powershell_command("cmd1 && cmd2"), None);
    assert_eq!(powershell_command("cmd1 || cmd2"), None);
    assert_eq!(powershell_command("cmd1 & cmd2"), None);
    assert_eq!(powershell_command("cargo test | tee evidence.txt"), None);
    assert_eq!(powershell_command("cmd1; cmd2"), None);
    assert_eq!(powershell_command("cmd1 <<EOF"), None);
    assert_eq!(powershell_command("ripr check --diff < input.json"), None);
    assert_eq!(powershell_command("cmd1 <input.json"), None);
    assert_eq!(powershell_command(r"echo a\;b"), None);
    assert_eq!(powershell_command("cmd1 $(whoami)"), None);
    assert_eq!(powershell_command("cmd1 `whoami`"), None);
    assert_eq!(
        powershell_command("ripr receipt write --gap 'a;b'"),
        Some("ripr receipt write --gap 'a;b'".to_string())
    );
    assert_eq!(
        powershell_command("cargo test \"a && b\""),
        Some("cargo test \"a && b\"".to_string())
    );
    // The `'\''` idiom keeps translating: its `\'` is quoting, not a
    // compound escape.
    assert_eq!(
        powershell_command("ripr receipt write --gap 'it'\\''s'"),
        Some("ripr receipt write --gap 'it''s'".to_string())
    );
}

/// A bare line separator is not an argv character: it can delimit a
/// second command, including after the first command's redirect target.
#[test]
fn powershell_command_rejects_unquoted_line_separators() {
    for separator in ["\n", "\r\n", "\r"] {
        for command in [
            format!("cargo test{separator}ripr check"),
            format!("cargo test{separator}ripr check > after.json"),
            format!("ripr check > after.json{separator}cargo test"),
            format!("cargo test \"owner's case\"{separator}ripr check"),
            format!("ripr check --root 'café'{separator}cargo test"),
        ] {
            assert_eq!(
                powershell_command(&command),
                None,
                "must withhold a compound translation: {command:?}"
            );
        }
    }
}

/// Newlines inside either supported quote form are literal argument data,
/// not command boundaries; rejecting every multiline string is too broad.
#[test]
fn powershell_command_preserves_quoted_line_separators() {
    for separator in ["\n", "\r\n", "\r"] {
        for command in [
            format!("cargo test 'first{separator}second'"),
            format!("cargo test \"first{separator}second\""),
            format!("cargo test \"owner's{separator}case\""),
            format!("cargo test 'a \"{separator}case'"),
        ] {
            let rendered = powershell_command(&command);
            assert_eq!(rendered.as_deref(), Some(command.as_str()));
        }
    }
}

/// Literal multiline data must not hide the real redirect that follows it.
#[test]
fn powershell_command_keeps_redirect_after_quoted_newline() {
    assert_eq!(
        powershell_command("ripr check --root 'café\nrepo' > 'résumé.json'"),
        Some("$riprEncoding = [Console]::OutputEncoding; try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false) } catch {}; try { $ripr = ((ripr check --root 'café\nrepo') | Out-String) } finally { try { [Console]::OutputEncoding = $riprEncoding } catch {} }; if ($LASTEXITCODE -eq 0) { [System.IO.File]::WriteAllText($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath('résumé.json'), $ripr.Replace(\"`r`n\", \"`n\"), [System.Text.UTF8Encoding]::new($false)) } else { throw \"ripr exited with code $LASTEXITCODE\" }".to_string())
    );
}

/// Benign argv recorder for the native Windows proof (#1672): writes each
/// received argument length-prefixed so the test compares bytes exactly,
/// prints one stdout marker, and exits with the `RIPR_EXIT_CODE` status
/// (default 0). No network, no credentials, no writes outside the
/// `RIPR_ARGV_RECORD` path. Compiled at test time with the same `rustc`
/// that runs the suite, into a disposable root.
const NATIVE_PROOF_RECORDER: &str = r#"use std::env;
use std::fs;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut out: Vec<u8> = Vec::new();
    for arg in env::args_os().skip(1) {
        let bytes = arg.as_encoded_bytes();
        out.extend_from_slice(bytes.len().to_string().as_bytes());
        out.push(b':');
        out.extend_from_slice(bytes);
        out.push(b'\n');
    }
    if let Ok(record) = env::var("RIPR_ARGV_RECORD") {
        if !record.is_empty() {
            fs::write(&record, &out).unwrap();
        }
    }
    println!("RECORDER_OK café —");
    let code: u8 = env::var("RIPR_EXIT_CODE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    ExitCode::from(code)
}
"#;

/// Exact stdout of [`NATIVE_PROOF_RECORDER`]: UTF-8 with non-ASCII text,
/// LF-terminated as `println!` writes it.
#[cfg(windows)]
const RECORDER_STDOUT: &[u8] = "RECORDER_OK café —\n".as_bytes();

/// Removes a native-proof root when the case ends, pass or fail, so
/// repeated runs do not accumulate compiled recorders under the temp dir.
struct RemoveOnDrop(std::path::PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Disposable root for one native-proof case. Unique per call (timestamp
/// plus pid) so parallel tests never share it.
fn native_proof_root(name: &str) -> Result<std::path::PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-pwsh-proof-{name}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("failed to create proof root: {error}"))?;
    Ok(dir)
}

/// Compile the recorder into the disposable root. A missing or broken
/// `rustc` fails the proof: without the fixture executable there is no
/// native observation to assert.
fn compile_native_proof_recorder(root: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let source = root.join("recorder.rs");
    std::fs::write(&source, NATIVE_PROOF_RECORDER)
        .map_err(|error| format!("failed to stage recorder source: {error}"))?;
    let exe = root.join("recorder.exe");
    let output = std::process::Command::new("rustc")
        .arg("--edition=2021")
        .arg("-O")
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .map_err(|error| format!("failed to spawn rustc for recorder: {error}"))?;
    if !output.status.success() || !exe.exists() {
        return Err(format!(
            "recorder did not compile: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(exe)
}

/// Resolve a `pwsh` instrument by actually running it. A missing
/// instrument fails the proof — it never passes through a skip (#1672).
fn resolve_pwsh(program: &str) -> Result<(), String> {
    match std::process::Command::new(program)
        .arg("--version")
        .output()
    {
        Ok(output) if output.status.success() => Ok(()),
        _ => Err(format!("{program} is not runnable")),
    }
}

/// The recorder source must stay compilable on every lane, including
/// lanes without `pwsh`: this guards the fixture against rot where the
/// native test itself cannot run.
#[test]
fn native_proof_recorder_source_compiles() -> Result<(), String> {
    let root = native_proof_root("compile")?;
    let _cleanup = RemoveOnDrop(root.clone());
    let exe = compile_native_proof_recorder(&root)?;
    assert!(exe.exists(), "recorder executable missing after compile");
    Ok(())
}

/// The instrument resolver must report an absent program instead of
/// passing silently.
#[test]
fn native_proof_pwsh_resolver_reports_absent_instrument() {
    assert!(resolve_pwsh("ripr-nonexistent-pwsh-probe").is_err());
}

#[cfg(windows)]
fn run_pwsh_line(
    line: &str,
    cwd: &std::path::Path,
    record: &std::path::Path,
    exit_code: &str,
) -> Result<std::process::Output, String> {
    std::process::Command::new("pwsh")
        .arg("-NoProfile")
        .arg("-Command")
        .arg(line)
        .current_dir(cwd)
        .env("RIPR_ARGV_RECORD", record)
        .env("RIPR_EXIT_CODE", exit_code)
        .output()
        .map_err(|error| format!("failed to spawn pwsh: {error}"))
}

#[cfg(windows)]
fn recorded_argv_matches(record: &std::path::Path, expected: &[&str]) -> Result<(), String> {
    let bytes =
        std::fs::read(record).map_err(|error| format!("failed to read argv record: {error}"))?;
    let mut want: Vec<u8> = Vec::new();
    for arg in expected {
        want.extend_from_slice(arg.len().to_string().as_bytes());
        want.push(b':');
        want.extend_from_slice(arg.as_bytes());
        want.push(b'\n');
    }
    if bytes != want {
        return Err(format!(
            "native argv mismatch: observed {bytes:?}, wanted {want:?}"
        ));
    }
    Ok(())
}

/// Native Windows proof (#1672): the translated lines are executed by a
/// real `pwsh`, not compared as strings. The bash input is built with the
/// production [`crate::agent::loop_commands::shell_arg`] renderer, the
/// translation comes from [`powershell_command`], and the oracle compares
/// observed argv/artifact bytes against semantic inputs — never against
/// translator-derived expectations.
#[cfg(windows)]
#[test]
fn powershell_translation_preserves_native_argv_and_artifact_bytes() -> Result<(), String> {
    use crate::agent::loop_commands::shell_arg;

    let root = native_proof_root("argv")?;
    let _cleanup = RemoveOnDrop(root.clone());
    let recorder = compile_native_proof_recorder(&root)?;
    resolve_pwsh("pwsh").map_err(|reason| {
        format!(
            "pwsh is required for the native proof and was not found ({reason}): \
                 failing closed instead of skipping"
        )
    })?;
    let recorder_arg = shell_arg(
        recorder
            .to_str()
            .ok_or_else(|| "recorder path is not UTF-8".to_string())?,
    );
    // Positive controls: spaces, apostrophe, Unicode, empty,
    // shell-special and control-character data plus one plain token.
    // The ESC/BEL/bidi argument is the `shell_arg` control-character form
    // (#6309): bash rebuilds it with `printf`, PowerShell with `[char]`.
    let args = [
        "--gap",
        "it's",
        "café",
        "",
        "--verify=x;y",
        "plain",
        "esc\u{1b}]0;x\u{7}\u{202e}it's\u{2019}end",
    ];
    let mut bash = recorder_arg.clone();
    for arg in args {
        bash.push(' ');
        bash.push_str(&shell_arg(arg));
    }
    let line = powershell_command(&bash)
        .ok_or_else(|| format!("supported invocation must translate: {bash}"))?;
    let record = root.join("argv.record");
    let output = run_pwsh_line(&line, &root, &record, "0")?;
    if !output.status.success() {
        return Err(format!(
            "translated invocation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    if !output
        .stdout
        .windows(b"RECORDER_OK".len())
        .any(|window| window == b"RECORDER_OK")
    {
        return Err("recorder stdout marker missing from pwsh output".to_string());
    }
    recorded_argv_matches(&record, &args)?;

    // Redirect control: the artifact carries the invocation's output
    // bytes as BOM-free UTF-8.
    let artifact = root.join("after.json");
    let redirect_bash = format!(
        "{bash} > {}",
        shell_arg(
            artifact
                .to_str()
                .ok_or_else(|| "artifact path is not UTF-8".to_string())?
        )
    );
    let redirect_line = powershell_command(&redirect_bash)
        .ok_or_else(|| format!("supported redirect must translate: {redirect_bash}"))?;
    let redirect_record = root.join("redirect.record");
    let redirect_output = run_pwsh_line(&redirect_line, &root, &redirect_record, "0")?;
    if !redirect_output.status.success() {
        return Err(format!(
            "translated redirect failed: {}",
            String::from_utf8_lossy(&redirect_output.stderr)
        ));
    }
    recorded_argv_matches(&redirect_record, &args)?;
    let artifact_bytes =
        std::fs::read(&artifact).map_err(|error| format!("failed to read artifact: {error}"))?;
    if artifact_bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err("artifact carries a UTF-8 BOM".to_string());
    }
    // Byte-exact: `Out-String` ends the captured line with CRLF, so this
    // fails if the `.Replace` LF normalization is dropped or altered.
    if artifact_bytes != RECORDER_STDOUT {
        return Err(format!(
            "artifact bytes {artifact_bytes:?} are not exactly the recorder's UTF-8 stdout"
        ));
    }

    // Encoding control: under the OEM console code page Windows
    // PowerShell 5.1 defaults to, the non-ASCII stdout bytes still reach
    // the artifact unchanged. The same line without the UTF-8 capture
    // statement must garble them, which proves this instrument can see
    // the misdecode rather than passing on a UTF-8 host.
    let oem = "[Console]::OutputEncoding = [System.Text.Encoding]::GetEncoding(437); ";
    // The trailing probe prints the session's encoding after the line,
    // so the capture must also have restored code page 437.
    let probe = "; [Console]::OutputEncoding.CodePage";
    let oem_output = run_pwsh_line(
        &format!("{oem}{redirect_line}{probe}"),
        &root,
        &redirect_record,
        "0",
    )?;
    if !oem_output.status.success() {
        return Err(format!(
            "translated redirect under code page 437 failed: {}",
            String::from_utf8_lossy(&oem_output.stderr)
        ));
    }
    if String::from_utf8_lossy(&oem_output.stdout).trim() != "437" {
        return Err(format!(
            "the capture left the session encoding changed: {:?}",
            String::from_utf8_lossy(&oem_output.stdout)
        ));
    }
    // A failing invocation throws inside the capture; `finally` must
    // still restore the session encoding.
    let failed_restore = run_pwsh_line(
        &format!("{oem}try {{ {redirect_line} }} catch {{}}{probe}"),
        &root,
        &redirect_record,
        "1",
    )?;
    if String::from_utf8_lossy(&failed_restore.stdout).trim() != "437" {
        return Err(format!(
            "a failing capture left the session encoding changed: {:?}",
            String::from_utf8_lossy(&failed_restore.stdout)
        ));
    }
    let oem_bytes = std::fs::read(&artifact)
        .map_err(|error| format!("failed to read code page 437 artifact: {error}"))?;
    if oem_bytes != RECORDER_STDOUT {
        return Err(format!(
            "code page 437 capture changed the artifact bytes to {oem_bytes:?}"
        ));
    }
    let unguarded = format!(
        "{oem}{}",
        redirect_line.replacen(POWERSHELL_UTF8_STDOUT, "", 1)
    );
    run_pwsh_line(&unguarded, &root, &redirect_record, "0")?;
    let garbled = std::fs::read(&artifact)
        .map_err(|error| format!("failed to read unguarded artifact: {error}"))?;
    if garbled == RECORDER_STDOUT {
        return Err(
            "control failed: without the UTF-8 capture statement code page 437 still \
                 produced exact bytes, so this host cannot observe the misdecode"
                .to_string(),
        );
    }

    // Location control: a relative target lands under the PowerShell
    // location after `Set-Location`, not under the directory pwsh
    // started in, which `Set-Location` does not move.
    let elsewhere = root.join("started-here");
    std::fs::create_dir_all(&elsewhere)
        .map_err(|error| format!("failed to stage start directory: {error}"))?;
    let relative_line = powershell_command(&format!("{bash} > relative.json"))
        .ok_or_else(|| "relative redirect must translate".to_string())?;
    let root_literal = root
        .to_str()
        .ok_or_else(|| "native proof root is not UTF-8".to_string())?
        .replace('\'', "''");
    let located = format!("Set-Location -LiteralPath '{root_literal}'; {relative_line}");
    let located_output = run_pwsh_line(&located, &elsewhere, &redirect_record, "0")?;
    if !located_output.status.success() {
        return Err(format!(
            "relative redirect after Set-Location failed: {}",
            String::from_utf8_lossy(&located_output.stderr)
        ));
    }
    if !root.join("relative.json").is_file() || elsewhere.join("relative.json").exists() {
        return Err(
            "relative artifact target did not resolve against the PowerShell location".to_string(),
        );
    }

    // Failure control: a nonzero invocation throws without publishing
    // the artifact over the pre-existing bytes.
    std::fs::write(&artifact, b"SENTINEL")
        .map_err(|error| format!("failed to stage sentinel artifact: {error}"))?;
    let failure_record = root.join("failure.record");
    let failure_output = run_pwsh_line(&redirect_line, &root, &failure_record, "1")?;
    if failure_output.status.success() {
        return Err("failing invocation must not exit zero".to_string());
    }
    let preserved =
        std::fs::read(&artifact).map_err(|error| format!("failed to re-read artifact: {error}"))?;
    if preserved != b"SENTINEL" {
        return Err("failing invocation published over the artifact".to_string());
    }

    // Withholding controls: unsupported forms never reach a subprocess.
    // There is nothing to execute, so the proof is that translation
    // withholds and the would-be artifact is never created.
    let ghost = root.join("ghost.record");
    for withheld in [
        format!("{bash} && {bash}"),
        format!("{bash} > {} > {}", shell_arg("a.json"), shell_arg("b.json")),
        format!("{bash} < {}", shell_arg("input.json")),
        format!("{bash} --gap 'unterminated"),
    ] {
        assert!(
            powershell_command(&withheld).is_none(),
            "must withhold: {withheld:?}"
        );
    }
    assert!(
        !ghost.exists(),
        "withheld forms must take no subprocess/output action"
    );
    Ok(())
}
/// PowerShell reads U+2018-U+201B as single quotes, so `shell_arg`'s
/// unescaped `’` inside `'...'` closes the literal early. The translation
/// doubles each one, which PowerShell reads back as the same character.
#[test]
fn powershell_command_doubles_typographic_single_quotes_inside_literals() {
    assert_eq!(
        powershell_command("ripr check --root 'Steven’s repo'").as_deref(),
        Some("ripr check --root 'Steven’’s repo'")
    );
    assert_eq!(
        powershell_command("ripr check --root '‘a’ ‚b‛ it'\\''s'").as_deref(),
        Some("ripr check --root '‘‘a’’ ‚‚b‛‛ it''s'")
    );
    // A redirect target is a PowerShell literal too.
    let line = powershell_command("ripr check --root . > 'out/it’s.json'").unwrap_or_default();
    assert!(
        line.contains("GetUnresolvedProviderPathFromPSPath('out/it’’s.json')"),
        "redirect target must double the typographic quote:\n{line}"
    );
    // A plain non-ASCII path still needs no PowerShell form.
    assert!(matches!(
        powershell_form("ripr check --root 'café repo'"),
        PowershellForm::SameAsBash
    ));
    assert!(matches!(
        powershell_form("ripr check --root 'Steven’s repo'"),
        PowershellForm::Translated(_)
    ));
}

/// Typographic double quotes close a PowerShell double-quoted span, and
/// bash reads them as data, so no translation is honest there; they never
/// pass unquoted either.
#[test]
fn powershell_command_withholds_typographic_double_quotes() {
    assert_eq!(powershell_command("echo \"a“b\""), None);
    assert_eq!(powershell_command("echo \"a”b\""), None);
    assert_eq!(powershell_command("echo “ab”"), None);
    assert_eq!(powershell_command("echo ’ab"), None);
}

/// Plain-text surfaces print a translated line, stay silent when the
/// command is the same, and print the shared disclosure when no honest
/// translation exists. Collapsing the last two into `None` is the #5422
/// defect: a PowerShell reader then gets Bash with no warning.
#[test]
fn powershell_text_variant_distinguishes_translated_same_and_unavailable() {
    assert_eq!(powershell_text_variant("ripr check --root 'a b'"), None);
    assert_eq!(
        powershell_text_variant("ripr check --root 'it'\\''s'").as_deref(),
        Some("ripr check --root 'it''s'")
    );
    assert_eq!(
        powershell_text_variant("a && b").as_deref(),
        Some(POWERSHELL_UNAVAILABLE_DISCLOSURE)
    );
    assert_eq!(
        powershell_text_variant("echo \"a\u{201c}b\"").as_deref(),
        Some(POWERSHELL_UNAVAILABLE_DISCLOSURE)
    );
}

/// Run `line` in a real `pwsh` with a `ripr` function that records its
/// argv, so the oracle is what PowerShell actually bound, not a string.
/// Returns the recorded `(count, args)`. `Ok(None)` when no `pwsh` exists
/// on a non-Windows host; the Windows lane fails closed, like the native
/// proof above.
fn pwsh_recorded_argv(
    line: &str,
    cwd: &std::path::Path,
) -> Result<Option<(usize, Vec<String>)>, String> {
    if resolve_pwsh("pwsh").is_err() {
        if cfg!(windows) {
            return Err("pwsh is required on the Windows lane".to_string());
        }
        return Ok(None);
    }
    let record = cwd.join("argv.record");
    let script = cwd.join("run.ps1");
    let body = format!(
        "$ErrorActionPreference = 'Stop'\nfunction ripr {{ [System.IO.File]::WriteAllText($env:RIPR_ARGV_RECORD, ($args.Count.ToString() + \"`n\" + ($args -join \"`n\")), [System.Text.UTF8Encoding]::new($false)) }}\n{line}\n"
    );
    std::fs::write(&script, body.as_bytes())
        .map_err(|error| format!("failed to write script: {error}"))?;
    let output = std::process::Command::new("pwsh")
        .arg("-NoProfile")
        .arg("-File")
        .arg(&script)
        .current_dir(cwd)
        .env("RIPR_ARGV_RECORD", &record)
        .output()
        .map_err(|error| format!("failed to run pwsh: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "pwsh rejected {line:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let recorded = std::fs::read_to_string(&record)
        .map_err(|error| format!("recorder did not run for {line:?}: {error}"))?;
    let (count, rest) = recorded.split_once('\n').unwrap_or((&recorded, ""));
    let count: usize = count
        .parse()
        .map_err(|error| format!("bad argv count {count:?}: {error}"))?;
    Ok(Some((
        count,
        rest.split('\n').map(str::to_string).collect(),
    )))
}

/// Native proof for the quoting contract: every value `shell_arg` renders
/// reaches PowerShell as exactly one argv entry with its original text,
/// through the same translation the surfaces print. Covers apostrophe,
/// space, non-ASCII, every typographic quote, and an injection payload that
/// runs a command when pasted untranslated.
#[test]
fn powershell_translation_binds_hostile_paths_as_one_argument() -> Result<(), String> {
    use crate::agent::loop_commands::{shell_arg, shell_arg_for};

    let root = native_proof_root("quotes")?;
    let _cleanup = RemoveOnDrop(root.clone());
    let injection = "x’; New-Item -ItemType File injected-marker; ‘y";
    let values = [
        ("apostrophe", "it's"),
        ("space", "a b"),
        ("non-ASCII", "café résumé"),
        ("right quote", "Steven’s repo"),
        ("left quote", "‘draft’"),
        ("low and reversed quotes", "a‚b‛c"),
        ("mixed", "it's Steven’s café"),
        ("injection", injection),
    ];
    for (label, value) in values {
        let bash = format!("ripr --root {} --base HEAD", shell_arg(value));
        let line = powershell_command(&bash)
            .ok_or_else(|| format!("{label}: supported command must translate: {bash}"))?;
        let Some((count, args)) = pwsh_recorded_argv(&line, &root)? else {
            return Ok(());
        };
        let expected: Vec<String> = ["--root", value, "--base", "HEAD"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        if count != 4 || args != expected {
            return Err(format!(
                "{label}: PowerShell bound {count} arguments {args:?}, wanted the value \
                     {value:?} as one (line {line:?})"
            ));
        }
    }
    if root.join("injected-marker").exists() {
        return Err("the translated injection payload ran a command".to_string());
    }

    // The Windows console form is what Windows users paste unchanged, so
    // it must bind the payload as one literal argument with no command run.
    let console = format!("ripr --root {}", shell_arg_for(injection, true));
    if let Some((count, args)) = pwsh_recorded_argv(&console, &root)?
        && (count != 2 || args != ["--root", injection])
    {
        return Err(format!(
            "the Windows console form bound {count} arguments {args:?} (line {console:?})"
        ));
    }
    if root.join("injected-marker").exists() {
        return Err("the Windows console form of the payload ran a command".to_string());
    }

    // Negative control: the untranslated bash form of the same payload does
    // run the command, which proves this instrument can observe the break.
    // The control pins the bash (single-quote) form on every host: the
    // Windows console form `shell_arg` prints there double-quotes the
    // payload, which PowerShell already binds literally (#9272), so it
    // cannot exercise the break this control exists to observe.
    let raw = format!("ripr --root {}", shell_arg_for(injection, false));
    let Some(_) = pwsh_recorded_argv(&raw, &root)? else {
        return Ok(());
    };
    if !root.join("injected-marker").exists() {
        return Err(
            "control failed: the untranslated payload did not run, so this host \
                 cannot observe the injection"
                .to_string(),
        );
    }
    Ok(())
}
