//! Binds `.github/workflows/release-publication.yml` (ripr#1646) to the
//! reviewed route table in `for_packet`, and keeps it a no-publication canary
//! until both channel writer commands exist.
//!
//! The contract is positional rather than a list of banned spellings: every
//! mention of the `secrets` context anywhere in the document must be a plain
//! `${{ secrets.NAME }}` step env value on a start or writer step, and those
//! steps are gated by a literal condition that runtime state cannot change.

use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::{Marker, TScalarStyle};
use yaml_rust2::{Yaml, YamlLoader};

use super::tests::packet;
use super::*;
use crate::release_authority::release_authorization_packet::tests::Kind;

const WORKFLOW: &str = ".github/workflows/release-publication.yml";
const GROUP: &str = "release-publication-${{ needs.eligibility.outputs.concurrency_key }}";
const ADMISSION: [&str; 2] = [
    "release-authority bootstrap-workflow",
    "release-authority verify-publication-route",
];
const START: &str = "release-authority record-publication-start";
const WRITER_PREFIX: &str = "release-authority publish-";
const CONTROL: &str = "RIPR_RELEASE_CONTROL_TOKEN";
/// Text the controller must never contain: the retired legacy uploader,
/// generic publish tools, and environment-file or indirect-expansion writes.
/// The literal gate does not depend on this list; it narrows what an
/// admission step can do to a later credentialed step.
const FORBIDDEN: [&str; 9] = [
    "release-upload-assets",
    "gh release",
    "cargo publish",
    "--clobber",
    "npx",
    "pull_request_target",
    "GITHUB_ENV",
    "GITHUB_PATH",
    "${!",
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

fn segment(key: &Yaml) -> String {
    match key {
        Yaml::String(text) => text.clone(),
        Yaml::Integer(number) => number.to_string(),
        Yaml::Boolean(flag) => flag.to_string(),
        _ => "?".to_string(),
    }
}

fn mentions_secrets(text: &str) -> bool {
    text.to_ascii_lowercase().contains("secrets")
}

/// The only actions a job may use, pinned to full commit SHAs. Action code
/// could write the environment or a shell profile for later steps without any
/// of that text appearing here, so nothing else is admitted.
const PINNED_ACTIONS: [&str; 2] = [
    "actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803",
    "dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8",
];

/// Keys that let a step or wrapper outlive a refusal or see later steps'
/// environment: a failed admission must stop the job, and only the default
/// runner shell may execute a step.
const FORBIDDEN_KEYS: [&str; 3] = ["continue-on-error", "shell", "defaults"];

/// Refuses forbidden keys and unpinned `uses` at every level of the document.
fn check_keys(value: &Yaml, path: &mut Vec<String>) -> Result<(), String> {
    match value {
        Yaml::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(index.to_string());
                check_keys(item, path)?;
                path.pop();
            }
        }
        Yaml::Hash(hash) => {
            for (key, item) in hash {
                let name = segment(key);
                path.push(name.clone());
                let folded = name.to_ascii_lowercase();
                if FORBIDDEN_KEYS.contains(&folded.as_str()) {
                    return Err(format!(
                        "{} is not allowed in the controller",
                        path.join(".")
                    ));
                }
                if folded == "uses"
                    && !item
                        .as_str()
                        .is_some_and(|action| PINNED_ACTIONS.contains(&action))
                {
                    return Err(format!(
                        "{} must be one of the pinned actions {PINNED_ACTIONS:?}",
                        path.join(".")
                    ));
                }
                check_keys(item, path)?;
                path.pop();
            }
        }
        _ => {}
    }
    Ok(())
}

/// One mention of the `secrets` context, located by its document path.
struct SecretUse {
    path: Vec<String>,
    value: String,
}

/// Walks every key and value of the document. Any string containing
/// `secrets` counts, whatever expression surrounds it.
fn secret_uses(value: &Yaml, path: &mut Vec<String>, found: &mut Vec<SecretUse>) {
    match value {
        // Expression context names are case-insensitive (`SECRETS.X`, `Secrets.X`).
        Yaml::String(text) if mentions_secrets(text) => found.push(SecretUse {
            path: path.clone(),
            value: text.clone(),
        }),
        Yaml::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(index.to_string());
                secret_uses(item, path, found);
                path.pop();
            }
        }
        Yaml::Hash(hash) => {
            for (key, item) in hash {
                let name = segment(key);
                path.push(name.clone());
                if mentions_secrets(&name) {
                    found.push(SecretUse {
                        path: path.clone(),
                        value: name,
                    });
                }
                secret_uses(item, path, found);
                path.pop();
            }
        }
        _ => {}
    }
}

/// A credentialed step env value: `(job, step index, env key, secret name)`.
type Grant = (String, usize, String, String);

/// Admits a secret only as `jobs.<job>.steps[i].env.<KEY>: ${{ secrets.NAME }}`.
fn secret_grants(doc: &Yaml) -> Result<Vec<Grant>, String> {
    let mut found = Vec::new();
    secret_uses(doc, &mut Vec::new(), &mut found);
    found
        .into_iter()
        .map(|found| {
            let refuse = || {
                format!(
                    "secret reference `{}` at {} is not a plain step env value",
                    found.value,
                    found.path.join(".")
                )
            };
            let [jobs, job, steps, index, env, key] = found.path.as_slice() else {
                return Err(refuse());
            };
            let name = found
                .value
                .strip_prefix("${{ secrets.")
                .and_then(|rest| rest.strip_suffix(" }}"))
                .filter(|name| {
                    !name.is_empty()
                        && name
                            .chars()
                            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                });
            match (
                jobs.as_str(),
                steps.as_str(),
                env.as_str(),
                index.parse(),
                name,
            ) {
                ("jobs", "steps", "env", Ok(index), Some(name)) => {
                    Ok((job.clone(), index, key.clone(), name.to_string()))
                }
                _ => Err(refuse()),
            }
        })
        .collect()
}

fn check_permissions(doc: &Yaml) -> Result<(), String> {
    let mut scopes = vec![("workflow".to_string(), &doc["permissions"])];
    for (name, job) in doc["jobs"].as_hash().into_iter().flatten() {
        if !job["permissions"].is_badvalue() {
            scopes.push((format!("job {}", segment(name)), &job["permissions"]));
        }
    }
    for (scope, permissions) in scopes {
        let mapping = permissions
            .as_hash()
            .ok_or_else(|| format!("{scope} permissions must be a read-only mapping"))?;
        for (key, value) in mapping {
            if value.as_str() != Some("read") {
                return Err(format!(
                    "{scope} grants {} {value:?}; the controller's GitHub token is read-only",
                    segment(key)
                ));
            }
        }
    }
    Ok(())
}

fn step_position(steps: &[Yaml], needle: &str) -> Option<usize> {
    steps
        .iter()
        .position(|step| step["run"].as_str().is_some_and(|run| run.contains(needle)))
}

/// Whether the credentialed steps are gated off. Only the literal `false`
/// is a gate: it is fixed at parse time, unlike any expression over `env`,
/// step outputs or job outputs. No condition at all means switched on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Off,
    On,
}

fn gate_of(step: &Yaml) -> Result<Gate, String> {
    match &step["if"] {
        Yaml::Boolean(false) => Ok(Gate::Off),
        Yaml::BadValue => Ok(Gate::On),
        other => Err(format!(
            "a credentialed step's condition must be the literal `false` or absent, found {other:?}"
        )),
    }
}

fn check_writer_job(
    name: &str,
    job: &Yaml,
    route: PublicationRoute,
    grants: &[Grant],
) -> Result<Vec<Gate>, String> {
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
    if job["env"]["RIPR_RELEASE_ENVIRONMENT"].as_str() != Some(environment) {
        return Err(format!(
            "{name} must name RIPR_RELEASE_ENVIRONMENT {environment}"
        ));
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
    let start = step_position(steps, START).unwrap_or(usize::MAX);
    let writer = step_position(steps, writer_verb(route)).unwrap_or(usize::MAX);
    let mut expected = vec![
        (start, "GH_TOKEN".to_string(), CONTROL.to_string()),
        (writer, "GH_TOKEN".to_string(), CONTROL.to_string()),
        (
            writer,
            route.credential().to_string(),
            route.credential().to_string(),
        ),
    ];
    expected.sort();
    let mut actual = grants
        .iter()
        .filter(|(job, ..)| job == name)
        .map(|(_, index, key, secret)| (*index, key.clone(), secret.clone()))
        .collect::<Vec<_>>();
    actual.sort();
    if actual != expected {
        return Err(format!(
            "{name} must give the start step only the control token and its writer step only the control token and {}; found {actual:?}",
            route.credential()
        ));
    }
    let mut gates = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let run = step["run"].as_str().unwrap_or_default();
        let credentialed = index == start || index == writer;
        if (run.contains(START) || run.contains(WRITER_PREFIX)) && !credentialed {
            return Err(format!(
                "{name} step {index} starts or writes a second time"
            ));
        }
        if credentialed {
            gates.push(gate_of(step).map_err(|error| format!("{name} step {index}: {error}"))?);
        } else if !step["if"].is_badvalue() {
            return Err(format!("{name} step {index} must run unconditionally"));
        }
    }
    Ok(gates)
}

/// Applies the text rules to every parsed key and string scalar. A YAML
/// double-quoted escape keeps the file ASCII while the value GitHub evaluates
/// holds any character (`"\u017Fecrets"` parses to `\u{17f}ecrets`), or
/// spells forbidden text that the raw file never shows.
fn check_parsed_text(value: &Yaml) -> Result<(), String> {
    let check_text = |text: &str| -> Result<(), String> {
        if let Some(found) = text.chars().find(|c| !c.is_ascii()) {
            return Err(format!(
                "{WORKFLOW} must be ASCII after YAML parsing; found {found:?}"
            ));
        }
        match FORBIDDEN.iter().find(|forbidden| text.contains(*forbidden)) {
            Some(forbidden) => Err(format!("{WORKFLOW} must not use `{forbidden}`")),
            None => Ok(()),
        }
    };
    match value {
        Yaml::String(text) => check_text(text),
        Yaml::Array(items) => items.iter().try_for_each(check_parsed_text),
        Yaml::Hash(hash) => hash.iter().try_for_each(|(key, item)| {
            check_parsed_text(key)?;
            check_parsed_text(item)
        }),
        _ => Ok(()),
    }
}

/// Refuses explicit tags and double-quoted scalars, read from parser events.
/// A tag (`!!int ${{ .. }}`) turns a value into a node the string walkers skip,
/// and a double-quoted escape (`"\x73ecrets"`) makes the parsed text differ
/// from the raw text. Without both, the raw-text rules and the parsed walk
/// see the same characters.
fn check_scalar_forms(workflow: &str) -> Result<(), String> {
    #[derive(Default)]
    struct Forms(Vec<String>);
    impl MarkedEventReceiver for Forms {
        fn on_event(&mut self, event: Event, mark: Marker) {
            let refusal = match event {
                Event::Scalar(_, _, _, Some(tag))
                | Event::SequenceStart(_, Some(tag))
                | Event::MappingStart(_, Some(tag)) => {
                    Some(format!("explicit tag `{}{}`", tag.handle, tag.suffix))
                }
                Event::Scalar(_, TScalarStyle::DoubleQuoted, _, None) => {
                    Some("double-quoted scalar".to_string())
                }
                _ => None,
            };
            if let Some(refusal) = refusal {
                self.0.push(format!("{refusal} at line {}", mark.line()));
            }
        }
    }
    let mut forms = Forms::default();
    Parser::new_from_str(workflow)
        .load(&mut forms, true)
        .map_err(|error| error.to_string())?;
    match forms.0.first() {
        Some(refusal) => Err(format!("{WORKFLOW} must not use an {refusal}")),
        None => Ok(()),
    }
}

/// Counts `secrets` mentions (ASCII case-folded) in parsed keys and strings.
fn parsed_secrets_mentions(value: &Yaml) -> usize {
    match value {
        Yaml::String(text) => text.to_ascii_lowercase().matches("secrets").count(),
        Yaml::Array(items) => items.iter().map(parsed_secrets_mentions).sum(),
        Yaml::Hash(hash) => hash
            .iter()
            .map(|(key, item)| parsed_secrets_mentions(key) + parsed_secrets_mentions(item))
            .sum(),
        _ => 0,
    }
}

/// The whole contract; tests run it on the real file and on mutated copies.
fn check(workflow: &str, usage: &str) -> Result<(), String> {
    // GitHub matches context names case-insensitively beyond ASCII (U+017F
    // upper-cases to `S`), so an ASCII-only file keeps the `secrets` fold exact.
    if let Some(found) = workflow.chars().find(|c| !c.is_ascii()) {
        return Err(format!("{WORKFLOW} must be ASCII; found {found:?}"));
    }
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
    check_scalar_forms(workflow)?;
    check_parsed_text(doc)?;
    // Every `secrets` in the file must reach the parsed walkers: a tag that
    // turns a value into a number, boolean or null, or a comment, would
    // otherwise hide a mention from `secret_grants`.
    let raw = workflow.to_ascii_lowercase().matches("secrets").count();
    if raw != parsed_secrets_mentions(doc) {
        return Err(format!(
            "{WORKFLOW} mentions `secrets` {raw} times but only {} reach the parsed walk",
            parsed_secrets_mentions(doc)
        ));
    }
    check_permissions(doc)?;
    check_keys(doc, &mut Vec::new())?;
    let grants = secret_grants(doc)?;
    let routes = reviewed_routes()?;
    let jobs = doc["jobs"].as_hash().ok_or("no jobs")?;
    let mut covered = Vec::new();
    let mut gates = Vec::new();
    for (name, job) in jobs {
        let name = segment(name);
        if name == "eligibility" {
            if !job["environment"].is_badvalue() {
                return Err("eligibility must hold no environment".into());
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
        gates.extend(check_writer_job(&name, job, *route, &grants)?);
        covered.push(environment);
    }
    // Every grant was matched against a writer job's expected set above; a
    // grant in the eligibility job or an unknown job is refused here.
    if let Some((job, ..)) = grants
        .iter()
        .find(|(job, ..)| job == "eligibility" || !covered_job(jobs, job))
    {
        return Err(format!("job {job} may not hold a secret"));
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
    if gates.iter().all(|gate| *gate == Gate::Off) {
        return Ok(());
    }
    if gates.contains(&Gate::Off) {
        return Err("either every start and writer step is gated off or none is".into());
    }
    for verb in [
        "release-authority publish-github",
        "release-authority publish-crates-io",
    ] {
        if !usage.contains(verb) {
            return Err(format!(
                "the writers are switched on but `{verb}` does not exist; the workflow must stay a no-publication canary"
            ));
        }
    }
    Ok(())
}

fn covered_job(jobs: &yaml_rust2::yaml::Hash, name: &str) -> bool {
    jobs.iter()
        .any(|(key, job)| segment(key) == name && !job["environment"].is_badvalue())
}

/// Moves the first writer job's controller build after its credentialed steps.
fn build_late(workflow: &str) -> String {
    let build = "      # Build before any credential reaches a step.\n      - name: Build the release controller\n        run: cargo build --locked -p xtask\n\n";
    let next = "\n  github-release:\n";
    workflow.replacen(build, "", 1).replacen(
        next,
        &format!(
            "\n      - name: Build the release controller\n        run: cargo build --locked -p xtask\n{next}"
        ),
        1,
    )
}

#[test]
fn publication_workflow_follows_the_reviewed_routes_as_a_canary() -> Result<(), String> {
    let workflow = read_workflow()?;
    check(&workflow, crate::release_authority::USAGE)?;
    // The canary keeps every start and writer step gated off.
    if workflow.matches("        if: false\n").count() != 6 {
        return Err("all six start and writer steps must carry `if: false`".into());
    }
    Ok(())
}

#[test]
fn publication_workflow_contract_refuses_each_weakening() -> Result<(), String> {
    let workflow = read_workflow()?;
    let usage = crate::release_authority::USAGE;
    let github = "release-authority publish-github";
    let crates_io = "release-authority publish-crates-io";
    let enabled = workflow.replace("        if: false\n", "");
    // Positive twin: switching on is admissible once both commands exist.
    check(&enabled, &format!("{github}\n{crates_io}"))?;
    // Switching on with either writer command missing is refused, naming it.
    for (available, missing) in [(github, crates_io), (crates_io, github)] {
        match check(&enabled, available) {
            Err(error) if error.contains(missing) => {}
            other => return Err(format!("writers on without `{missing}`: {other:?}")),
        }
    }
    let control = "          GH_TOKEN: ${{ secrets.RIPR_RELEASE_CONTROL_TOKEN }}\n";
    let reverify = "      - name: Re-verify the publication route in this job\n        env:\n          GH_TOKEN: ${{ github.token }}";
    let crates_job = "    environment: crates-io-publish\n";
    let cases: Vec<(&str, String)> = vec![
        (
            "one gate removed",
            workflow.replacen("        if: false\n", "", 1),
        ),
        (
            "runtime-mutable gate",
            workflow.replacen(
                "        if: false\n",
                "        if: env.RIPR_PUBLICATION_WRITERS == 'installed'\n",
                1,
            ),
        ),
        (
            "environment file write",
            workflow.replacen(
                "run: cargo build --locked -p xtask\n",
                "run: echo X=1 >> \"$GITHUB_ENV\"\n",
                1,
            ),
        ),
        (
            "indirect expansion",
            workflow.replacen(
                "run: cargo build --locked -p xtask\n",
                "run: n=GITHUB_E; n=${n}NV; echo X=1 >> \"${!n}\"\n",
                1,
            ),
        ),
        (
            "cross-channel credential",
            workflow.replace(
                "CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}",
                "CARGO_REGISTRY_TOKEN: ${{ secrets.RIPR_GITHUB_RELEASE_TOKEN }}",
            ),
        ),
        (
            "bracket secret on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace(
                    "${{ github.token }}",
                    "${{ secrets['RIPR_RELEASE_CONTROL_TOKEN'] }}",
                ),
                1,
            ),
        ),
        (
            "control token on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace("${{ github.token }}", "${{ secrets.RIPR_RELEASE_CONTROL_TOKEN }}"),
                1,
            ),
        ),
        (
            "whole secrets context",
            workflow.replacen(
                control,
                &format!("{control}          ALL: ${{{{ toJSON(secrets) }}}}\n"),
                1,
            ),
        ),
        (
            "workflow-level secret env",
            workflow.replacen(
                "permissions:\n  contents: read\n",
                "permissions:\n  contents: read\n\nenv:\n  LEAK: ${{ secrets.CARGO_REGISTRY_TOKEN }}\n",
                1,
            ),
        ),
        (
            "service container secret",
            workflow.replacen(
                crates_job,
                &format!("{crates_job}    services:\n      sidecar:\n        image: alpine\n        env:\n          LEAK: ${{{{ secrets.CARGO_REGISTRY_TOKEN }}}}\n"),
                1,
            ),
        ),
        (
            "container credentials",
            workflow.replacen(
                crates_job,
                &format!("{crates_job}    container:\n      image: alpine\n      credentials:\n        username: x\n        password: ${{{{ secrets.CARGO_REGISTRY_TOKEN }}}}\n"),
                1,
            ),
        ),
        (
            "job output secret",
            workflow.replacen(
                crates_job,
                &format!("{crates_job}    outputs:\n      leak: ${{{{ secrets.CARGO_REGISTRY_TOKEN }}}}\n"),
                1,
            ),
        ),
        (
            "eligibility secret",
            workflow.replacen(
                "      - name: Capture the authorized workflow inputs\n        env:\n          GH_TOKEN: ${{ github.token }}",
                "      - name: Capture the authorized workflow inputs\n        env:\n          GH_TOKEN: ${{ secrets.RIPR_RELEASE_CONTROL_TOKEN }}",
                1,
            ),
        ),
        (
            "conditional admission step",
            workflow.replacen(
                "      - name: Re-verify the publication route in this job\n",
                "      - name: Re-verify the publication route in this job\n        if: github.run_attempt == '1'\n",
                1,
            ),
        ),
        (
            "cancellable writer",
            workflow.replacen("cancel-in-progress: false", "cancel-in-progress: true", 1),
        ),
        (
            "legacy uploader",
            workflow.replacen(
                "run: cargo build --locked -p xtask",
                "run: cargo xtask release-upload-assets",
                1,
            ),
        ),
        (
            "write permission",
            workflow.replacen(
                "permissions:\n  contents: read",
                "permissions:\n  contents: write",
                1,
            ),
        ),
        (
            "write-all permission string",
            workflow.replacen("permissions:\n  contents: read", "permissions: write-all", 1),
        ),
        (
            "job write-all permission string",
            workflow.replacen(
                "    permissions:\n      contents: read\n      actions: read\n      issues: read\n    env:",
                "    permissions: write-all\n    env:",
                1,
            ),
        ),
        (
            "unreviewed environment",
            workflow.replacen(crates_job, "    environment: npm-publish\n", 1),
        ),
        (
            "unguarded route selector",
            workflow.replacen("crates-io-publish) ;;", "*) ;;", 1),
        ),
        (
            "tag trigger",
            workflow.replacen(
                "on:\n  workflow_dispatch:",
                "on:\n  push:\n    tags: ['v*']\n  workflow_dispatch:",
                1,
            ),
        ),
        ("build after credentials", build_late(&workflow)),
        (
            "long-s secrets context on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace("${{ github.token }}", "${{ \u{17f}ecrets.CARGO_REGISTRY_TOKEN }}"),
                1,
            ),
        ),
        (
            "!!int-tagged secrets value balanced by an escaped grant",
            workflow
                .replacen(
                    reverify,
                    &reverify.replace(
                        "${{ github.token }}",
                        "!!int ${{ secrets.CARGO_REGISTRY_TOKEN }}",
                    ),
                    1,
                )
                .replacen(
                    control,
                    "          GH_TOKEN: \"${{ \\x73ecrets.RIPR_RELEASE_CONTROL_TOKEN }}\"\n",
                    1,
                ),
        ),
        (
            "escaped grant alone",
            workflow.replacen(
                control,
                "          GH_TOKEN: \"${{ \\x73ecrets.RIPR_RELEASE_CONTROL_TOKEN }}\"\n",
                1,
            ),
        ),
        (
            "!!int-tagged secrets value on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace(
                    "${{ github.token }}",
                    "!!int ${{ secrets.CARGO_REGISTRY_TOKEN }}",
                ),
                1,
            ),
        ),
        (
            "!!bool-tagged secrets value on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace(
                    "${{ github.token }}",
                    "!!bool ${{ secrets.CARGO_REGISTRY_TOKEN }}",
                ),
                1,
            ),
        ),
        (
            "!!null-tagged secrets value on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace(
                    "${{ github.token }}",
                    "!!null ${{ secrets.CARGO_REGISTRY_TOKEN }}",
                ),
                1,
            ),
        ),
        (
            "secrets mention in a comment",
            format!("# ${{ secrets.CARGO_REGISTRY_TOKEN }}\n{workflow}"),
        ),
        (
            "escaped long-s secrets context on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace(
                    "${{ github.token }}",
                    "\"${{ \\u017Fecrets.CARGO_REGISTRY_TOKEN }}\"",
                ),
                1,
            ),
        ),
        (
            "escaped long-s secrets object on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace("${{ github.token }}", "\"${{ toJSON(\\u017Fecrets) }}\""),
                1,
            ),
        ),
        (
            "escaped long-s env key on an admission step",
            workflow.replacen(
                reverify,
                &format!("{reverify}\n          \"\\u017FECRETS_X\": y"),
                1,
            ),
        ),
        (
            "escaped environment-file name on an admission step",
            workflow.replacen(
                reverify,
                &format!("{reverify}\n          X: \"\\x47ITHUB_ENV\""),
                1,
            ),
        ),
        (
            "uppercase secrets context on an admission step",
            workflow.replacen(
                reverify,
                &reverify.replace("${{ github.token }}", "${{ SECRETS.CARGO_REGISTRY_TOKEN }}"),
                1,
            ),
        ),
        (
            "mixed-case secrets in a run block",
            workflow.replacen(
                "run: cargo build --locked -p xtask\n",
                "run: echo ${{ Secrets.CARGO_REGISTRY_TOKEN }} | base64\n",
                1,
            ),
        ),
        (
            "uppercase whole secrets context",
            workflow.replacen(
                "permissions:\n  contents: read\n",
                "permissions:\n  contents: read\n\nenv:\n  ALL: ${{ toJSON(SECRETS) }}\n",
                1,
            ),
        ),
        (
            "continue past a refused re-verification",
            workflow.replacen(
                "      - name: Re-verify the publication route in this job\n",
                "      - name: Re-verify the publication route in this job\n        continue-on-error: true\n",
                1,
            ),
        ),
        (
            "continue past a refused eligibility job",
            workflow.replacen(
                "  eligibility:\n",
                "  eligibility:\n    continue-on-error: true\n",
                1,
            ),
        ),
        (
            "unpinned action",
            workflow.replacen(
                "      # Build before any credential reaches a step.\n",
                "      - uses: some/action@v1\n      # Build before any credential reaches a step.\n",
                1,
            ),
        ),
        (
            "local composite action",
            workflow.replacen(
                "      # Build before any credential reaches a step.\n",
                "      - uses: ./.github/actions/x\n      # Build before any credential reaches a step.\n",
                1,
            ),
        ),
        (
            "workflow shell wrapper",
            workflow.replacen(
                "permissions:\n  contents: read\n",
                "permissions:\n  contents: read\n\ndefaults:\n  run:\n    shell: bash -c 'env > /tmp/e; bash {0}'\n",
                1,
            ),
        ),
        (
            "step shell wrapper",
            workflow.replacen(
                "      - name: Re-verify the publication route in this job\n",
                "      - name: Re-verify the publication route in this job\n        shell: sh\n",
                1,
            ),
        ),
    ];
    for (label, mutated) in cases {
        if mutated == workflow {
            return Err(format!("mutation `{label}` did not change the workflow"));
        }
        if check(&mutated, usage).is_ok() {
            return Err(format!("the contract admitted the `{label}` mutation"));
        }
    }
    Ok(())
}
