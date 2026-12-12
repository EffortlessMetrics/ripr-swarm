//! #18179: the no-repair-packet reason binds its commands to the workspace root.

use super::no_repair_packet_reason_for;
use std::path::Path;

#[test]
fn reason_binds_both_commands_to_the_workspace_root_on_each_host() {
    // #18179: a plain absolute root renders bare on both hosts.
    for windows in [false, true] {
        let reason =
            no_repair_packet_reason_for(Path::new("/work/shop"), Some("gap:rust:x"), windows);
        assert!(
            reason.contains("`ripr check --root /work/shop`")
                && reason.contains("`ripr repair <id> --root /work/shop` for Rust")
                && !reason.contains("--root ."),
            "windows={windows}: {reason}"
        );
    }
}

#[test]
fn reason_quotes_a_root_with_a_space_for_the_host_shell() {
    let bash = no_repair_packet_reason_for(Path::new("/work/my shop"), None, false);
    assert!(
        bash.contains("`ripr check --root '/work/my shop'`")
            && bash.contains("`ripr repair <id> --root '/work/my shop'` for Rust"),
        "{bash}"
    );
    let console = no_repair_packet_reason_for(Path::new("/work/my shop"), None, true);
    assert!(
        console.contains("`ripr check --root \"/work/my shop\"`") && !console.contains("--root ."),
        "{console}"
    );
}

#[test]
fn reason_names_the_root_in_words_when_the_editor_could_not_copy_it() {
    // An apostrophe is refused by the editor's root copy; the reason must
    // neither print that root nor fall back to the portable `--root .`.
    let reason = no_repair_packet_reason_for(Path::new("/work/o'shop"), None, false);
    assert!(
        reason.contains("run `ripr check` from the workspace root")
            && reason.contains("(`ripr repair <id>` from the same directory for Rust)")
            && !reason.contains("--root")
            && !reason.contains("o'shop"),
        "{reason}"
    );
}
