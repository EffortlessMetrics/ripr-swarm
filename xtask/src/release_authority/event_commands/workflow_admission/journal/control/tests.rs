use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn control_account_and_journal_post_use_exact_host_method_path_and_stdin() -> Result<(), String> {
    let root = crate::tests::temp_dir("release-publication-journal-control");
    let script = root.join("gh-fixture");
    let write_script = |text: &str| -> Result<(), String> {
        std::fs::write(&script, text).map_err(|error| error.to_string())?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())
    };
    write_script(
        r#"#!/bin/sh
set -eu
test "$1" = api && test "$2" = --hostname && test "$3" = github.com && test "$4" = -X || exit 2
test "$GH_TOKEN" = offline-test-control && test "$GH_PROMPT_DISABLED" = 1 || exit 3
case "$5" in
 GET)
   test "$#" = 6 && test "$6" = user || exit 4
   echo '{"id":123,"login":"control"}'
   ;;
 POST)
   test "$#" = 8 && test "$6" = repos/owner/source/issues/42/comments && test "$7" = --input && test "$8" = - || exit 5
   payload=$(cat)
   test "$payload" = '{"body":"test record"}' || exit 6
   echo '{"id":12,"issue_url":"https://api.github.com/repos/owner/source/issues/42","user":{"id":123,"login":"control"},"created_at":"t","updated_at":"t","body":"test record"}'
   ;;
 *) exit 7 ;;
esac
"#,
    )?;
    let api = ControlApi {
        program: &script,
        token: "offline-test-control",
    };
    assert_eq!(api.account()?, (123, "control".into()));
    let comment = api.post_record("owner/source", 42, "test record")?;
    assert_eq!(
        (comment.id, comment.issue, comment.author_id),
        (12, 42, 123)
    );
    assert_eq!(comment.body, "test record");
    write_script("#!/bin/sh\necho '{\"id\":123,\"login\":\"control\"}'\nexit 1\n")?;
    assert!(
        api.account()
            .is_err_and(|error| error == "release journal control response is unavailable")
    );
    Ok(())
}
