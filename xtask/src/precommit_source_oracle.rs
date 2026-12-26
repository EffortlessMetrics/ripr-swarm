//! Source-shape oracle for the precommit command catalogue.

pub(crate) fn require_catalogue(source: &str, expected: &[String]) -> Result<(), String> {
    let start = source
        .find("\nfn precommit_policy(")
        .ok_or("xtask/src/main.rs must define the shared `fn precommit_policy`")?;
    let body = &source[start..];
    let end = body
        .find("precommit_report_body")
        .ok_or("precommit body extraction must stop before `precommit_report_body`")?;
    let executed = body[..end]
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with("//") {
                return None;
            }
            // #8793: file policy runs through a deferring wrapper so an
            // instrument failure cannot hide the later gates.
            if line == "check_file_policy_deferring(&mut deferred, coverage)?;" {
                return Some("check-file-policy".to_string());
            }
            let call = line
                .strip_suffix("()?;")
                .or_else(|| line.strip_suffix("()?,"))?;
            let call = call
                .rsplit_once("=>")
                .map_or(call, |(_, expression)| expression)
                .trim();
            if call == "markdown_links" || call.starts_with("check_") {
                Some(call.replace('_', "-"))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    if executed != expected {
        return Err(format!(
            "gates executed by `precommit()` {executed:?} must match PRECOMMIT_GATE_COMMANDS {expected:?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::require_catalogue;

    fn source(workflow: &str) -> String {
        format!(
            "\nfn precommit_policy(collect_all: bool) -> Result<(), String> {{\n    check_static_language()?;\n{workflow}\n    markdown_links()?;\n    let body = precommit_report_body();\n}}\n"
        )
    }

    fn expected() -> Vec<String> {
        ["check-static-language", "check-workflows", "markdown-links"]
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn standalone_and_inline_match_arm_preserve_the_same_gate() -> Result<(), String> {
        for workflow in [
            "    check_workflows()?;",
            "    match receipt {\n        Some(path) => verify(path)?,\n        None => check_workflows()?,\n    }",
            "    match receipt {\n        None => {\n            check_workflows()?;\n        }\n    }",
        ] {
            require_catalogue(&source(workflow), &expected())?;
        }
        Ok(())
    }

    #[test]
    fn genuinely_omitted_gates_fail_for_both_supported_shapes() -> Result<(), String> {
        for workflow in [
            "    check_workflows()?;",
            "    match receipt {\n        None => check_workflows()?,\n    }",
        ] {
            let complete = source(workflow);
            for omitted in ["check_static_language", "check_workflows", "markdown_links"] {
                let wrong = complete.replace(&format!("{omitted}()"), "unrelated()");
                if require_catalogue(&wrong, &expected()).is_ok() {
                    return Err(format!("oracle accepted omitted {omitted}: {wrong}"));
                }
            }
        }
        Ok(())
    }

    /// #17438: hosted `ci-policy` runs every remaining gate before file policy,
    /// whose `covered_by` enumeration builds the test binaries, so a cheap
    /// gate failure ends the queue run before that build. Local `precommit`
    /// keeps file policy first.
    #[test]
    fn hosted_ci_policy_runs_remaining_gates_before_file_policy() -> Result<(), String> {
        let source = include_str!("main.rs");
        let start = source
            .find("\nfn precommit_policy(")
            .ok_or("main.rs must define `fn precommit_policy`")?;
        let body = &source[start..];
        let body = &body[..body.find("\n}\n").ok_or("precommit_policy must end")?];
        let hosted_guard = body
            .find("let checked_first = if collect_all {")
            .ok_or("the hosted-first branch must be guarded by collect_all")?;
        let hosted = body
            .find("Some(precommit_policy_remaining(")
            .ok_or("hosted ci-policy must run the remaining gates first")?;
        let file_policy = body
            .find("check_file_policy_deferring(&mut deferred, coverage)?;")
            .ok_or("file policy must still run exactly here")?;
        let local = body
            .find("None => precommit_policy_remaining(collect_all, preflight_receipt),")
            .ok_or("local precommit must run the remaining gates after file policy")?;
        if !(hosted_guard < hosted && hosted < file_policy && file_policy < local) {
            return Err(format!(
                "order must be collect_all guard ({hosted_guard}) < hosted remaining ({hosted}) < file policy ({file_policy}) < local remaining ({local})"
            ));
        }
        if body[hosted_guard..hosted].contains("else") {
            return Err("the hosted-first call must sit in the collect_all arm".to_string());
        }
        if body.matches("precommit_policy_remaining(").count() != 2 {
            return Err("the remaining gates must run once per path".to_string());
        }
        Ok(())
    }

    #[test]
    fn comments_extra_gates_and_reordered_gates_cannot_satisfy_catalogue() -> Result<(), String> {
        let comment = source("    // check_workflows()?;");
        let extra = source("    check_workflows()?;\n    check_unexpected()?;");
        let arm_comment = source("    // None => check_workflows()?,");
        let reordered = source("    check_workflows()?;").replace(
            "    check_static_language()?;\n    check_workflows()?;",
            "    check_workflows()?;\n    check_static_language()?;",
        );
        for wrong in [comment, arm_comment, extra, reordered] {
            if require_catalogue(&wrong, &expected()).is_ok() {
                return Err(format!("oracle accepted catalogue drift: {wrong}"));
            }
        }
        Ok(())
    }
}
