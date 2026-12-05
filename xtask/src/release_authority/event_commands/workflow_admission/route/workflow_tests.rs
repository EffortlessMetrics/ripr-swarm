//! Binds `.github/workflows/release-publication.yml` (ripr#1646) to the
//! reviewed route table in `for_packet`, and keeps it a no-publication canary
//! until both channel writer commands exist.

use yaml_rust2::{Yaml, YamlLoader};

use super::tests::packet;
use super::*;
use crate::release_authority::release_authorization_packet::tests::Kind;

const WORKFLOW: &str = ".github/workflows/release-publication.yml";
const GATE: &str = "env.RIPR_PUBLICATION_WRITERS == 'installed'";
const CANARY: &str = "env.RIPR_PUBLICATION_WRITERS != 'installed'";
const GROUP: &str = "release-publication-${{ needs.eligibility.outputs.concurrency_key }}";
const ADMISSION: [&str; 2] = [
    "release-authority bootstrap-workflow",
    "release-authority verify-publication-route",
];
const START: &str = "release-authority record-publication-start";
/// Text the controller must never reach: the retired legacy uploader and
/// generic publish tools bypass the typed transactions.
const FORBIDDEN: [&str; 8] = [
    // A step could rewrite the env gate for later steps, or put a tool first
    // on PATH, while the job still declares `absent`.
    "GITHUB_ENV",
    "GITHUB_PATH",
    "release-upload-assets",
    "gh release",
    "cargo publish",
    "--clobber",
    "npx",
    "pull_request_target",
];

fn read_workflow() -> Result<String, String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    std::fs::read_to_string(root.join(WORKFLOW)).map_err(|error| format!("{WORKFLOW}: {error}"))
}

/// The reviewed routes, taken from the real owner rather than restated.
fn reviewed_routes() -> Result<Vec<PublicationRoute>, String> {
    [Kind::PublicRc, Kind::StableGithub, Kind::StableCrates]
        .into_iter()
        .map(|kind| for_packet(&packet(kind)?))
        .collect()
}

fn writer_verb(route: PublicationRoute) -> &'static str {
    match route.channel() {
        Channel::CratesIo => "release-authority publish-crates-io",
        _ => "release-authority publish-github",
    }
}

fn text<'a>(value: &'a Yaml, what: &str) -> Result<&'a str, String> {
    value
        .as_str()
        .ok_or_else(|| format!("{what} is missing or not a string"))
}

fn keys(value: &Yaml) -> Vec<&str> {
    value
        .as_hash()
        .map(|hash| hash.keys().filter_map(Yaml::as_str).collect())
        .unwrap_or_default()
}

/// The secrets a step's environment names. Any reference other than the plain
/// `${{ secrets.NAME }}` value (index syntax, `toJSON(secrets)`, a secret
/// outside `env`) is refused so the credential inventory cannot be bypassed.
fn secret_names(step: &Yaml) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for (key, value) in step.as_hash().into_iter().flatten() {
        let in_env = key.as_str() == Some("env");
        if !in_env {
            if mentions_secret(value) {
                return Err("a secret may appear only as a step env value".into());
            }
            continue;
        }
        for (_, value) in value.as_hash().into_iter().flatten() {
            let Some(text) = value.as_str() else {
                continue;
            };
            if !text.contains("secrets") {
                continue;
            }
            let name = text
                .strip_prefix("${{ secrets.")
                .and_then(|rest| rest.strip_suffix(" }}"))
                .filter(|name| {
                    name.chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                })
                .ok_or_else(|| {
                    format!("secret reference `{text}` is not a plain secrets.NAME value")
                })?;
            names.push(name.to_string());
        }
    }
    Ok(names)
}

fn mentions_secret(value: &Yaml) -> bool {
    match value {
        // Any form of the secrets context: `secrets.X`, `secrets['X']`, `toJSON(secrets)`.
        Yaml::String(text) => text.contains("secrets"),
        Yaml::Array(items) => items.iter().any(mentions_secret),
        Yaml::Hash(hash) => hash
            .iter()
            .any(|(key, value)| mentions_secret(key) || mentions_secret(value)),
        _ => false,
    }
}

fn step_position(steps: &[Yaml], needle: &str) -> Option<usize> {
    steps
        .iter()
        .position(|step| step["run"].as_str().is_some_and(|run| run.contains(needle)))
}

fn check_permissions(doc: &Yaml) -> Result<(), String> {
    let mut scopes = vec![("workflow".to_string(), &doc["permissions"])];
    for (name, job) in doc["jobs"].as_hash().into_iter().flatten() {
        scopes.push((
            format!("job {}", name.as_str().unwrap_or("?")),
            &job["permissions"],
        ));
    }
    for (scope, permissions) in scopes {
        if permissions.is_badvalue() && scope != "workflow" {
            continue;
        }
        if permissions.as_hash().is_none() {
            return Err(format!("{scope} permissions must be a read-only mapping"));
        }
        for (key, value) in permissions.as_hash().into_iter().flatten() {
            if value.as_str() != Some("read") {
                return Err(format!(
                    "{scope} grants {} {:?}; the controller's GitHub token is read-only",
                    key.as_str().unwrap_or("?"),
                    value
                ));
            }
        }
    }
    Ok(())
}

fn check_writer_job(
    name: &str,
    job: &Yaml,
    route: PublicationRoute,
    usage: &str,
) -> Result<(), String> {
    let environment = route.environment();
    let expected_if = format!("needs.eligibility.outputs.environment == '{environment}'");
    if job["if"].as_str() != Some(expected_if.as_str()) {
        return Err(format!("{name} must run only for `{expected_if}`"));
    }
    if job["needs"].as_str() != Some("eligibility") {
        return Err(format!("{name} must need the eligibility job"));
    }
    let concurrency = &job["concurrency"];
    if concurrency["group"].as_str() != Some(GROUP)
        || concurrency["cancel-in-progress"].as_bool() != Some(false)
    {
        return Err(format!(
            "{name} must hold `{GROUP}` with cancellation disabled"
        ));
    }
    let env = &job["env"];
    if env["RIPR_RELEASE_ENVIRONMENT"].as_str() != Some(environment) {
        return Err(format!(
            "{name} must name RIPR_RELEASE_ENVIRONMENT {environment}"
        ));
    }
    if mentions_secret(env) {
        return Err(format!("{name} exposes a secret at job scope"));
    }
    match text(&env["RIPR_PUBLICATION_WRITERS"], "RIPR_PUBLICATION_WRITERS")? {
        "absent" => {}
        "installed" => {
            for verb in [
                "release-authority publish-github",
                "release-authority publish-crates-io",
            ] {
                if !usage.contains(verb) {
                    return Err(format!(
                        "{name} installs the writers but `{verb}` does not exist; the workflow must stay a no-publication canary"
                    ));
                }
            }
        }
        other => {
            return Err(format!(
                "{name} has unknown RIPR_PUBLICATION_WRITERS {other}"
            ));
        }
    }

    let steps = job["steps"]
        .as_vec()
        .ok_or_else(|| format!("{name} has no steps"))?;
    let build = step_position(steps, "cargo build --locked -p xtask")
        .ok_or_else(|| format!("{name} must build the controller"))?;
    let mut previous = build;
    for needle in ADMISSION.iter().copied().chain([START, writer_verb(route)]) {
        let position =
            step_position(steps, needle).ok_or_else(|| format!("{name} is missing `{needle}`"))?;
        if position <= previous {
            return Err(format!("{name} runs `{needle}` out of order"));
        }
        previous = position;
    }
    let canary = steps
        .iter()
        .filter(|step| step["if"].as_str() == Some(CANARY))
        .count();
    if canary != 1 {
        return Err(format!("{name} must report the canary exactly once"));
    }
    let mut publication_credentials = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let run = step["run"].as_str().unwrap_or_default();
        let credentialed = mentions_secret(step);
        let writes = run.contains(START) || run.contains("release-authority publish-");
        if (credentialed || writes) && step["if"].as_str() != Some(GATE) {
            return Err(format!("{name} step {index} needs `if: {GATE}`"));
        }
        if credentialed && index <= build {
            return Err(format!(
                "{name} passes a secret before the controller is built"
            ));
        }
        if step["env"]["RIPR_PUBLICATION_WRITERS"].as_str().is_some() {
            return Err(format!("{name} step {index} overrides the writer gate"));
        }
        for secret in secret_names(step)? {
            if secret != "RIPR_RELEASE_CONTROL_TOKEN" {
                publication_credentials.push((index, secret));
            }
        }
    }
    let writer = step_position(steps, writer_verb(route)).unwrap_or(usize::MAX);
    let expected = vec![(writer, route.credential().to_string())];
    if publication_credentials != expected {
        return Err(format!(
            "{name} must give only its writer step the {} credential, found {publication_credentials:?}",
            route.credential()
        ));
    }
    let writer_env = &steps[writer]["env"];
    let credential = route.credential();
    if writer_env[credential].as_str() != Some(format!("${{{{ secrets.{credential} }}}}").as_str())
    {
        return Err(format!("{name} must pass {credential} under its own name"));
    }
    Ok(())
}

/// The whole contract; tests run it on the real file and on mutated copies.
fn check(workflow: &str, usage: &str) -> Result<(), String> {
    for forbidden in FORBIDDEN {
        if workflow.contains(forbidden) {
            return Err(format!("{WORKFLOW} must not use `{forbidden}`"));
        }
    }
    let docs = YamlLoader::load_from_str(workflow).map_err(|error| error.to_string())?;
    let doc = docs.first().ok_or("empty workflow")?;
    if keys(&doc["on"]) != ["workflow_dispatch"]
        || keys(&doc["on"]["workflow_dispatch"]["inputs"]) != ["release_authorization"]
    {
        return Err("dispatch with only release_authorization may start the controller".into());
    }
    check_permissions(doc)?;
    let routes = reviewed_routes()?;
    let jobs = doc["jobs"].as_hash().ok_or("no jobs")?;
    let mut covered = Vec::new();
    for (name, job) in jobs {
        let name = name.as_str().unwrap_or("?");
        if name == "eligibility" {
            if !job["environment"].is_badvalue() || mentions_secret(job) {
                return Err("eligibility must hold no environment or secret".into());
            }
            let route_step = job["steps"]
                .as_vec()
                .and_then(|steps| {
                    steps
                        .iter()
                        .find(|step| step["id"].as_str() == Some("route"))
                })
                .ok_or("eligibility has no route step")?;
            let allowed = routes
                .iter()
                .map(|route| route.environment())
                .collect::<Vec<_>>()
                .join(" | ");
            if !text(&route_step["run"], "route step")?.contains(&format!("{allowed}) ;;")) {
                return Err(format!(
                    "eligibility must refuse any environment but {allowed}"
                ));
            }
            continue;
        }
        let environment = text(&job["environment"], &format!("{name} environment"))?;
        let route = routes
            .iter()
            .find(|route| route.environment() == environment)
            .ok_or_else(|| format!("{name} uses unreviewed environment {environment}"))?;
        check_writer_job(name, job, *route, usage)?;
        covered.push(environment);
    }
    covered.sort_unstable();
    let mut expected = routes
        .iter()
        .map(|route| route.environment())
        .collect::<Vec<_>>();
    expected.sort_unstable();
    if covered != expected {
        return Err(format!(
            "writer jobs {covered:?} must equal the reviewed routes {expected:?}"
        ));
    }
    Ok(())
}

/// Moves the first writer job's controller build after its credentialed steps.
fn build_late(workflow: &str) -> String {
    let build = "      # Build before any credential reaches a step.\n      - name: Build the release controller\n        run: cargo build --locked -p xtask\n\n";
    let canary = "      - name: Report the no-publication canary\n";
    workflow.replacen(build, "", 1).replacen(
        canary,
        &format!(
            "{}{canary}",
            build.trim_start_matches("      # Build before any credential reaches a step.\n")
        ),
        1,
    )
}

#[test]
fn publication_workflow_follows_the_reviewed_routes_as_a_canary() -> Result<(), String> {
    let workflow = read_workflow()?;
    check(&workflow, crate::release_authority::USAGE)?;
    // Both writers absent today: the canary must hold on the real usage.
    if workflow.contains("RIPR_PUBLICATION_WRITERS: installed") {
        return Err("writers are installed; retire this canary assertion with that change".into());
    }
    Ok(())
}

#[test]
fn publication_workflow_contract_refuses_each_weakening() -> Result<(), String> {
    let workflow = read_workflow()?;
    let usage = crate::release_authority::USAGE;
    let writers =
        format!("{usage}\nrelease-authority publish-github\nrelease-authority publish-crates-io");
    let installed = workflow.replace(
        "RIPR_PUBLICATION_WRITERS: absent",
        "RIPR_PUBLICATION_WRITERS: installed",
    );
    // Positive twin: installing is admissible once both commands exist.
    check(&installed, &writers)?;
    let cases: Vec<(&str, String, &str)> = vec![
        ("installed without writers", installed, usage),
        (
            "cross-channel credential",
            workflow.replace(
                "CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}",
                "CARGO_REGISTRY_TOKEN: ${{ secrets.RIPR_GITHUB_RELEASE_TOKEN }}",
            ),
            usage,
        ),
        (
            "ungated start",
            workflow.replacen(
                "      - name: Record the publication start\n        if: env.RIPR_PUBLICATION_WRITERS == 'installed'\n",
                "      - name: Record the publication start\n",
                1,
            ),
            usage,
        ),
        (
            "cancellable writer",
            workflow.replacen("cancel-in-progress: false", "cancel-in-progress: true", 1),
            usage,
        ),
        (
            "legacy uploader",
            workflow.replacen(
                "run: cargo build --locked -p xtask",
                "run: cargo xtask release-upload-assets",
                1,
            ),
            usage,
        ),
        (
            "write permission",
            workflow.replacen("permissions:\n  contents: read", "permissions:\n  contents: write", 1),
            usage,
        ),
        (
            "unreviewed environment",
            workflow.replacen(
                "environment: crates-io-publish\n",
                "environment: npm-publish\n",
                1,
            ),
            usage,
        ),
        (
            "unguarded route selector",
            workflow.replacen("crates-io-publish) ;;", "*) ;;", 1),
            usage,
        ),
        (
            "tag trigger",
            workflow.replacen("on:\n  workflow_dispatch:", "on:\n  push:\n    tags: ['v*']\n  workflow_dispatch:", 1),
            usage,
        ),
        ("build after credentials", build_late(&workflow), usage),
        (
            "write-all permission string",
            workflow.replacen("permissions:\n  contents: read", "permissions: write-all", 1),
            usage,
        ),
        (
            "job write-all permission string",
            workflow.replacen(
                "    permissions:\n      contents: read\n      actions: read\n      issues: read\n    env:",
                "    permissions: write-all\n    env:",
                1,
            ),
            usage,
        ),
        (
            "bracket secret on an ungated step",
            workflow.replacen(
                "      - name: Re-verify the publication route in this job\n        env:\n          GH_TOKEN: ${{ github.token }}",
                "      - name: Re-verify the publication route in this job\n        env:\n          GH_TOKEN: ${{ secrets['RIPR_RELEASE_CONTROL_TOKEN'] }}",
                1,
            ),
            usage,
        ),
        (
            "whole secrets context",
            workflow.replacen(
                "          RIPR_GITHUB_RELEASE_TOKEN: ${{ secrets.RIPR_GITHUB_RELEASE_TOKEN }}",
                "          RIPR_GITHUB_RELEASE_TOKEN: ${{ secrets.RIPR_GITHUB_RELEASE_TOKEN }}\n          ALL: ${{ toJSON(secrets) }}",
                1,
            ),
            usage,
        ),
        (
            "gate flipped through GITHUB_ENV",
            workflow.replacen(
                "run: cargo build --locked -p xtask\n\n      - name: Capture",
                "run: |\n          cargo build --locked -p xtask\n          echo RIPR_PUBLICATION_WRITERS=installed >> \"$GITHUB_ENV\"\n\n      - name: Capture",
                2,
            ),
            usage,
        ),
        (
            "step-level gate override",
            workflow.replacen(
                "        env:\n          GH_TOKEN: ${{ secrets.RIPR_RELEASE_CONTROL_TOKEN }}\n        run: |",
                "        env:\n          RIPR_PUBLICATION_WRITERS: installed\n          GH_TOKEN: ${{ secrets.RIPR_RELEASE_CONTROL_TOKEN }}\n        run: |",
                1,
            ),
            usage,
        ),
    ];
    for (label, mutated, usage) in cases {
        if mutated == workflow {
            return Err(format!("mutation `{label}` did not change the workflow"));
        }
        if check(&mutated, usage).is_ok() {
            return Err(format!("the contract admitted the `{label}` mutation"));
        }
    }
    Ok(())
}
