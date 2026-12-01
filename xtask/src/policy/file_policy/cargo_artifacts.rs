//! Diagnostic Cargo artifact observations for the existing package-native
//! covered_by cache fills (#13705). These records authorize no build reuse.
//!
//! Accept a log/report only with its start, all ordered rows and matching end
//! digest in the same native job. Missing frames or a publication refusal mean
//! unavailable, not zero compilation. The projection is not a Cargo unit DAG.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::run::{CommandDiagnostic, TimedOutput};

const FORMAT: &str = "--message-format=json-render-diagnostics";
const PREFIX: &str = "policy_cargo_artifacts: ";
const MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_MESSAGES: usize = 4096;
const MAX_FRAME_BYTES: usize = 64 * 1024;
const MAX_REPORT_BYTES: usize = 4 * 1024 * 1024;
const MAX_LOG_BYTES: usize = 5 * 1024 * 1024;
static NEXT_INVOCATION: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Deserialize, Serialize)]
struct Target {
    name: String,
    kind: Vec<String>,
    crate_types: Vec<String>,
    src_path: String,
    edition: String,
    test: bool,
    #[serde(
        default,
        rename = "required-features",
        deserialize_with = "optional_features",
        skip_serializing_if = "Option::is_none"
    )]
    required_features: Option<Vec<String>>,
}

fn optional_features<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    Vec::<String>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize, Serialize)]
struct Profile {
    opt_level: String,
    debuginfo: serde_json::Value,
    debug_assertions: bool,
    overflow_checks: bool,
    test: bool,
}

fn required_nullable<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(deserializer)
}

#[derive(Debug, Deserialize, Serialize)]
struct Artifact {
    package_id: String,
    manifest_path: String,
    target: Target,
    profile: Profile,
    features: Vec<String>,
    filenames: Vec<String>,
    #[serde(deserialize_with = "required_nullable")]
    executable: Option<String>,
    fresh: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "reason")]
enum Message {
    #[serde(rename = "compiler-artifact")]
    Artifact(Box<Artifact>),
    #[serde(rename = "compiler-message")]
    Diagnostic {},
    #[serde(rename = "build-script-executed")]
    BuildScript {},
    #[serde(rename = "build-finished")]
    Finished { success: bool },
}

#[derive(Serialize)]
struct ArtifactRow {
    record: &'static str,
    invocation_id: String,
    artifact_ordinal: usize,
    message_ordinal: usize,
    artifact: Artifact,
}

#[derive(Serialize)]
struct Start<'a> {
    record: &'static str,
    schema: &'static str,
    invocation_id: &'a str,
    command: CommandDiagnostic,
    scope: &'static str,
}

#[derive(Serialize)]
struct End<'a> {
    record: &'static str,
    invocation_id: &'a str,
    observation: &'static str,
    artifact_records: usize,
    cargo_messages: usize,
    compiler_messages: usize,
    build_script_messages: usize,
    bytes_before_end: usize,
    sha256_before_end: String,
}

#[derive(Serialize)]
struct Unavailable<'a> {
    record: &'static str,
    schema: &'static str,
    invocation_id: &'a str,
    reason: &'static str,
}

struct Projection {
    rows: Vec<ArtifactRow>,
    messages: usize,
    diagnostics: usize,
    build_scripts: usize,
}

pub(super) fn arguments(args: &[String]) -> Vec<String> {
    let mut native_args = args.to_vec();
    native_args.push(FORMAT.to_string());
    native_args
}

fn project(id: &str, captured: &Result<TimedOutput, String>) -> Result<Projection, &'static str> {
    let output = captured.as_ref().map_err(|_error| "capture_unavailable")?;
    if output.timed_out || !output.status.is_some_and(|status| status.success()) {
        return Err("native_build_unsuccessful");
    }
    // The shared owner returns this sentinel as Ok(String), including after a
    // successful primary exit. Never accept its surviving prefix as complete.
    for stream in [&output.stdout, &output.stderr] {
        if stream.contains("[ripr-xtask:")
            && stream.contains("drain exceeded post-kill grace")
            && stream.contains("output truncated]")
        {
            return Err("capture_drain_incomplete");
        }
        // The owner uses from_utf8_lossy. A genuine replacement character is
        // conservatively unavailable too; byte-faithful JSON is not known.
        if stream.contains('\u{fffd}') {
            return Err("capture_encoding_ambiguous");
        }
    }
    if output.stdout.len() > MAX_INPUT_BYTES {
        return Err("observation_input_limit");
    }
    let mut projection = Projection {
        rows: Vec::new(),
        messages: 0,
        diagnostics: 0,
        build_scripts: 0,
    };
    let mut finished = false;
    for line in output.stdout.lines() {
        if finished {
            return Err("message_after_build_finished");
        }
        if projection.messages == MAX_MESSAGES || line.len() > MAX_FRAME_BYTES {
            return Err("observation_message_limit");
        }
        // Derived fields reject duplicate known keys, absent required fields
        // and wrong types. Unknown reason values and non-JSON lines refuse.
        let message: Message =
            serde_json::from_str(line).map_err(|_error| "malformed_cargo_message")?;
        let ordinal = projection.messages;
        projection.messages += 1;
        match message {
            Message::Artifact(artifact) => {
                let debug = &artifact.profile.debuginfo;
                if artifact.package_id.is_empty()
                    || artifact.manifest_path.is_empty()
                    || artifact.target.name.is_empty()
                    || artifact.target.kind.is_empty()
                    || artifact.target.kind.iter().any(String::is_empty)
                    || artifact.target.crate_types.is_empty()
                    || artifact.target.crate_types.iter().any(String::is_empty)
                    || artifact.target.src_path.is_empty()
                    || artifact.target.edition.is_empty()
                    || artifact.profile.opt_level.is_empty()
                    || artifact.features.iter().any(String::is_empty)
                    || artifact
                        .target
                        .required_features
                        .as_ref()
                        .is_some_and(|features| features.iter().any(String::is_empty))
                    || artifact.filenames.is_empty()
                    || artifact.filenames.iter().any(String::is_empty)
                    || artifact.executable.as_ref().is_some_and(String::is_empty)
                    || !(debug.is_null() || debug.is_u64() || debug.is_string())
                {
                    return Err("invalid_artifact_identity");
                }
                projection.rows.push(ArtifactRow {
                    record: "artifact",
                    invocation_id: id.to_string(),
                    artifact_ordinal: projection.rows.len(),
                    message_ordinal: ordinal,
                    artifact: *artifact,
                });
            }
            Message::Diagnostic {} => projection.diagnostics += 1,
            Message::BuildScript {} => projection.build_scripts += 1,
            Message::Finished { success: true } => finished = true,
            Message::Finished { success: false } => return Err("cargo_build_failed"),
        }
    }
    if !finished {
        return Err("missing_build_finished");
    }
    if projection.rows.is_empty() {
        return Err("no_artifact_records");
    }
    Ok(projection)
}

fn append_frame(body: &mut String, value: &impl Serialize) -> Result<(), &'static str> {
    let frame =
        serde_json::to_string(value).map_err(|_error| "observation_serialization_failed")?;
    if frame.len() > MAX_FRAME_BYTES || body.len() + frame.len() + 1 > MAX_REPORT_BYTES {
        return Err("observation_report_limit");
    }
    body.push_str(&frame);
    body.push('\n');
    Ok(())
}

fn report(
    id: &str,
    args: &[String],
    captured: &Result<TimedOutput, String>,
) -> Result<String, &'static str> {
    let projection = project(id, captured)?;
    let mut body = String::new();
    append_frame(
        &mut body,
        &Start {
            record: "start",
            schema: "ripr_policy_cargo_artifacts.v1",
            invocation_id: id,
            command: CommandDiagnostic::captured("cargo", args, captured),
            scope: "ordered Cargo compiler-artifact projection; not a unit graph or reuse authority",
        },
    )?;
    for row in &projection.rows {
        append_frame(&mut body, row)?;
    }
    let digest = format!("{:x}", Sha256::digest(body.as_bytes()));
    let observed_bytes = body.len();
    append_frame(
        &mut body,
        &End {
            record: "end",
            invocation_id: id,
            observation: "complete",
            artifact_records: projection.rows.len(),
            cargo_messages: projection.messages,
            compiler_messages: projection.diagnostics,
            build_script_messages: projection.build_scripts,
            bytes_before_end: observed_bytes,
            sha256_before_end: digest,
        },
    )?;
    Ok(body)
}

fn log_frames(body: &str) -> Result<String, &'static str> {
    let size = body.len() + body.lines().count() * PREFIX.len();
    if size > MAX_LOG_BYTES {
        return Err("observation_log_limit");
    }
    let mut log = String::with_capacity(size);
    for line in body.lines() {
        log.push_str(PREFIX);
        log.push_str(line);
        log.push('\n');
    }
    Ok(log)
}

fn write_new_report(name: &str, body: &str) -> Result<(), ()> {
    let directory = repo_policy::reports_dir();
    std::fs::create_dir_all(&directory).map_err(|_error| ())?;
    let path = directory.join(name);
    // A stale PID/sequence collision cannot select or overwrite an old report.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|_error| ())?;
    if file.write_all(body.as_bytes()).is_err() {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(());
    }
    Ok(())
}

fn publish(
    id: &str,
    args: &[String],
    captured: &Result<TimedOutput, String>,
    log: &mut impl Write,
    mut write_report: impl FnMut(&str, &str) -> Result<(), ()>,
) {
    let published = (|| {
        let body = report(id, args, captured)?;
        let frames = log_frames(&body)?;
        let name = format!("file-policy-cargo-artifacts-{id}.jsonl");
        write_report(&name, &body).map_err(|()| "observation_report_write_failed")?;
        log.write_all(frames.as_bytes())
            .map_err(|_error| "observation_log_write_failed")
    })();
    if let Err(reason) = published {
        // Only fixed reasons and a generated identity, never capture errors,
        // streams or environment values. No end frame is fabricated on error.
        let refusal = Unavailable {
            record: "unavailable",
            schema: "ripr_policy_cargo_artifacts.v1",
            invocation_id: id,
            reason,
        };
        if let Ok(frame) = serde_json::to_string(&refusal) {
            let _ = writeln!(log, "{PREFIX}{frame}");
        }
    }
}

pub(super) fn record(args: &[String], captured: &Result<TimedOutput, String>) {
    let id = format!(
        "{}-{}",
        std::process::id(),
        NEXT_INVOCATION.fetch_add(1, Ordering::Relaxed)
    );
    publish(
        &id,
        args,
        captured,
        &mut std::io::stderr().lock(),
        write_new_report,
    );
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[cfg(unix)]
    fn status(code: i32) -> std::process::ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        ExitStatusExt::from_raw(code << 8)
    }

    #[cfg(windows)]
    fn status(code: u32) -> std::process::ExitStatus {
        use std::os::windows::process::ExitStatusExt;
        ExitStatusExt::from_raw(code)
    }

    fn artifact() -> serde_json::Value {
        serde_json::json!({
            "reason": "compiler-artifact",
            "package_id": "path+file:///workspace/fixture#fixture@0.1.0",
            "manifest_path": "/workspace/fixture/Cargo.toml",
            "target": {
                "name": "same_name", "kind": ["lib"], "crate_types": ["lib"],
                "src_path": "/workspace/fixture/src/lib.rs", "edition": "2024", "test": true
            },
            "profile": {
                "opt_level": "0", "debuginfo": 0, "debug_assertions": true,
                "overflow_checks": true, "test": false
            },
            "features": ["default"],
            "filenames": ["/workspace/target/debug/deps/libsame_name-a.rlib"],
            "executable": null,
            "fresh": true
        })
    }

    fn captured(stdout: String) -> Result<TimedOutput, String> {
        Ok(TimedOutput {
            status: Some(status(0)),
            stdout,
            stderr: String::new(),
            duration: Duration::from_millis(17),
            timed_out: false,
        })
    }

    fn complete() -> String {
        format!(
            "{}\n{{\"reason\":\"build-finished\",\"success\":true}}\n",
            artifact()
        )
    }

    fn reason(captured: &Result<TimedOutput, String>) -> Option<&'static str> {
        project("fixture-1", captured).err()
    }

    #[test]
    fn ordered_artifacts_keep_identity() -> Result<(), Box<dyn std::error::Error>> {
        let mut changed = artifact();
        changed["features"] = serde_json::json!(["other"]);
        changed["profile"]["test"] = serde_json::json!(true);
        changed["filenames"] = serde_json::json!(["/workspace/target/debug/deps/same_name-b"]);
        changed["executable"] = serde_json::json!("/workspace/target/debug/deps/same_name-b");
        changed["fresh"] = serde_json::json!(false);
        let stdout = format!(
            "{}\n{{\"reason\":\"compiler-message\",\"message\":{{\"rendered\":\"private diagnostic\"}}}}\n{}\n{{\"reason\":\"build-script-executed\",\"env\":[[\"SECRET\",\"private environment\"]]}}\n{{\"reason\":\"build-finished\",\"success\":true}}\n",
            artifact(),
            changed
        );
        let input = captured(stdout);
        let projection = project("fixture-1", &input)?;
        assert_eq!(projection.rows.len(), 2);
        assert_eq!(
            (
                projection.messages,
                projection.diagnostics,
                projection.build_scripts
            ),
            (5, 1, 1)
        );
        assert_eq!(projection.rows[0].artifact_ordinal, 0);
        assert_eq!(projection.rows[1].artifact_ordinal, 1);
        assert_eq!(projection.rows[1].message_ordinal, 2);
        assert_eq!(projection.rows[0].artifact.executable, None);
        assert_eq!(projection.rows[0].artifact.features, ["default"]);
        assert_eq!(projection.rows[1].artifact.features, ["other"]);
        assert!(!projection.rows[0].artifact.profile.test);
        assert!(projection.rows[1].artifact.profile.test);
        let args = arguments(&["test".to_string(), "--no-run".to_string()]);
        let body = report("fixture-1", &args, &input)?;
        assert!(body.contains("--message-format=json-render-diagnostics"));
        assert!(!body.contains("private diagnostic") && !body.contains("private environment"));
        assert!(!body.contains("SECRET"));
        Ok(())
    }

    #[test]
    fn incomplete_capture_refuses_success() -> Result<(), String> {
        let marker = "[ripr-xtask: stderr drain exceeded post-kill grace (5s) for test-valued covered_by combined build; a descendant process escaped group-kill and kept the pipe open — output truncated]";
        for stdout in [false, true] {
            for (text, expected) in [
                (marker, "capture_drain_incomplete"),
                ("\u{fffd}", "capture_encoding_ambiguous"),
            ] {
                let mut output = captured(complete())?;
                if stdout {
                    output.stdout.push_str(text);
                } else {
                    output.stderr.push_str(text);
                }
                assert!(!output.timed_out);
                assert!(output.status.is_some_and(|status| status.success()));
                assert_eq!(reason(&Ok(output)), Some(expected));
            }
        }
        let text = complete().replace("same_name", "same\u{fffd}name");
        assert_eq!(reason(&captured(text)), Some("capture_encoding_ambiguous"));
        Ok(())
    }

    #[test]
    fn native_failure_refuses_observation() -> Result<(), String> {
        assert_eq!(
            reason(&Err("private capture error".to_string())),
            Some("capture_unavailable")
        );
        for (exit, timeout) in [
            (Some(status(1)), false),
            (None, false),
            (Some(status(0)), true),
        ] {
            let mut output = captured(complete())?;
            output.status = exit;
            output.timed_out = timeout;
            assert_eq!(reason(&Ok(output)), Some("native_build_unsuccessful"));
        }
        Ok(())
    }

    #[test]
    fn missing_ambiguous_or_post_terminal_records_refuse_instead_of_counting_zero() {
        let original = artifact().to_string();
        let finish = "{\"reason\":\"build-finished\",\"success\":true}\n";
        for stdout in [
            String::new(),
            format!("{original}\n"),
            finish.to_string(),
            format!("{original}\n{{\"reason\":\"build-finished\",\"success\":false}}\n"),
            format!("{original}\n{finish}{finish}"),
            format!("{original}\n{finish}{original}\n"),
            format!("not JSON\n{finish}"),
            format!("{original}\n{{\"reason\":\"future-message\"}}\n{finish}"),
            format!("{original}\n\n{finish}"),
            format!(
                "{}\n{finish}",
                original.replacen(
                    "\"package_id\":",
                    "\"package_id\":\"duplicate\",\"package_id\":",
                    1
                )
            ),
            format!(
                "{}\n{finish}",
                original.replacen(
                    "\"reason\":",
                    "\"reason\":\"compiler-artifact\",\"reason\":",
                    1
                )
            ),
        ] {
            assert!(reason(&captured(stdout)).is_some());
        }
        for field in [
            "package_id",
            "manifest_path",
            "target",
            "profile",
            "features",
            "filenames",
            "executable",
            "fresh",
        ] {
            let mut value = artifact();
            if let Some(object) = value.as_object_mut() {
                object.remove(field);
            }
            assert!(
                reason(&captured(format!("{value}\n{finish}"))).is_some(),
                "{field}"
            );
        }
        for (object, field) in [
            ("target", "test"),
            ("target", "kind"),
            ("target", "edition"),
            ("profile", "debug_assertions"),
            ("profile", "overflow_checks"),
            ("profile", "debuginfo"),
        ] {
            let mut value = artifact();
            if let Some(fields) = value[object].as_object_mut() {
                fields.remove(field);
            }
            assert!(reason(&captured(format!("{value}\n{finish}"))).is_some());
        }
        let duplicate_profile = original.replacen(
            "\"debug_assertions\":",
            "\"debug_assertions\":false,\"debug_assertions\":",
            1,
        );
        assert!(reason(&captured(format!("{duplicate_profile}\n{finish}"))).is_some());
        let mut null_features = artifact();
        null_features["target"]["required-features"] = serde_json::Value::Null;
        assert!(reason(&captured(format!("{null_features}\n{finish}"))).is_some());
        let mut wrong_type = artifact();
        wrong_type["features"] = serde_json::json!("default");
        assert_eq!(
            reason(&captured(format!("{wrong_type}\n{finish}"))),
            Some("malformed_cargo_message")
        );
    }

    #[test]
    fn observer_limits_refuse_partial_success() {
        assert_eq!(
            reason(&captured("x".repeat(MAX_INPUT_BYTES + 1))),
            Some("observation_input_limit")
        );
        let mut oversized = artifact();
        oversized["package_id"] = serde_json::json!("x".repeat(MAX_FRAME_BYTES));
        assert_eq!(
            reason(&captured(format!(
                "{oversized}\n{{\"reason\":\"build-finished\",\"success\":true}}\n"
            ))),
            Some("observation_message_limit")
        );
        assert_eq!(
            reason(&captured(
                "{\"reason\":\"compiler-message\"}\n".repeat(MAX_MESSAGES + 1)
            )),
            Some("observation_message_limit")
        );
        let mut body = "x".repeat(MAX_REPORT_BYTES - 1);
        assert_eq!(
            append_frame(&mut body, &true),
            Err("observation_report_limit")
        );
        assert_eq!(body.len(), MAX_REPORT_BYTES - 1);
        assert_eq!(
            log_frames(&"x\n".repeat(MAX_LOG_BYTES / 2)).err(),
            Some("observation_log_limit")
        );
    }

    #[test]
    fn serialization_refusal_exposes_no_partial_frame_or_error_payload() {
        struct Refused;
        impl Serialize for Refused {
            fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("PRIVATE"))
            }
        }
        let mut body = String::new();
        assert_eq!(
            append_frame(&mut body, &Refused),
            Err("observation_serialization_failed")
        );
        assert!(body.is_empty());
    }

    // Independent consumer-side checks for the documented framing contract.
    // Reports alone confer no source, attempt or reuse authority.
    fn complete_frames(body: &str) -> Result<bool, serde_json::Error> {
        let lines = body.lines().collect::<Vec<_>>();
        if lines.len() < 3 {
            return Ok(false);
        }
        let records = lines
            .iter()
            .map(|line| serde_json::from_str::<serde_json::Value>(line))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(first) = records.first() else {
            return Ok(false);
        };
        let Some(last) = records.last() else {
            return Ok(false);
        };
        if first["record"] != "start"
            || last["record"] != "end"
            || last["observation"] != "complete"
        {
            return Ok(false);
        }
        let rows = &records[1..records.len() - 1];
        if rows.is_empty() || last["artifact_records"].as_u64() != Some(rows.len() as u64) {
            return Ok(false);
        }
        for (ordinal, row) in rows.iter().enumerate() {
            if row["record"] != "artifact"
                || row["artifact_ordinal"].as_u64() != Some(ordinal as u64)
                || row["invocation_id"] != first["invocation_id"]
            {
                return Ok(false);
            }
        }
        if last["invocation_id"] != first["invocation_id"] {
            return Ok(false);
        }
        let before = lines[..lines.len() - 1].join("\n") + "\n";
        let expected_digest = format!("{:x}", Sha256::digest(before.as_bytes()));
        Ok(
            last["bytes_before_end"].as_u64() == Some(before.len() as u64)
                && last["sha256_before_end"].as_str() == Some(expected_digest.as_str()),
        )
    }

    #[test]
    fn incomplete_or_changed_frames_refuse() -> Result<(), Box<dyn std::error::Error>> {
        let body = report(
            "fixture-1",
            &arguments(&["test".to_string()]),
            &captured(complete()),
        )?;
        assert!(complete_frames(&body)?);
        let lines = body.lines().collect::<Vec<_>>();
        assert!(!complete_frames(&lines[..lines.len() - 1].join("\n"))?);
        assert!(!complete_frames(&lines[1..].join("\n"))?);
        assert!(!complete_frames(&format!(
            "{}\n{}\n{}\n{}\n",
            lines[0], lines[1], lines[1], lines[2]
        ))?);
        assert!(!complete_frames(&body.replacen(
            "fixture-1",
            "fixture-2",
            1
        ))?);
        assert!(!complete_frames(&body.replacen(
            "same_name",
            "wrong_name",
            1
        ))?);
        let log = log_frames(&body)?;
        assert!(log.lines().all(|line| line.starts_with(PREFIX)));
        let recovered = log
            .lines()
            .filter_map(|line| line.strip_prefix(PREFIX))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        assert_eq!(body, recovered);
        Ok(())
    }

    #[test]
    fn publication_failure_preserves_child() -> Result<(), Box<dyn std::error::Error>> {
        let input = captured(complete());
        let mut log = Vec::new();
        let mut writes = 0;
        publish("fixture-1", &[], &input, &mut log, |name, body| {
            writes += 1;
            assert_eq!(name, "file-policy-cargo-artifacts-fixture-1.jsonl");
            assert!(body.contains("\"observation\":\"complete\""));
            Err(())
        });
        assert_eq!(writes, 1);
        let log = String::from_utf8(log)?;
        assert!(log.contains("\"record\":\"unavailable\""));
        assert!(log.contains("observation_report_write_failed"));
        assert!(!log.contains("\"record\":\"end\""));
        assert_eq!(reason(&input), None);

        let mut log = Vec::new();
        publish(
            "fixture-2",
            &[],
            &Err("PRIVATE".to_string()),
            &mut log,
            |_, _| {
                writes += 1;
                Ok(())
            },
        );
        assert_eq!(writes, 1, "an invalid observation cannot publish a report");
        assert!(!String::from_utf8(log)?.contains("PRIVATE"));
        Ok(())
    }

    #[test]
    fn partial_log_write_has_no_usable_end_frame() -> Result<(), Box<dyn std::error::Error>> {
        struct ShortLog(Vec<u8>);
        impl Write for ShortLog {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                let remaining = 50usize.saturating_sub(self.0.len());
                if remaining == 0 {
                    return Err(std::io::Error::other("injected log write failure"));
                }
                let count = remaining.min(bytes.len());
                self.0.extend_from_slice(&bytes[..count]);
                Ok(count)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut log = ShortLog(Vec::new());
        let input = captured(complete());
        publish("fixture-1", &[], &input, &mut log, |_, _| Ok(()));
        assert!(!String::from_utf8(log.0)?.contains("\"record\":\"end\""));
        assert_eq!(reason(&input), None);
        Ok(())
    }
}
