//! Runs the relocation tool's indirect-owner list check before the merge queue
//! does. A new `#[path]` or `include!` load needs a row in
//! `policy/relocation-indirect-owners.txt`. H checks affected previews with the
//! protected helper. G checks its own tree here and in a queue test (#19956).

const SCRIPT: &str = ".github/actions/pr-candidate-admission/mechanical_relocation.py";

/// Output of one `indirect-owners --check` run, or `None` when this machine has
/// no usable `python3`.
type CheckRun = Option<Result<String, String>>;

pub(crate) fn run(hosted: bool) -> Result<(), String> {
    let line = verdict(hosted, list_check()?)?;
    println!("{line}");
    Ok(())
}

/// A hosted run must not lose the check to a missing interpreter. A local run
/// says the check did not run, which is not a pass: the queue still owns it.
fn verdict(hosted: bool, check: CheckRun) -> Result<String, String> {
    match check {
        Some(Ok(report)) => Ok(format!("relocation indirect owners: {}", report.trim())),
        Some(Err(report)) => Err(format!(
            "relocation indirect owners: {}\nFix: run `python3 {SCRIPT} indirect-owners --write` and commit policy/relocation-indirect-owners.txt",
            report.trim()
        )),
        None if hosted => Err("relocation indirect owners: python3 is not available".to_string()),
        None => Ok(
            "relocation indirect owners: NOT RUN (no python3 on this machine); the merge queue still checks the list"
                .to_string(),
        ),
    }
}

fn list_check() -> Result<CheckRun, String> {
    let version = crate::run::capture_output("python3", &["--version"], "python3 --version");
    if !version.is_ok_and(|output| output.status.success()) {
        return Ok(None);
    }
    let output = crate::run::capture_output(
        "python3",
        &[SCRIPT, "indirect-owners", "--check"],
        "the relocation indirect-owner list check",
    )?;
    Ok(Some(if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(output.stderr)
    }))
}

#[cfg(test)]
mod tests {
    use super::verdict;

    #[test]
    fn a_stale_list_stops_both_routes_and_names_the_repair() {
        for hosted in [false, true] {
            let refused = verdict(hosted, Some(Err("list is stale\n".to_string())));
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|error| error.contains("list is stale\nFix:")
                        && error.contains("indirect-owners --write")),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn a_missing_interpreter_is_disclosed_locally_and_refused_when_hosted() {
        assert_eq!(
            verdict(true, None),
            Err("relocation indirect owners: python3 is not available".to_string())
        );
        let local = verdict(false, None);
        assert!(
            local.as_ref().is_ok_and(|line| line.contains("NOT RUN")),
            "{local:?}"
        );
    }

    #[test]
    fn a_current_list_passes() {
        assert_eq!(
            verdict(true, Some(Ok("list: current\n".to_string()))),
            Ok("relocation indirect owners: list: current".to_string())
        );
    }
}
