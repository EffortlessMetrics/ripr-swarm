//! Human and JSON projections of [`CanonicalNextActionV1`].
//!
//! Both projections derive from the same normalized DTO: JSON serializes it,
//! and the human block formats the same fields in the same order. Control 9
//! pins their agreement on subject, class, command identity, reason, and
//! limitations, and control 8 pins that no projection emits a command string
//! for a non-executable action.
//!
//! Producer adapters live with their producers: the check adapter in
//! [`crate::output::human`] triage, the card adapter in
//! [`crate::app::repair_card`], the status adapter in
//! [`crate::app::agent_status`].

use crate::agent::loop_commands::{bound_root, shell_arg};
use crate::domain::{CanonicalNextActionV1, NextActionDiffSource, NextActionStop};
use crate::output::human::plain_repair_card_user_wording;
use std::path::Path;

/// Placeholder for a retry line when the user must supply one item id (#9006).
pub(crate) const SELECT_ITEM_RETRY_PLACEHOLDER: &str = "<item-id>";

/// The machine projection as a JSON value for envelope embedding. A DTO
/// that cannot serialize degrades to null rather than breaking the envelope.
pub(crate) fn render_next_action_json_value(action: &CanonicalNextActionV1) -> serde_json::Value {
    serde_json::to_value(action).unwrap_or(serde_json::Value::Null)
}

/// Append `"canonical_next_action"` as the last top-level member of a
/// rendered JSON object, keeping the document's own formatting. Used by the
/// navigation-aware check JSON adapter after stamping `source_subject`, so
/// classification goldens can strip this one suffix without a round-trip.
pub(crate) fn append_canonical_next_action_member(
    rendered: String,
    action: &CanonicalNextActionV1,
) -> String {
    let Ok(value) = serde_json::to_string(action) else {
        return rendered;
    };
    append_top_level_json_object_member(rendered, "canonical_next_action", &value)
}

/// Append one more compact top-level member (#11976) before the document
/// closes. Callers attach it before `canonical_next_action` so that member
/// stays last.
pub(crate) fn append_top_level_member(
    rendered: String,
    name: &str,
    value: &serde_json::Value,
) -> String {
    let Ok(compact) = serde_json::to_string(value) else {
        return rendered;
    };
    append_top_level_json_object_member(rendered, name, &compact)
}

fn append_top_level_json_object_member(rendered: String, name: &str, compact_json: &str) -> String {
    let trimmed = rendered.trim_end();
    let Some(body) = trimmed.strip_suffix('}') else {
        return rendered;
    };
    let body = body.trim_end();
    let separator = if body.ends_with('{') { "" } else { "," };
    let newline = if rendered.ends_with('\n') { "\n" } else { "" };
    format!("{body}{separator}\n  \"{name}\": {compact_json}\n}}{newline}")
}

/// Render the machine projection as pretty JSON with one trailing newline,
/// the same normalization every renderer emits. Envelopes embed
/// [`render_next_action_json_value`]; this is the standalone document form.
#[cfg(test)]
fn render_next_action_json(action: &CanonicalNextActionV1) -> Result<String, String> {
    serde_json::to_string_pretty(action)
        .map(|mut rendered| {
            rendered.push('\n');
            rendered
        })
        .map_err(|error| format!("failed to render canonical next action JSON: {error}"))
}

/// Render the human projection: the same DTO fields as a deterministic
/// `next action` block in card-prose style. Executable actions name their
/// referenced command; stopped actions name their typed stop. No branch
/// emits a command display for a non-executable action (control 8).
///
/// Route strings keep their portable DTO spelling here. CLI surfaces that
/// print this block for copy/paste must use
/// [`render_next_action_human_at_root`] so every rendered `ripr` route binds
/// the selected root (#6304 paste-robustness).
pub(crate) fn render_next_action_human(action: &CanonicalNextActionV1) -> String {
    render_next_action_human_inner(action, None)
}

/// [`render_next_action_human`] with every rendered `ripr` route bound to
/// `root` (#3999): a pasted route analyzes the repository that was selected
/// when it was rendered, not the directory it is later pasted into. Already
/// root-bound displays pass through unchanged.
pub(crate) fn render_next_action_human_at_root(
    action: &CanonicalNextActionV1,
    root: &Path,
) -> String {
    let bound = bound_root(&root.to_string_lossy());
    render_next_action_human_inner(action, Some(bound.as_str()))
}

/// The plain-words next step of a canonical action, for a reader who has not
/// learned ripr's vocabulary: one `Next:` line naming a command to run, or why
/// there is none. The producer, subject, transition and non-claim rows stay in
/// [`render_next_action_human_at_root`] (`--verbose`) and in the JSON; this
/// view never changes the action, only how it is spoken.
pub(crate) fn render_next_action_plain_at_root(
    action: &CanonicalNextActionV1,
    root: Option<&Path>,
) -> Vec<String> {
    let bound = root.map(|root| bound_root(&root.to_string_lossy()));
    let bound = bound.as_deref();
    let mut out = Vec::new();
    if let Some(command) = action.command() {
        let display = bind_route_root(&command.display, bound);
        out.push(format!("  Next: {display}"));
        if bound.is_some()
            && let Some(pair) = powershell_pair_line(&display)
        {
            out.push(pair);
        }
        return out;
    }
    let route_line = |lead: &str, route: &str| -> Vec<String> {
        let route = bind_route_root(route, bound);
        let mut lines = vec![format!("  Next: {lead}: {route}")];
        if bound.is_some()
            && let Some(pair) = powershell_pair_line(&route)
        {
            lines.push(pair);
        }
        lines
    };
    match action.stop() {
        Some(
            NextActionStop::RefreshCurrentness { restart_route, .. }
            | NextActionStop::RefreshConfig { restart_route, .. },
        ) => out.extend(route_line(
            "ripr's results are out of date; rerun",
            restart_route,
        )),
        Some(NextActionStop::RestartAttempt { restart_route, .. }) => {
            out.extend(route_line("start this repair again", restart_route));
        }
        Some(NextActionStop::InspectTarget { detail_route }) if !detail_route.is_empty() => {
            out.extend(route_line("look at the details first", detail_route));
        }
        Some(NextActionStop::CheckTriage { repair_route, .. }) if !repair_route.is_empty() => {
            out.extend(route_line("start the guided repair", repair_route));
        }
        Some(NextActionStop::CheckTriage { scope_route, .. }) if !scope_route.is_empty() => {
            out.extend(route_line("check the last commit", scope_route));
        }
        Some(NextActionStop::TerminalComplete { .. }) => {
            out.push("  Next: nothing; this repair is already complete.".to_string());
        }
        _ => out.push(
            "  Next: ripr has no ready command for this gap (add --verbose to see why)."
                .to_string(),
        ),
    }
    out
}

fn render_next_action_human_inner(action: &CanonicalNextActionV1, bound: Option<&str>) -> String {
    let mut out = format!("  next action: {}\n", action.action_class().as_str());
    out.push_str(&format!("  producer: {}\n", action.producer().as_str()));
    let subject = action.subject();
    let item = subject.item.as_deref().unwrap_or("<selection required>");
    out.push_str(&format!(
        "  subject: {} @ {} ({})\n",
        item,
        subject.root,
        render_diff_source(&subject.diff_source)
    ));
    if let Some(command) = action.command() {
        let role = serde_json::to_value(command.role)
            .ok()
            .and_then(|role| role.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string());
        let display = bind_route_root(&command.display, bound);
        out.push_str(&format!(
            "  command: {} [{}]: {}\n",
            command.command_id, role, display
        ));
        if bound.is_some()
            && let Some(pair) = powershell_pair_line(&display)
        {
            out.push_str(&format!("{pair}\n"));
        }
    }
    if let Some(stop) = action.stop() {
        let mut rendered = render_stop(stop, bound);
        let first = rendered.remove(0);
        out.push_str(&format!("  stop [{}]: {}\n", stop.kind(), first));
        for extra in rendered {
            out.push_str(&format!("{extra}\n"));
        }
    }
    if let Some(transition) = action.expected_transition() {
        out.push_str(&format!(
            "  transition: {} -> {}\n",
            transition.from_state, transition.to_state
        ));
    }
    if !action.alternatives().is_empty() {
        out.push_str("  alternatives:\n");
        for alternative in action.alternatives() {
            let route = bind_route_root(&alternative.route, bound);
            out.push_str(&format!("    - {} :: {}\n", alternative.label, route));
            if bound.is_some()
                && let Some(pair) = powershell_pair_line(&route)
            {
                out.push_str(&format!("{pair}\n"));
            }
        }
    }
    if !action.limitations().is_empty() {
        out.push_str(&format!(
            "  limitations: {}\n",
            action.limitations().join("; ")
        ));
    }
    out.push_str(&format!("  non-claim: {}\n", action.non_claim()));
    out
}

fn render_diff_source(diff_source: &NextActionDiffSource) -> String {
    match diff_source {
        NextActionDiffSource::WorkingTree { head } => match head {
            Some(head) => format!("working tree @ {head}"),
            None => "working tree".to_string(),
        },
        NextActionDiffSource::Committed { base, head } => match (base, head) {
            (Some(base), Some(head)) => format!("committed {base}..{head}"),
            (Some(base), None) => format!("committed base {base}"),
            (None, Some(head)) => format!("committed @ {head}"),
            (None, None) => "committed".to_string(),
        },
    }
}

/// Bind a rendered `ripr` route to the selected root for copy/paste (#3999).
/// Portable DTO routes (`ripr <sub> ...` with no `--root`) gain
/// `--root <bound>` after the subcommand (`ripr agent <sub>` routes bind
/// after the nested subcommand); already-bound routes and non-command
/// strings pass through unchanged. Fail-closed: an unrecognized shape is
/// returned verbatim rather than spliced into a different command.
fn bind_route_root(route: &str, bound: Option<&str>) -> String {
    let Some(bound) = bound else {
        return route.to_string();
    };
    let trimmed = route.trim();
    if !trimmed.starts_with("ripr ") {
        return route.to_string();
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens
        .iter()
        .any(|token| *token == "--root" || token.starts_with("--root="))
    {
        return route.to_string();
    }
    let after_words = if tokens.get(1) == Some(&"agent") {
        3
    } else {
        2
    };
    if tokens.len() < after_words {
        return route.to_string();
    }
    // The splice point must sit between bare subcommand words: a quote in
    // the prefix means this is not a `ripr <sub> [sub]` route shape.
    if tokens[..after_words]
        .iter()
        .any(|token| token.contains(['\'', '"']))
    {
        return route.to_string();
    }
    // Splice at a byte offset instead of rejoining tokens: quoted arguments
    // may carry significant interior whitespace that a split/join would
    // collapse.
    let mut offset = 0;
    for _ in 0..after_words {
        while trimmed[offset..].starts_with(char::is_whitespace) {
            offset += 1;
        }
        while offset < trimmed.len() && !trimmed[offset..].starts_with(char::is_whitespace) {
            offset += trimmed[offset..]
                .chars()
                .next()
                .map_or(1, |ch| ch.len_utf8());
        }
    }
    if offset == 0 || offset > trimmed.len() {
        return route.to_string();
    }
    format!(
        "{} --root {}{}",
        &trimmed[..offset],
        shell_arg(bound),
        &trimmed[offset..]
    )
}

/// The paired PowerShell form of one rendered route for plain-text paste
/// surfaces: the same shared translator as every other command surface
/// ([`crate::output::markdown::powershell_text_variant`]). `None` when
/// PowerShell runs the bash spelling unchanged; the shared disclosure when
/// no honest translation exists.
fn powershell_pair_line(route: &str) -> Option<String> {
    crate::output::markdown::powershell_text_variant(route)
        .map(|form| format!("  (PowerShell) {form}"))
}

/// One human line per typed stop, plus a paired `(PowerShell)` line when a
/// rendered route needs a different spelling there. Command displays appear
/// only inside the qualified manual-step instruction; nothing here is an
/// unqualified command string (control 8).
fn render_stop(stop: &NextActionStop, bound: Option<&str>) -> Vec<String> {
    let (text, route) = match stop {
        NextActionStop::SelectItem {
            candidates,
            labels,
            total,
        } => (
            format!(
                "select one of {total}: {}",
                render_candidates(candidates, labels, *total)
            ),
            None,
        ),
        NextActionStop::SelectAttempt { candidates, total } => (
            // #7753: count-aware noun — "one of 1 attempt", never "one of 1 attempts".
            format!(
                "select one of {}: {}",
                crate::output::count_noun::count_noun(*total, "attempt", "attempts"),
                render_candidates(candidates, &[], *total)
            ),
            None,
        ),
        NextActionStop::ResolveDisagreement {
            check_item,
            card_item,
        } => (
            format!(
                "check selected {check_item} but the card selected {card_item}; reconcile the two before acting"
            ),
            None,
        ),
        NextActionStop::RefreshCurrentness {
            observed,
            expected,
            restart_route,
        } => {
            let route = bind_route_root(restart_route, bound);
            (
                format!("observed head {observed} but expected {expected}; {route}"),
                Some(route),
            )
        }
        NextActionStop::RefreshConfig {
            observed,
            expected,
            restart_route,
        } => {
            let route = bind_route_root(restart_route, bound);
            (
                format!("observed config {observed} but expected {expected}; {route}"),
                Some(route),
            )
        }
        NextActionStop::ProvideInput {
            input,
            detail_route,
        } => {
            let route = bind_route_root(detail_route, bound);
            (format!("{input}; see {route}"), Some(route))
        }
        NextActionStop::RestartAttempt {
            attempt_id,
            restart_route,
        } => {
            let route = bind_route_root(restart_route, bound);
            (
                format!("restart attempt {attempt_id}; {route}"),
                Some(route),
            )
        }
        NextActionStop::RouteRefused { command_id, reason } => (
            format!("{command_id} refused the selected target: {reason}"),
            None,
        ),
        NextActionStop::PlatformUnavailable {
            command_id,
            supported_platforms,
            alternative_route,
        } => {
            let platforms: Vec<String> = supported_platforms
                .iter()
                .map(|platform| {
                    serde_json::to_value(platform)
                        .ok()
                        .and_then(|platform| platform.as_str().map(str::to_string))
                        .unwrap_or_else(|| "unknown".to_string())
                })
                .collect();
            let route = bind_route_root(alternative_route, bound);
            (
                format!(
                    "{command_id} renders on {}; instead: {route}",
                    platforms.join(", ")
                ),
                Some(route),
            )
        }
        NextActionStop::ManualStep {
            command_id,
            instruction,
        } => (
            format!("{command_id} is a manual step, not a runnable command: {instruction}"),
            None,
        ),
        NextActionStop::TerminalComplete { receipt_ref } => (
            format!(
                "already complete; repeated invocation changes nothing; details: {receipt_ref}"
            ),
            None,
        ),
        NextActionStop::Unsupported {
            limitation,
            detail_route,
        } => {
            let route = bind_route_root(detail_route, bound);
            (format!("{limitation}; see {route}"), Some(route))
        }
        NextActionStop::InspectTarget { detail_route } => {
            let route = bind_route_root(detail_route, bound);
            (format!("see {route}"), Some(route))
        }
        NextActionStop::CheckTriage {
            case,
            detail_route,
            repair_route,
            scope_route,
        } => {
            let route = bind_route_root(detail_route, bound);
            let mut line = if route.is_empty() {
                format!("check case {}", case.as_str())
            } else {
                format!("check case {}; see {route}", case.as_str())
            };
            // The verbose view names the same guided start the plain view
            // prints, so the two views never offer different follow-ups.
            if !repair_route.is_empty() {
                line.push_str(&format!("; guided repair: {repair_route}"));
            }
            if !scope_route.is_empty() {
                line.push_str(&format!("; check the last commit: {scope_route}"));
            }
            (line, (!route.is_empty()).then_some(route))
        }
        NextActionStop::DoctorRecovery {
            check_name,
            recovery_route,
        } => {
            let route = bind_route_root(recovery_route, bound);
            (format!("{check_name}: {route}"), Some(route))
        }
        NextActionStop::PilotDelegated {
            transaction_ref,
            route,
        } => {
            let route = bind_route_root(route, bound);
            (
                format!("delegated transaction {transaction_ref}: {route}"),
                Some(route),
            )
        }
    };
    let text = plain_repair_card_user_wording(&text);
    let mut lines = vec![text];
    // Paste surfaces pair the bash route with its PowerShell spelling on
    // the next line; portable renders carry no paste target.
    if bound.is_some()
        && let Some(route) = route
        && let Some(pair) = powershell_pair_line(&route)
    {
        lines.push(pair);
    }
    lines
}

fn render_candidates(candidates: &[String], labels: &[String], total: usize) -> String {
    let displayed: Vec<String> = if labels.len() == candidates.len() {
        candidates
            .iter()
            .zip(labels)
            .map(|(id, label)| {
                if label.trim().is_empty() {
                    id.clone()
                } else {
                    format!("{id} ({label})")
                }
            })
            .collect()
    } else {
        candidates.to_vec()
    };
    if displayed.len() >= total {
        displayed.join(", ")
    } else {
        format!(
            "{} (and {} more)",
            displayed.join(", "),
            total - displayed.len()
        )
    }
}

#[cfg(test)]
mod tests;
