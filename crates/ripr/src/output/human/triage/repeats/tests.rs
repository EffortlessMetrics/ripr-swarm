#![cfg(not(ripr_lib_test_skip = "output"))]
use super::{REFUSAL_ALREADY_EXPLAINED, refusal_line};

const ACTION_TAIL: &str = "`ripr pilot`, `ripr agent repair` and `ripr first-pr` will not route it; check by hand, then rerun `ripr check`\n";

fn packet_advisory(reason: &str) -> String {
    format!(
        "no repair start offered: ripr has no complete repair packet for this TypeScript finding ({reason}); add or strengthen the test by hand as the Next step above says, then rerun `ripr check`"
    )
}

#[test]
fn a_reason_the_action_line_already_gives_is_not_printed_twice() {
    let report = format!(
        "Start here:\n  Safe next action: this TypeScript preview finding's repair packet is not ready (`a (b); c` is unread); {ACTION_TAIL}  File: a.ts:1\n"
    );
    assert_eq!(
        refusal_line(&report, packet_advisory("`a (b); c` is unread")),
        REFUSAL_ALREADY_EXPLAINED
    );
    let limited = format!(
        "  Safe next action: an analysis limit (imports not followed) keeps this Python preview finding from a repair card, so {ACTION_TAIL}"
    );
    assert_eq!(
        refusal_line(
            &limited,
            packet_advisory("analysis limit: imports not followed")
        ),
        REFUSAL_ALREADY_EXPLAINED
    );
    let no_reason = "no repair start offered: ripr has no startable repair packet for this Python finding yet; add the missing check by hand as the steps above say, then rerun `ripr check`";
    assert_eq!(
        refusal_line(&limited, no_reason.to_string()),
        REFUSAL_ALREADY_EXPLAINED
    );
}

/// Negative controls: a different reason, a refusal of another kind, and an
/// action line that does not say the finding is unrouted all keep the whole
/// advisory.
#[test]
fn an_advisory_that_says_something_new_is_printed_whole() {
    let report = format!(
        "  Safe next action: this TypeScript preview finding's repair packet is not ready (reason A); {ACTION_TAIL}"
    );
    let routed = "  Safe next action: this packet is not ready (reason A); apply the next step\n";
    let base = "no repair start offered: this check read a patch (`--diff`) without a base";
    for (report, advisory) in [
        (report.as_str(), packet_advisory("reason B")),
        (report.as_str(), base.to_string()),
        (routed, packet_advisory("reason A")),
        ("  Next step: add a test\n", packet_advisory("reason A")),
    ] {
        assert_eq!(refusal_line(report, advisory.clone()), advisory, "{report}");
    }
}
