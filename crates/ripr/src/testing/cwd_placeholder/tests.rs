#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "testing"))]
use super::project_text_with_prefix;
use crate::agent::loop_commands::shell_arg_for;

/// `shell_arg`'s two host forms (#7729): POSIX single quotes and the
/// Windows console double quotes. Both are projected on every host, so
/// a Windows renderer's goldens and this Linux lane agree.
const HOST_FORMS: [(bool, char); 2] = [(false, '\''), (true, '"')];

#[test]
fn quoted_anchored_target_projects_to_unquoted_placeholder() {
    // Synthetic `/srv` prefixes: hostile enough to quote, with no real
    // machine path for the local-context policy to flag.
    let prefix = "/srv/checkout with space/repo/";
    for (windows, quote) in HOST_FORMS {
        let rendered = format!(
            "> {}",
            shell_arg_for(&format!("{prefix}target/ripr/out.json"), windows)
        );
        assert_eq!(
            rendered,
            format!("> {quote}/srv/checkout with space/repo/target/ripr/out.json{quote}"),
            "the hostile checkout path must reach the test quoted"
        );
        assert_eq!(
            project_text_with_prefix(&rendered, prefix),
            "> <cwd>/target/ripr/out.json"
        );
    }
}

#[test]
fn bare_prefix_and_quote_free_checkout_keep_prior_shape() {
    let prefix = "/srv/checkout/";
    assert_eq!(
        project_text_with_prefix(&format!("> {prefix}target/out.json"), prefix),
        "> <cwd>/target/out.json"
    );
    assert_eq!(
        project_text_with_prefix("no anchor here", prefix),
        "no anchor here"
    );
    // A quoted token with no closing quote keeps the bare projection.
    assert_eq!(
        project_text_with_prefix(&format!("> '{prefix}target/out.json"), prefix),
        "> '<cwd>/target/out.json"
    );
}

#[test]
fn hostile_tail_keeps_its_quoted_shape() {
    // The quote here comes from the tail (`repo root`), not the machine
    // prefix: the quoted placeholder is the stable golden shape.
    let prefix = "/srv/checkout/";
    for (windows, quote) in HOST_FORMS {
        let rendered = format!(
            "> {}",
            shell_arg_for(&format!("{prefix}repo root/target/out.json"), windows)
        );
        assert_eq!(
            rendered,
            format!("> {quote}/srv/checkout/repo root/target/out.json{quote}"),
            "the hostile tail must reach the test quoted"
        );
        assert_eq!(
            project_text_with_prefix(&rendered, prefix),
            format!("> {quote}<cwd>/repo root/target/out.json{quote}")
        );
    }
}

#[test]
fn bound_root_token_projects_bare_and_quoted_forms() {
    let prefix = "/srv/checkout/";
    assert_eq!(
        project_text_with_prefix(
            "ripr check --root /srv/checkout --mode draft > /srv/checkout/target/out.json",
            prefix
        ),
        "ripr check --root <cwd> --mode draft > <cwd>/target/out.json"
    );
    assert_eq!(
        project_text_with_prefix("`ripr pilot --root /srv/checkout`", prefix),
        "`ripr pilot --root <cwd>`"
    );
    // A sibling checkout sharing the prefix bytes is not the root.
    assert_eq!(
        project_text_with_prefix("--root /srv/checkout2 --json", prefix),
        "--root /srv/checkout2 --json"
    );
    let spaced = "/srv/checkout with space/";
    assert_eq!(
        project_text_with_prefix("--root '/srv/checkout with space' --json", spaced),
        "--root <cwd> --json"
    );
    assert_eq!(
        project_text_with_prefix("--root \"/srv/checkout with space\" --json", spaced),
        "--root <cwd> --json"
    );
    // Serialized JSON keeps its string delimiters around the placeholder.
    assert_eq!(
        project_text_with_prefix("{\"cwd\":\"/srv/checkout with space\"}", spaced),
        "{\"cwd\":\"<cwd>\"}"
    );
}

#[test]
fn powershell_write_all_text_keeps_its_quoted_shape() {
    // The PowerShell-safe form quotes its path argument on every
    // checkout; its goldens pin that shape, so the projection must not
    // strip those quotes — only the Bash `> ` redirect unquotes.
    let prefix = "/srv/checkout with space/repo/";
    let rendered = format!("[System.IO.File]::WriteAllText('{prefix}target/out.json', $x)");
    assert_eq!(
        project_text_with_prefix(&rendered, prefix),
        "[System.IO.File]::WriteAllText('<cwd>/target/out.json', $x)"
    );
}
