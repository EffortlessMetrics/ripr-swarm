//! Source-shape oracle for the precommit command catalogue.

pub(crate) fn require_catalogue(source: &str, expected: &[String]) -> Result<(), String> {
    let driver = function(source, "precommit_policy").ok_or("missing precommit policy driver")?;
    for (ci, catalogue) in [(false, expected.to_vec()), (true, ci_catalogue(expected))] {
        let mut executed = Vec::new();
        for gate in route_gates(driver, ci) {
            if gate == "precommit_policy_remaining" {
                let remaining = function(source, "precommit_policy_remaining")
                    .ok_or("missing downstream policy function")?;
                executed.extend(route_gates(remaining, ci));
            } else {
                executed.push(gate);
            }
        }
        if executed != catalogue {
            let route = if ci { "ci-policy" } else { "precommit" };
            return Err(format!(
                "{route} gates {executed:?} must match catalogue {catalogue:?}"
            ));
        }
    }
    Ok(())
}

// Top-level functions in the rustfmt-formatted catalogue end at an unindented brace.
fn function<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let (_, function) = source.split_once(&format!("\nfn {name}("))?;
    Some(function.split_once("\n}")?.0)
}

// CI runs the collected policy suite, then architecture, before file policy. Its
// final user-text check includes live output. Other shared gates retain local order.
fn ci_catalogue(local: &[String]) -> Vec<String> {
    local
        .iter()
        .flat_map(|gate| match gate.as_str() {
            "check-static-language" => vec!["check-policy-all"],
            "check-no-panic-family"
            | "check-allow-attributes"
            | "check-local-context"
            | "check-covered-by"
            | "check-executable-files"
            | "check-architecture"
            | "check-process-policy"
            | "check-network-policy"
            | "check-lint-policy" => vec![],
            "check-file-policy" => vec!["check-architecture", "check-file-policy"],
            "check-user-text" => vec!["check-user-text-full"],
            shared => vec![shared],
        })
        .map(str::to_owned)
        .collect()
}

fn route_gates(body: &str, ci: bool) -> Vec<String> {
    // Follow the rustfmt-formatted outer mode branches. Nested receipt matches
    // do not close a mode branch, and the receipt-less workflow arm is retained.
    let mut active_arm = None;
    body.lines()
        .filter_map(|line| {
            match line {
                "    if collect_all {" => active_arm = Some(ci),
                "    if !collect_all {" => active_arm = Some(!ci),
                "    } else {" => active_arm = active_arm.map(|active: bool| !active),
                "    }" => active_arm = None,
                _ => {}
            }
            if active_arm == Some(false) {
                return None;
            }
            let line = line.trim();
            if line.starts_with("//") {
                return None;
            }
            // Expand the downstream inventory only at its call on this route.
            if line.split_once(" = ").is_some_and(|(_, expression)| {
                expression == "precommit_policy_remaining(collect_all, preflight_receipt);"
            }) {
                return Some("precommit_policy_remaining".to_owned());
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
            let call = call.strip_prefix("policy::").unwrap_or(call);
            if call == "markdown_links" || call.starts_with("check_") {
                Some(call.replace('_', "-"))
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::require_catalogue;

    fn source(workflow: &str) -> String {
        format!(
            "\nfn precommit_policy(collect_all: bool) -> Result<(), String> {{\n    check_text_encoding()?;\n{workflow}\n    markdown_links()?;\n    let body = precommit_report_body();\n}}\n"
        )
    }

    fn expected() -> Vec<String> {
        ["check-text-encoding", "check-workflows", "markdown-links"]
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
            for omitted in ["check_text_encoding", "check_workflows", "markdown_links"] {
                let wrong = complete.replace(&format!("{omitted}()"), "unrelated()");
                if require_catalogue(&wrong, &expected()).is_ok() {
                    return Err(format!("oracle accepted omitted {omitted}: {wrong}"));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn comments_extra_gates_and_reordered_gates_cannot_satisfy_catalogue() -> Result<(), String> {
        let comment = source("    // check_workflows()?;");
        let extra = source("    check_workflows()?;\n    check_unexpected()?;");
        let arm_comment = source("    // None => check_workflows()?,");
        let reordered = source("    check_workflows()?;").replace(
            "    check_text_encoding()?;\n    check_workflows()?;",
            "    check_workflows()?;\n    check_text_encoding()?;",
        );
        for wrong in [comment, arm_comment, extra, reordered] {
            if require_catalogue(&wrong, &expected()).is_ok() {
                return Err(format!("oracle accepted catalogue drift: {wrong}"));
            }
        }
        Ok(())
    }
    #[test]
    fn real_routes_refuse_missing_or_doubled_ci_architecture_and_local_reorder()
    -> Result<(), String> {
        let source = include_str!("main.rs");
        let expected = crate::PRECOMMIT_GATE_COMMANDS
            .iter()
            .map(|gate| (*gate).to_owned())
            .collect::<Vec<_>>();
        require_catalogue(source, &expected)?;
        let ci_end = "        check_architecture()?;\n    }\n    // #8793";
        let local = "    check_workspace_shape()?;\n    if !collect_all {\n        check_architecture()?;\n    }";
        for (route, original, changed) in [
            ("ci-policy", ci_end, "    }\n    // #8793"),
            (
                "ci-policy",
                ci_end,
                "        check_architecture()?;\n        check_architecture()?;\n    }\n    // #8793",
            ),
            (
                "precommit",
                local,
                "    if !collect_all {\n        check_architecture()?;\n    }\n    check_workspace_shape()?;",
            ),
        ] {
            assert_eq!(source.matches(original).count(), 1);
            let altered = source.replacen(original, changed, 1);
            let error = require_catalogue(&altered, &expected)
                .err()
                .ok_or("accepted gate drift")?;
            assert!(error.starts_with(route), "{error}");
        }
        Ok(())
    }
    #[test]
    fn unused_downstream_definition_cannot_supply_gate_credit() -> Result<(), String> {
        let source = include_str!("main.rs");
        let expected: Vec<_> = crate::PRECOMMIT_GATE_COMMANDS
            .iter()
            .map(|gate| (*gate).to_owned())
            .collect();
        let call = "precommit_policy_remaining(collect_all, preflight_receipt);";
        assert_eq!(source.matches(call).count(), 1);
        let omitted = source.replacen(call, "Ok(());", 1);
        require_catalogue(source, &expected)?;
        assert!(require_catalogue(&omitted, &expected).is_err());
        Ok(())
    }
}
