//! Baseline 9e4012f48972b8b9801ea095314758f444c8b81d, Linux, default features.
//! Each entry maps old binary `ripr::<module>`, test `<name>`, to
//! `ripr::diff_file_contracts`, test `<module>::<name>`. All were enabled.

use std::process::Command;

const ORIGINAL_CASES: &[&str] = &[
    "diff_file_copy_sections::a_copied_file_gets_the_findings_of_the_same_file_added_plainly",
    "diff_file_copy_sections::a_rename_stays_moved_code_and_a_missing_copy_is_disclosed",
    "diff_file_mnemonic_prefixes::mnemonic_side_prefixes_read_like_the_default_prefixes",
    "diff_file_mnemonic_prefixes::prefix_free_paths_under_a_mnemonic_letter_stay_real_paths",
    "diff_file_mnemonic_prefixes::unread_custom_prefix_names_the_prefix_cause",
    "diff_file_trailing_text::text_after_the_last_complete_hunk_does_not_change_the_result",
    "diff_file_utf16::a_utf16_diff_with_a_byte_order_mark_gives_the_utf8_result",
    "diff_file_utf16::utf16_that_cannot_be_decoded_exactly_is_refused_by_name",
    // Added after the baseline (#17739).
    "diff_file_utf16::input_with_no_decodable_diff_is_refused_not_reported_complete",
    // Added after the baseline (#4861).
    "diff_file_copy_sections::a_copied_file_over_the_line_ceiling_gets_the_limited_document",
];

fn native_cases(ignored_only: bool) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut command = Command::new(std::env::current_exe()?);
    command.args(["--list", "--format=terse"]);
    if ignored_only {
        command.arg("--ignored");
    }
    let output = command.output()?;
    assert!(
        output.status.success(),
        "libtest listing failed: {output:?}"
    );
    let listing = String::from_utf8(output.stdout)?;
    let mut cases = Vec::new();
    for line in listing.lines() {
        let name = line
            .strip_suffix(": test")
            .ok_or_else(|| format!("unexpected libtest entry: {line}"))?;
        cases.push(name.to_owned());
    }
    cases.sort_unstable();
    Ok(cases)
}

#[test]
fn native_inventory_matches_baseline() -> Result<(), Box<dyn std::error::Error>> {
    let mut expected = ORIGINAL_CASES.to_vec();
    expected.push("inventory::native_inventory_matches_baseline");
    expected.sort_unstable();
    assert_eq!(native_cases(false)?, expected);
    assert_eq!(native_cases(true)?, Vec::<String>::new());
    Ok(())
}
