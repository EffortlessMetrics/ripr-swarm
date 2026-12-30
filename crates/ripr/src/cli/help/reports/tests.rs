#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::CALIBRATE_HELP;

#[test]
fn calibrate_help_names_how_to_produce_cargo_mutants_input() {
    for needle in [
        "Producing the input:",
        "cargo install cargo-mutants --locked",
        "`cargo mutants`",
        "`mutants.out/`",
        "27.1.0",
        "calibration fixtures",
        "runtime-mutants.json",
    ] {
        assert!(
            CALIBRATE_HELP.contains(needle),
            "calibrate help omitted producer contract {needle:?}"
        );
    }
    assert!(
        CALIBRATE_HELP.contains("It does not run mutation testing"),
        "producer recipe must not recast calibrate as a mutation runner"
    );
}

#[test]
fn calibrate_help_producer_block_is_more_than_the_option_line() -> Result<(), String> {
    let after_options = CALIBRATE_HELP
        .split("The calibration report is advisory.")
        .nth(1)
        .ok_or("advisory paragraph is the producer-block anchor")?;
    if !after_options.contains("Producing the input:") {
        return Err(
            "a mutants.out mention on --mutants-json is not the producer recipe".to_string(),
        );
    }
    if !after_options.contains("cargo install cargo-mutants --locked") {
        return Err(
            "producer block must name the install command, not only the output directory"
                .to_string(),
        );
    }
    Ok(())
}

/// #7451: naming mutants.json as a valid path is not enough if the
/// reader still thinks matched_total means observed runtime evidence.
#[test]
fn calibrate_help_discloses_mutants_json_only_denominator() -> Result<(), String> {
    // Option descriptions wrap at 80 columns (#17342), so match the help
    // with whitespace runs collapsed.
    let flat = CALIBRATE_HELP
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for needle in [
        "mutants.json-only import counts unexecuted candidates in matched_total",
        "no runtime observation",
        "unknown",
        "no_runtime_data",
        "Pass outcomes.json",
    ] {
        if !flat.contains(needle) {
            return Err(format!(
                "calibrate help omitted mutants.json-only denominator contract {needle:?}"
            ));
        }
    }
    let after_options = CALIBRATE_HELP
        .split("The calibration report is advisory.")
        .nth(1)
        .ok_or("advisory paragraph is the producer-block anchor")?;
    if !after_options.contains("mutants.json-only path counts unexecuted candidates") {
        return Err(format!(
            "the option one-liner is not the full denominator caveat:\n{after_options}"
        ));
    }
    Ok(())
}
