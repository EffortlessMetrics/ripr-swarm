#![forbid(unsafe_code)]
fn main() {
    let name = std::env::args().nth(1);
    let command: Option<fn() -> Result<(), String>> = match name.as_deref() {
        Some("python-wheel-applicability") => Some(repo_policy::python_wheel::command),
        Some("capture-coverage-failure") => Some(repo_policy::coverage_diagnostics::command),
        Some("check-workflows") => Some(|| {
            repo_policy::verify_executable_identity()
                .and_then(|()| repo_policy::check_workflows_impl())
        }),
        Some("check-agent-skills") => Some(|| {
            repo_policy::verify_executable_identity()
                .and_then(|()| repo_policy::agent_skills::check())
        }),
        Some("check-executable-files") => Some(|| {
            repo_policy::verify_executable_identity()
                .and_then(|()| repo_policy::executable_files::check())
        }),
        Some("check-doc-roles") => Some(|| {
            repo_policy::verify_executable_identity()
                .and_then(|()| repo_policy::doc_roles::check_doc_roles())
        }),
        Some("check-user-text") => Some(|| {
            repo_policy::verify_executable_identity().and_then(|()| {
                repo_policy::user_text::check_foreign_tree(
                    &std::env::args().skip(2).collect::<Vec<_>>(),
                )
            })
        }),
        Some("preflight") => Some(repo_policy::preflight),
        Some("qualification-plan") => Some(|| {
            repo_policy::verify_executable_identity().and_then(|()| {
                repo_policy::product_gate_plan::qualification::command(
                    &std::env::args().skip(2).collect::<Vec<_>>(),
                )
            })
        }),
        Some("verify-preflight") => Some(|| {
            repo_policy::verify_preflight(std::path::Path::new(
                "target/ripr/reports/policy-preflight.json",
            ))
        }),
        Some("qualification-scope") => Some(|| {
            repo_policy::verify_executable_identity().and_then(|()| {
                repo_policy::qualification_scope::command(
                    &std::env::args().skip(2).collect::<Vec<_>>(),
                )
            })
        }),
        Some("focused-selection") => Some(|| {
            repo_policy::focused_selection::command(&std::env::args().skip(2).collect::<Vec<_>>())
        }),
        _ => None,
    };
    let result = match (name.as_deref(), command) {
        (Some("check-positioning-language"), _) => check_positioning_language().map(|()| 0),
        (Some("docs-gate"), _) => repo_policy::enter_workspace_root()
            .and_then(|()| {
                repo_policy::docs_gate::command(
                    &std::env::args().skip(2).collect::<Vec<_>>(),
                )
            })
            .map(|()| 0),
        (Some("run-coverage"), _) => repo_policy::enter_workspace_root()
            .and_then(|()| repo_policy::coverage_diagnostics::run_coverage()),
        (_, Some(command)) => repo_policy::enter_workspace_root()
            .and_then(|()| command())
            .map(|()| 0),
        (_, None) => Err("usage: cargo policy check-workflows | check-agent-skills | check-executable-files | check-positioning-language | check-doc-roles | check-user-text --tree <path> | preflight | verify-preflight | docs-gate (--changed <path>... or --base <sha> --head <sha>) | qualification-scope capture|paths | qualification-plan <inputs> | focused-selection (changed paths on stdin) | python-wheel-applicability <event> <base-sha> <head-sha> | capture-coverage-failure | run-coverage".into()),
    };
    let code = match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("xtask: {error}");
            1
        }
    };
    if code != 0 {
        std::process::exit(code);
    }
}

fn check_positioning_language() -> Result<(), String> {
    // xtask scans and writes its report relative to the caller, even from a subdirectory.
    let scope = std::env::current_dir().map_err(|e| e.to_string())?;
    repo_policy::enter_workspace_root()?;
    repo_policy::verify_executable_identity()?;
    std::env::set_current_dir(scope).map_err(|e| e.to_string())?;
    repo_policy::positioning_language::check_positioning_language()
}
