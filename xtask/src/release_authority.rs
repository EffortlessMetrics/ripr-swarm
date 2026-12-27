//! Owner release authorization as a machine object (ripr#1650).
//!
//! An owner ruling written as issue prose and a tag-push event are different
//! objects. This module owns the bridge's first half (ripr#1651): one
//! canonical `ReleaseAuthorizationPacket`, the repository-owned authorizer
//! policy, the durable comment record that carries a packet, and a read-only
//! verifier that re-fetches that record and emits a deterministic receipt.
//!
//! Event verification and exact annotated-tag preparation belong to the same
//! owner. The live workflow adapter reads actual runner observations and an
//! independent Actions attempt. The explicit start command records an admitted
//! execution in the authorization issue. Channel dispatch and terminal
//! recording belong to their respective execution owners.

use std::path::{Path, PathBuf};

use crate::exact_schema_json::Value;

mod authorizer_policy;
mod event_commands;
pub(crate) use event_commands::StartedCratesIoExecution;
mod github_reader;
pub(crate) use github_reader::{LiveReader, MilestoneStream, Unavailable};
pub(crate) mod publication_inputs;
mod release_authorization_consumption;
mod release_authorization_event;
mod release_authorization_packet;
mod release_authorization_record;
mod release_authorization_tag;
mod workflow_observation;

pub(crate) const USAGE: &str = "\
cargo xtask release-authority render-packet --input <packet-draft.json> [--out <dir>]
cargo xtask release-authority render-revocation --input <revocation-draft.json> [--out <dir>]
cargo xtask release-authority render-consumption --input <consumption-draft.json> [--out <dir>]
cargo xtask release-authority render-workflow-input-locator --input <workflow-input-locator.json> [--out <dir>]
cargo xtask release-authority bootstrap-workflow --remote <remote> [--out <dir>]
cargo xtask release-authority verify-record --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> [--fixture <dir>] [--out <dir>]
cargo xtask release-authority prepare-tag --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --executor-id <id> [--push exact-tag] [--fixture <dir>] [--out <dir>]
cargo xtask release-authority verify-event --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --event-name <name> --event-payload <event.json> --actor-id <id> --workflow-sha <sha> [--request <request.json>] [--pre-event-receipt <receipt.json>] [--fixture <dir>] [--out <dir>]
cargo xtask release-authority verify-workflow --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]
cargo xtask release-authority verify-probe --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]
cargo xtask release-authority render-probe-consumed --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]
cargo xtask release-authority verify-ship-inputs --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]
cargo xtask release-authority verify-retained-inputs --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]
cargo xtask release-authority verify-publication-route --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]
cargo xtask release-authority record-publication-start --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]
cargo xtask release-authority publish-github --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]
cargo xtask release-authority publish-crates-io --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]";

const DEFAULT_OUT: &str = "target/ripr/reports/release-authority";

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    match args.split_first() {
        Some((sub, rest)) if sub == "render-packet" => render_packet(rest),
        Some((sub, rest)) if sub == "render-revocation" => render_revocation(rest),
        Some((sub, rest)) if sub == "render-consumption" => render_consumption(rest),
        Some((sub, rest)) if sub == "render-workflow-input-locator" => {
            event_commands::render_workflow_input_locator(rest)
        }
        Some((sub, rest)) if sub == "bootstrap-workflow" => {
            event_commands::bootstrap_workflow(rest)
        }
        Some((sub, rest)) if sub == "verify-record" => verify_record(rest),
        Some((sub, rest)) if sub == "prepare-tag" => event_commands::prepare_tag(rest),
        Some((sub, rest)) if sub == "verify-event" => event_commands::verify_event(rest),
        Some((sub, rest)) if sub == "verify-workflow" => event_commands::verify_workflow(rest),
        Some((sub, rest)) if sub == "verify-probe" => event_commands::verify_probe(rest),
        Some((sub, rest)) if sub == "render-probe-consumed" => {
            event_commands::render_probe_consumed(rest)
        }
        Some((sub, rest)) if sub == "verify-ship-inputs" => {
            event_commands::verify_ship_inputs(rest)
        }
        Some((sub, rest)) if sub == "verify-retained-inputs" => {
            event_commands::verify_retained_inputs(rest)
        }
        Some((sub, rest)) if sub == "verify-publication-route" => {
            event_commands::verify_publication_route(rest)
        }
        Some((sub, rest)) if sub == "record-publication-start" => {
            event_commands::record_publication_start(rest)
        }
        Some((sub, rest)) if sub == "publish-github" => event_commands::publish_github(rest),
        Some((sub, rest)) if sub == "publish-crates-io" => event_commands::publish_crates_io(rest),
        Some((flag, [])) if flag == "--help" || flag == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.to_string()),
    }
}

/// Closed `--flag value` reader: an unknown or repeated flag is refused.
struct Flags<'a> {
    pairs: Vec<(&'a str, &'a str)>,
}

impl<'a> Flags<'a> {
    fn parse(args: &'a [String], known: &[&str]) -> Result<Self, String> {
        let mut pairs: Vec<(&str, &str)> = Vec::new();
        let mut rest = args.iter();
        while let Some(flag) = rest.next() {
            if !known.contains(&flag.as_str()) {
                return Err(format!("unknown argument `{flag}`\n{USAGE}"));
            }
            if pairs.iter().any(|(seen, _)| seen == flag) {
                return Err(format!("`{flag}` was given twice\n{USAGE}"));
            }
            let value = rest
                .next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("`{flag}` requires a value\n{USAGE}"))?;
            pairs.push((flag, value));
        }
        Ok(Self { pairs })
    }

    fn get(&self, flag: &str) -> Option<&'a str> {
        self.pairs
            .iter()
            .find(|(seen, _)| *seen == flag)
            .map(|(_, value)| *value)
    }

    fn required(&self, flag: &str) -> Result<&'a str, String> {
        self.get(flag)
            .ok_or_else(|| format!("`{flag}` is required\n{USAGE}"))
    }
}

fn read_bounded(path: &str) -> Result<Vec<u8>, String> {
    const MAX_INPUT: u64 = 1024 * 1024;
    let info = std::fs::metadata(path).map_err(|e| format!("read {path}: {e}"))?;
    if !info.is_file() || info.len() > MAX_INPUT {
        return Err(format!("{path} must be a regular file of at most 1 MiB"));
    }
    std::fs::read(path).map_err(|e| format!("read {path}: {e}"))
}

fn render_packet(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(args, &["--input", "--out"])?;
    let draft = read_bounded(flags.required("--input")?)?;
    let rendered = release_authorization_packet::render_from_draft(&draft)?;
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    let packet_text = String::from_utf8_lossy(&rendered.canonical).into_owned();
    crate::write_report_in(&out, "authorization-packet.json", &packet_text)?;
    crate::write_report_in(&out, "authorization-comment.md", &rendered.comment)?;
    println!("authorization_id: {}", rendered.authorization_id);
    println!(
        "comment body sha256 as rendered: {}",
        sha256_hex(rendered.comment.as_bytes())
    );
    println!(
        "Wrote {0}/authorization-packet.json and {0}/authorization-comment.md",
        out.display()
    );
    println!(
        "Nothing was posted. Posting the comment is a separate action of the authorized \
         maintainer account; verify-record pins the bytes GitHub actually stored."
    );
    Ok(())
}

fn render_revocation(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(args, &["--input", "--out"])?;
    let draft = read_bounded(flags.required("--input")?)?;
    let (revocation_id, comment) = release_authorization_record::render_revocation(&draft)?;
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    crate::write_report_in(&out, "revocation-comment.md", &comment)?;
    println!("revocation_id: {revocation_id}");
    println!(
        "Wrote {}/revocation-comment.md. Nothing was posted.",
        out.display()
    );
    Ok(())
}

fn render_consumption(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(args, &["--input", "--out"])?;
    let draft = read_bounded(flags.required("--input")?)?;
    let (consumption_id, comment) = release_authorization_consumption::render_consumption(&draft)?;
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    crate::write_report_in(&out, "consumption-comment.md", &comment)?;
    println!("consumption_id: {consumption_id}");
    println!(
        "Wrote {}/consumption-comment.md. Nothing was posted.",
        out.display()
    );
    Ok(())
}

fn verify_record(args: &[String]) -> Result<(), String> {
    let flags = Flags::parse(
        args,
        &[
            "--repository",
            "--issue",
            "--comment",
            "--expected-body-sha256",
            "--bindings",
            "--fixture",
            "--out",
        ],
    )?;
    let number = |flag: &str| -> Result<u64, String> {
        let text = flags.required(flag)?;
        parse_plain_u64(text).ok_or_else(|| format!("`{flag}` must be a positive integer"))
    };
    let policy_text = std::fs::read_to_string(authorizer_policy::POLICY_PATH)
        .map_err(|e| format!("read {}: {e}", authorizer_policy::POLICY_PATH))?;
    let policy = authorizer_policy::AuthorizerPolicy::parse(&policy_text)?;
    let locator = release_authorization_record::Locator {
        repository_id: policy.repository_id,
        repository_name: flags.required("--repository")?.to_string(),
        issue: number("--issue")?,
        comment_id: number("--comment")?,
        body_sha256: flags.required("--expected-body-sha256")?.to_string(),
    };
    let bindings = release_authorization_record::Bindings::parse(&read_bounded(
        flags.required("--bindings")?,
    )?)?;
    // Read at the start and again after the last GitHub read; the verifier
    // decides the validity window on the later reading. A clock before the
    // epoch reads as zero, which is before every window.
    let clock = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs())
    };
    let receipt = match flags.get("--fixture") {
        Some(dir) => release_authorization_record::verify(
            &github_reader::FixtureReader::new(Path::new(dir)),
            &policy,
            &locator,
            &bindings,
            &clock,
        ),
        None => release_authorization_record::verify(
            &github_reader::LiveReader::new(),
            &policy,
            &locator,
            &bindings,
            &clock,
        ),
    };
    let out = PathBuf::from(flags.get("--out").unwrap_or(DEFAULT_OUT));
    crate::write_report_in(&out, "authorization-receipt.json", &receipt.json())?;
    crate::write_report_in(&out, "authorization-receipt.md", &receipt.markdown())?;
    println!("Wrote {}/authorization-receipt.{{json,md}}", out.display());
    println!("disposition: {}", receipt.disposition.as_str());
    if receipt.admits() {
        Ok(())
    } else if receipt.disposition == release_authorization_record::Disposition::Authorized {
        Err(
            "the record evaluates as authorized in a saved-fixture replay; a replay is \
             never live authority"
                .to_string(),
        )
    } else {
        Err(format!(
            "release authorization record is `{}`, not authorized: {}",
            receipt.disposition.as_str(),
            receipt.reasons.join("; ")
        ))
    }
}

// ----- shared canonical-form helpers -----

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    crate::blind_journey::sha256_hex(bytes)
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("sha256:{}", sha256_hex(bytes))
}

/// Parses bytes that must already be the one canonical JSON form: keys in
/// byte order, no insignificant whitespace, the shortest standard string
/// escapes. A duplicate key, reordered key, padded document or alternate
/// escape re-serializes to different bytes and is refused.
pub(crate) fn parse_canonical(bytes: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("packet is not UTF-8: {e}"))?;
    let value = crate::exact_schema_json::parse(bytes)
        .map_err(|e| format!("packet is not one JSON document: {e}"))?;
    if value.to_string() != text {
        return Err(
            "packet bytes are not canonical JSON (duplicate or unordered keys, whitespace, or a \
             nonstandard escape)"
                .to_string(),
        );
    }
    require_plain(&value, "$")?;
    Ok(value)
}

/// Only objects, arrays, printable-ASCII strings, plain unsigned integers,
/// booleans and explicit nulls have one unambiguous canonical spelling here.
fn require_plain(value: &Value, path: &str) -> Result<(), String> {
    match value {
        Value::Null | Value::Bool(_) => Ok(()),
        Value::Number(text) => parse_plain_u64(text)
            .map(|_| ())
            .ok_or_else(|| format!("{path}: `{text}` is not a plain unsigned integer")),
        Value::String(text) => require_printable(text, path),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .try_for_each(|(index, item)| require_plain(item, &format!("{path}[{index}]"))),
        Value::Object(map) => map.iter().try_for_each(|(key, item)| {
            require_printable(key, path)?;
            require_plain(item, &format!("{path}.{key}"))
        }),
    }
}

fn require_printable(text: &str, path: &str) -> Result<(), String> {
    if text.bytes().all(|byte| (0x20..0x7f).contains(&byte)) {
        Ok(())
    } else {
        Err(format!("{path}: only printable ASCII text is canonical"))
    }
}

/// `0` or a digit run without a leading zero, sign, fraction or exponent.
pub(crate) fn parse_plain_u64(text: &str) -> Option<u64> {
    let plain = text == "0" || (!text.starts_with('0') && !text.is_empty());
    if plain && text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

/// Seconds since the Unix epoch for exactly `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn parse_utc_seconds(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let shape = bytes.len() == 20
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            10 => *byte == b'T',
            13 | 16 => *byte == b':',
            19 => *byte == b'Z',
            _ => byte.is_ascii_digit(),
        });
    if !shape {
        return None;
    }
    let field = |range: std::ops::Range<usize>| text.get(range)?.parse::<u64>().ok();
    let (year, month, day) = (field(0..4)?, field(5..7)?, field(8..10)?);
    let (hour, minute, second) = (field(11..13)?, field(14..16)?, field(17..19)?);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let month_days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if year < 1970 || day == 0 || day > month_days || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    // Days from 1970-01-01 (Howard Hinnant's civil-from-days inverse).
    let shifted_year = if month <= 2 { year - 1 } else { year };
    let era = shifted_year / 400;
    let year_of_era = shifted_year - era * 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = (era * 146_097 + day_of_era).checked_sub(719_468)?;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// A value shaped like a credential. Identifier names, 40/64-hex object and
/// digest identities and ordinary prose do not match.
pub(crate) fn secret_shaped(text: &str) -> Option<&'static str> {
    const PREFIXES: &[(&str, &str)] = &[
        ("ghp_", "github_token"),
        ("gho_", "github_token"),
        ("ghu_", "github_token"),
        ("ghs_", "github_token"),
        ("ghr_", "github_token"),
        ("github_pat_", "github_token"),
        ("-----BEGIN", "pem_block"),
        ("AKIA", "cloud_access_key"),
        ("npm_", "npm_token"),
        ("eyJ", "jwt"),
    ];
    for (prefix, kind) in PREFIXES {
        let followed_by_token = text.match_indices(prefix).any(|(start, _)| {
            text.get(start + prefix.len()..).is_some_and(|rest| {
                rest.bytes()
                    .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                    .count()
                    >= 16
                    || *prefix == "-----BEGIN"
            })
        });
        if followed_by_token {
            return Some(kind);
        }
    }
    let opaque_run = text
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|run| run.len() >= 40 && !run.bytes().all(|byte| byte.is_ascii_hexdigit()));
    opaque_run.then_some("opaque_high_entropy_run")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_authorization_packet_canonical_form_is_unique() -> Result<(), String> {
        parse_canonical(br#"{"a":1,"b":["x",null,true]}"#)?;
        // A nonstandard escape for an ordinary character: backslash, u0041.
        let escaped = format!("{{\"a\":\"{}u0041\"}}", '\\');
        for noncanonical in [
            &br#"{"b":1,"a":1}"#[..],
            br#"{"a":1,"a":1}"#,
            br#"{"a": 1}"#,
            b"{\"a\":1}\n",
            escaped.as_bytes(),
            br#"{"a":1.0}"#,
            br#"{"a":-1}"#,
            br#"{"a":1e3}"#,
            b"{\"a\":\"caf\xc3\xa9\"}",
        ] {
            if parse_canonical(noncanonical).is_ok() {
                return Err(format!(
                    "accepted noncanonical bytes {}",
                    String::from_utf8_lossy(noncanonical)
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn release_authorization_packet_utc_seconds_are_exact() -> Result<(), String> {
        let cases = [
            ("1970-01-01T00:00:00Z", Some(0)),
            ("2000-03-01T00:00:00Z", Some(951_868_800)),
            ("2024-02-29T12:00:00Z", Some(1_709_208_000)),
            ("2026-11-21T21:13:31Z", Some(1_795_295_611)),
            ("2026-02-29T00:00:00Z", None),
            ("2026-11-21T24:00:00Z", None),
            ("2026-11-21 21:13:31Z", None),
            ("2026-11-21T21:13:31+00:00", None),
        ];
        for (text, expected) in cases {
            if parse_utc_seconds(text) != expected {
                return Err(format!("{text} parsed as {:?}", parse_utc_seconds(text)));
            }
        }
        Ok(())
    }

    #[test]
    fn release_authorization_packet_secret_shapes_are_named() -> Result<(), String> {
        let digest = format!("sha256:{}", "ab12".repeat(16));
        for clean in ["CARGO_REGISTRY_TOKEN", digest.as_str(), "release-crates-io"] {
            if secret_shaped(clean).is_some() {
                return Err(format!("`{clean}` was treated as a credential"));
            }
        }
        let token = format!("ghp_{}", "A1b2".repeat(9));
        let opaque = "Zx9".repeat(14);
        for secret in [token.as_str(), opaque.as_str(), "-----BEGIN PRIVATE KEY"] {
            if secret_shaped(secret).is_none() {
                return Err("a credential-shaped value was not detected".to_string());
            }
        }
        Ok(())
    }
}
