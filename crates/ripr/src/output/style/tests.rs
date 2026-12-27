use super::*;

#[test]
fn auto_requires_a_terminal_and_no_no_color() {
    assert!(ColorChoice::Auto.enabled(true, false));
    assert!(!ColorChoice::Auto.enabled(false, false));
    assert!(!ColorChoice::Auto.enabled(true, true));
}

#[test]
fn always_styles_redirected_output_but_no_color_still_wins() {
    assert!(ColorChoice::Always.enabled(false, false));
    assert!(!ColorChoice::Always.enabled(false, true));
    assert!(!ColorChoice::Never.enabled(true, false));
}

#[test]
fn unknown_choice_values_fall_back_to_auto() {
    assert_eq!(ColorChoice::parse("always"), ColorChoice::Always);
    assert_eq!(ColorChoice::parse("NEVER"), ColorChoice::Never);
    assert_eq!(ColorChoice::parse("auto"), ColorChoice::Auto);
    assert_eq!(ColorChoice::parse("bogus"), ColorChoice::Auto);
    assert_eq!(ColorChoice::parse(""), ColorChoice::Auto);
}

#[test]
fn disabled_styling_is_byte_identical() {
    let report =
        "Finding 1: src/lib.rs\n  Static exposure: exposed (severity: warning, confidence 0.50)\n";
    assert_eq!(style_human_report(report, false), report);
    assert_eq!(paint(false, Style::Warning, "warning"), "warning");
}

#[test]
fn styling_wraps_only_structural_tokens() {
    let report = "Finding 1: src/lib.rs\n  Static exposure: exposed (severity: warning, confidence 0.50)\n  Changed behavior: let warning = user_text();\n";
    let styled = style_human_report(report, true);
    assert!(styled.contains("\u{1b}[1mFinding "), "{styled:?}");
    assert!(
        styled.contains("severity: \u{1b}[33mwarning\u{1b}[0m"),
        "{styled:?}"
    );
    // Repository text that merely contains a styled word is untouched.
    assert!(styled.contains("let warning = user_text();"), "{styled:?}");
    assert!(!styled.contains("let \u{1b}"), "{styled:?}");
}

#[test]
fn severity_words_in_repository_lines_are_never_painted() {
    let report = "  Changed behavior: log(\"severity: warning\");\n  Test: asserts severity: error on the owner\n";
    let styled = style_human_report(report, true);
    assert_eq!(styled, report);
}

#[test]
fn a_console_that_prints_escapes_as_text_turns_auto_styling_off() {
    let refuses = || false;
    assert!(!ColorChoice::Auto.enabled_on(true, false, refuses));
    assert!(ColorChoice::Always.enabled_on(true, false, refuses));
    assert!(ColorChoice::Auto.enabled_on(true, false, || true));
}

#[test]
fn the_console_is_left_alone_when_no_styling_reaches_it() {
    for (choice, stdout_is_terminal, no_color_set) in [
        (ColorChoice::Never, true, false),
        (ColorChoice::Auto, true, true),
        (ColorChoice::Always, true, true),
        (ColorChoice::Auto, false, false),
        (ColorChoice::Always, false, false),
    ] {
        let asked = std::cell::Cell::new(false);
        let styled = choice.enabled_on(stdout_is_terminal, no_color_set, || {
            asked.set(true);
            true
        });
        assert!(
            !asked.get(),
            "{choice:?} {stdout_is_terminal} {no_color_set}"
        );
        assert_eq!(styled, choice.enabled(stdout_is_terminal, no_color_set));
    }
}
