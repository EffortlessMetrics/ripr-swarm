#![cfg(not(ripr_lib_test_skip = "analysis::resource_cost"))]
use super::{
    BYTES_PER_KIBIBYTE, CpuCost, CpuSourceUnit, RESOURCE_COST_OBSERVER_SCOPE,
    RESOURCE_COST_SCHEMA_VERSION, ResourceCostObservation, ResourceMeasurement,
    ResourceUnavailableReason, latency_trace_line, observe_cpu_cost, observe_peak_resident_bytes,
    parse_cpu_source_ticks, parse_peak_resident_source_bytes, parse_resource_cost_receipt,
    receipt_serialization_failed_body, record_latency_phases, source_to_ms, trace_latency_phase,
};
use std::time::{Duration, Instant};

#[test]
fn recorded_phases_capture_this_threads_reports_and_nothing_else() {
    let (value, outer) = record_latency_phases(|| {
        trace_latency_phase("outer", "ok", Duration::from_millis(3));
        let ((), inner) = record_latency_phases(|| {
            trace_latency_phase("inner", "ok", Duration::from_millis(4));
        });
        assert_eq!(inner.len(), 1);
        assert_eq!(inner[0].phase, "inner");
        let other_thread = std::thread::spawn(|| {
            trace_latency_phase("other_thread", "ok", Duration::ZERO);
        });
        let _ignored = other_thread.join();
        trace_latency_phase("outer_again", "start", Duration::ZERO);
        7
    });
    assert_eq!(value, 7);
    let names: Vec<&str> = outer.iter().map(|row| row.phase.as_str()).collect();
    assert_eq!(names, ["outer", "outer_again"]);
    assert_eq!(outer[0].duration, Duration::from_millis(3));
    // Outside a recording nothing accumulates.
    trace_latency_phase("after", "ok", Duration::ZERO);
    let ((), empty) = record_latency_phases(|| ());
    assert!(empty.is_empty());
}

#[test]
fn receipt_prefix_carries_only_a_valid_token() {
    use super::{latency_trace_line_with_token, receipt_prefix_with_token};
    let base = "ripr_x_receipt ";
    assert_eq!(
        receipt_prefix_with_token(base, Some("abc123")),
        "ripr_x_receipt token=abc123 "
    );
    let long_ok = "a".repeat(64);
    assert_eq!(
        receipt_prefix_with_token(base, Some(&long_ok)),
        format!("ripr_x_receipt token={long_ok} ")
    );
    for rejected in [
        None,
        Some(""),
        Some("has space"),
        Some("a-b"),
        Some("tok\nen"),
    ] {
        assert_eq!(receipt_prefix_with_token(base, rejected), base);
    }
    let too_long = "a".repeat(65);
    assert_eq!(receipt_prefix_with_token(base, Some(&too_long)), base);
    assert_eq!(
        latency_trace_line_with_token("cache_load", "hit", Duration::from_millis(3), Some("t1")),
        "ripr_repo_exposure_latency token=t1 phase=cache_load status=hit duration_ms=3"
    );
    assert_eq!(
        latency_trace_line_with_token("cache_load", "hit", Duration::from_millis(3), None),
        "ripr_repo_exposure_latency phase=cache_load status=hit duration_ms=3"
    );
}

fn observation(host_os: &str) -> ResourceCostObservation {
    ResourceCostObservation {
        schema_version: RESOURCE_COST_SCHEMA_VERSION.to_string(),
        observer: RESOURCE_COST_OBSERVER_SCOPE.to_string(),
        observer_pid: 4242,
        host_os: host_os.to_string(),
        host_arch: "x86_64".to_string(),
        cpu: CpuCost::from_source(CpuSourceUnit::LinuxUserHzClockTicks, 1234, 56).unwrap_or(
            CpuCost::Unavailable {
                reason: ResourceUnavailableReason::SourceValueMalformed,
            },
        ),
        peak_resident_bytes: ResourceMeasurement::Observed {
            value: 2048 * BYTES_PER_KIBIBYTE,
        },
    }
}

fn unavailable(host_os: &str) -> ResourceCostObservation {
    let reason = ResourceUnavailableReason::PlatformNotSupported;
    ResourceCostObservation {
        schema_version: RESOURCE_COST_SCHEMA_VERSION.to_string(),
        observer: RESOURCE_COST_OBSERVER_SCOPE.to_string(),
        observer_pid: 4242,
        host_os: host_os.to_string(),
        host_arch: "x86_64".to_string(),
        cpu: CpuCost::Unavailable { reason },
        peak_resident_bytes: ResourceMeasurement::Unavailable { reason },
    }
}

#[test]
fn latency_trace_line_keeps_the_existing_phase_spelling() {
    assert_eq!(
        latency_trace_line("cache_load", "hit", Duration::from_millis(7)),
        "ripr_repo_exposure_latency phase=cache_load status=hit duration_ms=7"
    );
    assert_eq!(
        latency_trace_line(
            "file_fact_cache",
            "start_files_42_production_7",
            Duration::ZERO
        ),
        "ripr_repo_exposure_latency phase=file_fact_cache \
             status=start_files_42_production_7 duration_ms=0"
    );
}

#[test]
fn duration_percentiles_mean_keeps_sub_millisecond_precision() {
    use super::duration_percentiles;
    // 1.9ms and 0.9ms average to 1.4ms, reported as 1ms; truncating
    // each sample to whole ms first would report 0ms.
    let summary = duration_percentiles(&[Duration::from_micros(1_900), Duration::from_micros(900)]);
    assert_eq!(summary.map(|s| s.mean_ms), Some(1));
}

#[test]
fn duration_percentiles_use_nearest_rank_and_report_no_empty_summary() {
    use super::duration_percentiles;
    assert_eq!(duration_percentiles(&[]), None);
    let ms = |values: &[u64]| {
        values
            .iter()
            .map(|value| Duration::from_millis(*value))
            .collect::<Vec<_>>()
    };
    use super::DurationPercentiles;
    assert_eq!(
        duration_percentiles(&ms(&[7])),
        Some(DurationPercentiles {
            count: 1,
            p50_ms: 7,
            p90_ms: 7,
            p99_ms: 7,
            max_ms: 7,
            mean_ms: 7,
        })
    );
    // Deliberately unsorted: the summary sorts before ranking.
    assert_eq!(
        duration_percentiles(&ms(&[100, 10, 90, 20, 80, 30, 70, 40, 60, 50])),
        Some(DurationPercentiles {
            count: 10,
            p50_ms: 50,
            p90_ms: 90,
            p99_ms: 100,
            max_ms: 100,
            mean_ms: 55,
        })
    );
    assert_eq!(
        duration_percentiles(&ms(&[4, 1, 3, 2])),
        Some(DurationPercentiles {
            count: 4,
            p50_ms: 2,
            p90_ms: 4,
            p99_ms: 4,
            max_ms: 4,
            mean_ms: 2,
        })
    );
}

#[test]
fn observed_and_unavailable_receipts_round_trip_and_stay_distinct() -> Result<(), String> {
    // The raw source values must survive the wire so the millisecond
    // fields stay auditable instead of being trusted.
    let observed = observation("linux");
    let CpuCost::Observed {
        source_unit,
        source_unit_per_second,
        user_source,
        system_source,
        user_ms,
        system_ms,
    } = observed.cpu
    else {
        return Err("observed CPU must serialize as observed".to_string());
    };
    assert_eq!(source_unit, CpuSourceUnit::LinuxUserHzClockTicks);
    assert_eq!(source_unit_per_second, 100);
    assert_eq!((user_source, system_source), (1234, 56));
    assert_eq!((user_ms, system_ms), (12340, 560));

    let observed_body = observation("linux").to_receipt_json()?;
    assert_eq!(parse_resource_cost_receipt(&observed_body)?, observed);
    assert!(
        observed_body.contains(r#""state":"observed""#),
        "{observed_body}"
    );
    assert!(
        observed_body.contains(r#""observer":"ripr_process_self""#),
        "{observed_body}"
    );

    // An unavailable receipt round-trips into the unavailable state, is
    // not equal to a measurement, and carries no numeric field.
    let missing = unavailable("macos");
    let missing_body = missing.to_receipt_json()?;
    let round_tripped = parse_resource_cost_receipt(&missing_body)?;
    assert_eq!(round_tripped, missing);
    assert_ne!(round_tripped, observed);
    assert!(matches!(
        round_tripped.peak_resident_bytes,
        ResourceMeasurement::Unavailable { .. }
    ));
    let missing_value: serde_json::Value =
        serde_json::from_str(&missing_body).map_err(|error| error.to_string())?;
    for field in ["cpu", "peak_resident_bytes"] {
        let entry = missing_value
            .get(field)
            .ok_or_else(|| format!("{field} must be present: {missing_body}"))?;
        let object = entry
            .as_object()
            .ok_or_else(|| format!("{field} must be an object: {missing_body}"))?;
        assert_eq!(
            object.get("state").and_then(serde_json::Value::as_str),
            Some("unavailable"),
            "{field}: {missing_body}"
        );
        assert!(!object.contains_key("value"), "{field}: {missing_body}");
    }
    assert!(!missing_body.contains(r#""value""#), "{missing_body}");
    assert!(
        missing_body.contains(r#""reason":"platform_not_supported""#),
        "{missing_body}"
    );

    // A measured zero is still an observation and stays distinct.
    let zeroed = ResourceCostObservation {
        cpu: CpuCost::from_source(CpuSourceUnit::LinuxUserHzClockTicks, 0, 0)
            .map_err(|reason| format!("zero CPU cost must convert: {reason:?}"))?,
        peak_resident_bytes: ResourceMeasurement::Observed { value: 0 },
        ..observation("linux")
    };
    let zeroed_body = zeroed.to_receipt_json()?;
    assert_eq!(parse_resource_cost_receipt(&zeroed_body)?, zeroed);
    assert_ne!(zeroed, unavailable("macos"));
    assert_ne!(
        parse_resource_cost_receipt(&zeroed_body)?,
        parse_resource_cost_receipt(&missing_body)?
    );
    assert!(zeroed_body.contains(r#""value":0"#), "{zeroed_body}");
    Ok(())
}

#[test]
fn receipt_rejects_an_unknown_schema_version() {
    let body = observation("linux")
        .to_receipt_json()
        .unwrap_or_default()
        .replace(RESOURCE_COST_SCHEMA_VERSION, "9.9");
    let error = parse_resource_cost_receipt(&body).err().unwrap_or_default();
    assert!(
        error.contains("unsupported resource-cost schema_version"),
        "unexpected error: {error}"
    );
}

/// A number smuggled into the *unavailable* CPU arm must be refused, not
/// silently dropped. Without `deny_unknown_fields` on `CpuCost` this parses
/// as `Unavailable` and the zero vanishes from view.
#[test]
fn receipt_parser_rejects_a_number_in_the_unavailable_cpu_arm() {
    let body = serde_json::json!({
        "schema_version": RESOURCE_COST_SCHEMA_VERSION,
        "observer": RESOURCE_COST_OBSERVER_SCOPE,
        "observer_pid": 4242,
        "host_os": "macos",
        "host_arch": "x86_64",
        "cpu": {
            "state": "unavailable",
            "reason": "platform_not_supported",
            "user_ms": 0,
        },
        "peak_resident_bytes": {"state": "unavailable", "reason": "platform_not_supported"},
    })
    .to_string();
    let error = parse_resource_cost_receipt(&body).err().unwrap_or_default();
    assert!(
        error.contains("parse resource-cost receipt"),
        "a number in the unavailable CPU arm must be refused: {body} -> {error}"
    );
    // The same shape without the smuggled number must parse, so the
    // rejection above is caused by that number and nothing else.
    let honest = serde_json::json!({
        "schema_version": RESOURCE_COST_SCHEMA_VERSION,
        "observer": RESOURCE_COST_OBSERVER_SCOPE,
        "observer_pid": 4242,
        "host_os": "macos",
        "host_arch": "x86_64",
        "cpu": {"state": "unavailable", "reason": "platform_not_supported"},
        "peak_resident_bytes": {"state": "unavailable", "reason": "platform_not_supported"},
    })
    .to_string();
    assert!(
        parse_resource_cost_receipt(&honest).is_ok(),
        "the honest shape must still parse: {honest}"
    );
}

/// An unknown key beside an observed value is a producer defect, not a
/// field to read as agreement.
#[test]
fn receipt_parser_rejects_an_unknown_field_on_the_observed_measurement() {
    let body = serde_json::json!({
        "schema_version": RESOURCE_COST_SCHEMA_VERSION,
        "observer": RESOURCE_COST_OBSERVER_SCOPE,
        "observer_pid": 4242,
        "host_os": "linux",
        "host_arch": "x86_64",
        "cpu": {
            "state": "unavailable",
            "reason": "platform_not_supported",
        },
        "peak_resident_bytes": {"state": "observed", "value": 41, "bogus": 123},
    })
    .to_string();
    let error = parse_resource_cost_receipt(&body).err().unwrap_or_default();
    assert!(
        error.contains("parse resource-cost receipt"),
        "an unknown field beside a value must be refused: {body} -> {error}"
    );
}

/// The serialization-failure body must parse and must name no number. It
/// is hand-built, so this is reachable without forcing a serializer
/// failure.
#[test]
fn serialization_failed_body_is_parseable_and_carries_no_number() -> Result<(), String> {
    let body = receipt_serialization_failed_body(4242, "windows", "x86_64");
    let parsed = parse_resource_cost_receipt(&body)?;
    assert_eq!(parsed.observer_pid, 4242);
    assert_eq!(parsed.host_os, "windows");
    assert_eq!(parsed.host_arch, "x86_64");
    let expected = ResourceUnavailableReason::ReceiptSerializationFailed;
    assert_eq!(parsed.cpu, CpuCost::Unavailable { reason: expected });
    assert_eq!(
        parsed.peak_resident_bytes,
        ResourceMeasurement::Unavailable { reason: expected }
    );
    assert!(!body.contains(r#""value""#), "{body}");
    assert!(!body.is_empty());
    Ok(())
}

#[test]
fn cpu_milliseconds_follow_the_named_source_divisor() -> Result<(), String> {
    // 10 000_000 hundred-nanosecond intervals is one second, so 1 000 ms.
    // 5 000 is half a millisecond, which truncation reports as 0 rather
    // than rounding the cost up past what was used.
    let windows = CpuCost::from_source(CpuSourceUnit::WindowsHundredNanoseconds, 10_000_000, 5_000)
        .map_err(|reason| format!("Windows CPU cost must convert: {reason:?}"))?;
    let CpuCost::Observed {
        source_unit_per_second,
        user_ms,
        system_ms,
        ..
    } = windows
    else {
        return Err("expected an observed CPU cost".to_string());
    };
    assert_eq!(source_unit_per_second, 10_000_000);
    assert_eq!((user_ms, system_ms), (1_000, 0));
    Ok(())
}

/// An unrepresentable conversion must be refused, not saturated into an
/// `Observed` arm carrying a number this process never spent.
#[test]
fn unrepresentable_cpu_conversion_is_refused_rather_than_saturated() {
    // A one-interval-per-second source is the degenerate rate at which
    // `u64::MAX` overflows the millisecond range. It is not a real unit;
    // it isolates the overflow branch that a wrong rate would enter.
    assert_eq!(
        source_to_ms(u64::MAX, 1),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
    // 100 ticks at `USER_HZ` 100 is one second, so 1 000 ms.
    assert_eq!(source_to_ms(100, 100), Ok(1_000));
    // A real unit at an implausible tick count is also refused rather
    // than reported as a saturated measurement.
    assert_eq!(
        CpuCost::from_source(CpuSourceUnit::LinuxUserHzClockTicks, u64::MAX, 0),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
    // Both halves must survive the refusal: a receipt that reported user
    // time and dropped system time would be a partial observation.
    assert_eq!(
        CpuCost::from_source(CpuSourceUnit::LinuxUserHzClockTicks, 0, u64::MAX),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
}

/// A `/proc/self/stat` line with the given `comm` and the given
/// `utime`/`stime` fields, spelled with the real field count so a change
/// to the offset arithmetic shows up here rather than on a live host.
fn stat_line(comm: &str, utime: &str, stime: &str) -> String {
    // Fields 3..13 after `comm`: state plus the ten fields before utime.
    format!("4242 ({comm}) S 1 1 1 0 0 0 0 0 0 0 {utime} {stime} 0 0")
}

#[test]
fn cpu_source_parses_ticks_past_a_spacey_comm_field() -> Result<(), String> {
    // Field 2 is `comm`; a process named `my (weird) proc` proves the
    // count is taken from the last `)` rather than from whitespace.
    assert_eq!(
        parse_cpu_source_ticks(&stat_line("my (weird) proc", "4200", "137")),
        Ok((4200, 137))
    );
    assert_eq!(
        parse_cpu_source_ticks("no parens here"),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
    assert_eq!(
        parse_cpu_source_ticks("1 (short) S 1 2"),
        Err(ResourceUnavailableReason::SourceFieldMissing)
    );
    assert_eq!(
        parse_cpu_source_ticks(&stat_line("x", "notanumber", "137")),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
    // A negative tick count is not a clock tick count.
    assert_eq!(
        parse_cpu_source_ticks(&stat_line("x", "-1", "137")),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
    Ok(())
}

#[test]
fn peak_resident_parses_kibibytes() -> Result<(), String> {
    let status = "Name:\tripr\nVmPeak:\t  204800 kB\nVmHWM:\t   40960 kB\nVmRSS:\t   10240 kB\n";
    assert_eq!(
        parse_peak_resident_source_bytes(status),
        Ok(40960 * BYTES_PER_KIBIBYTE)
    );
    // `VmRSS` is the current set, not the peak; reading it here would
    // understate the cost, so only `VmHWM` counts.
    assert_eq!(
        parse_peak_resident_source_bytes("Name:\tripr\nVmRSS:\t1 kB\n"),
        Err(ResourceUnavailableReason::SourceFieldMissing)
    );
    assert_eq!(
        parse_peak_resident_source_bytes("VmHWM:\n"),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
    assert_eq!(
        parse_peak_resident_source_bytes("VmHWM:\t40960 mB\n"),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
    // A value that cannot be represented in bytes must not wrap to zero.
    assert_eq!(
        parse_peak_resident_source_bytes(&format!("VmHWM:\t{}\tkB\n", u64::MAX)),
        Err(ResourceUnavailableReason::SourceValueMalformed)
    );
    Ok(())
}

#[test]
fn private_memory_counts_only_mappings_no_file_backs() {
    use super::parse_private_anonymous_bytes;
    let program = "55d0-55e0 r--p 00000000 fe:00 1234 /usr/bin/ri pr\nRss: 900 kB\nAnonymous: 600 kB\nVmFlags: rd mr\n";
    let heap =
        "55f0-55f8 rw-p 00000000 00:00 0 [heap]\nRss: 8 kB\nAnonymous: 4 kB\nVmFlags: rd wr\n";
    let unnamed = "7f00-7f80 rw-p 00000000 00:00 0\nRss: 40 kB\nAnonymous: 40 kB\n";
    assert_eq!(
        parse_private_anonymous_bytes(&format!("{program}{heap}{unnamed}")),
        Ok(44 * BYTES_PER_KIBIBYTE)
    );
    assert_eq!(parse_private_anonymous_bytes(program), Ok(0));
    for (text, reason) in [
        ("", ResourceUnavailableReason::SourceFieldMissing),
        (
            "Anonymous: 4 kB\n",
            ResourceUnavailableReason::SourceValueMalformed,
        ),
        (
            "7f00-7f80 rw-p 0 00:00 0\nAnonymous: 4 mB\n",
            ResourceUnavailableReason::SourceValueMalformed,
        ),
        (
            "7f00-7f80 rw-p\nAnonymous: 4 kB\n",
            ResourceUnavailableReason::SourceValueMalformed,
        ),
    ] {
        assert_eq!(parse_private_anonymous_bytes(text), Err(reason), "{text}");
    }
}

#[test]
fn every_host_names_its_wired_source_unit() -> Result<(), String> {
    // Linux and Windows are the wired hosts. Their unit is chosen by the
    // source implementation itself, so pin it per host here rather than
    // through a table no production path would consult.
    let expected_unit = match std::env::consts::OS {
        "linux" => Some(CpuSourceUnit::LinuxUserHzClockTicks),
        "windows" => Some(CpuSourceUnit::WindowsHundredNanoseconds),
        _ => None,
    };
    let Some(expected_unit) = expected_unit else {
        // Every other host (macOS included, #16104) is documented as
        // unsupported and must say so, not report a number.
        assert_eq!(
            observe_cpu_cost(),
            CpuCost::Unavailable {
                reason: ResourceUnavailableReason::PlatformNotSupported
            },
            "{} has no wired per-process source",
            std::env::consts::OS
        );
        return Ok(());
    };
    let CpuCost::Observed { source_unit, .. } = observe_cpu_cost() else {
        return Err(format!(
            "{} must observe its own CPU time",
            std::env::consts::OS
        ));
    };
    assert_eq!(source_unit, expected_unit);
    Ok(())
}

/// Spend a measurable amount of CPU in this process.
///
/// Windows accounts process CPU at kernel tick boundaries, so a test that
/// observes immediately may read zero on a machine that has done no work yet.
/// Burning first makes "a wired host reports non-zero CPU" deterministic
/// rather than load-dependent.
fn burn_cpu_briefly() {
    let deadline = Instant::now() + Duration::from_millis(30);
    let mut accumulator = 0u64;
    while Instant::now() < deadline {
        accumulator = accumulator
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1);
    }
    assert!(
        accumulator > 0,
        "the CPU burn loop must not be optimized away"
    );
}

/// The live observation must agree with the platform it ran on. A wired
/// host must really produce numbers here; an unwired host must name
/// `PlatformNotSupported` for both.
#[test]
fn live_observation_matches_this_host() -> Result<(), String> {
    burn_cpu_briefly();
    let observation = ResourceCostObservation::observe();
    assert_eq!(observation.schema_version, RESOURCE_COST_SCHEMA_VERSION);
    assert_eq!(observation.observer, RESOURCE_COST_OBSERVER_SCOPE);
    assert_eq!(observation.observer_pid, std::process::id());
    assert_eq!(observation.host_os, std::env::consts::OS);

    if !matches!(std::env::consts::OS, "linux" | "windows") {
        // An unwired host (macOS included, #16104) names the documented
        // reason for both numbers rather than reporting a value.
        let unsupported = ResourceUnavailableReason::PlatformNotSupported;
        assert_eq!(
            observation.cpu,
            CpuCost::Unavailable {
                reason: unsupported
            }
        );
        assert_eq!(
            observation.peak_resident_bytes,
            ResourceMeasurement::Unavailable {
                reason: unsupported
            }
        );
        return Ok(());
    }
    let CpuCost::Observed {
        user_source,
        system_source,
        user_ms,
        ..
    } = observation.cpu
    else {
        return Err(format!(
            "{} must observe its own CPU time: {:?}",
            std::env::consts::OS,
            observation.cpu
        ));
    };
    let ResourceMeasurement::Observed { value } = observation.peak_resident_bytes else {
        return Err(format!(
            "{} must observe its own peak resident set: {:?}",
            std::env::consts::OS,
            observation.peak_resident_bytes
        ));
    };
    assert!(value > 0, "peak resident set must be a real byte count");
    // A process that just burned CPU must report non-zero CPU time in the
    // host's own source units. A hardcoded zero would pass the state
    // checks above; this rejects it.
    assert!(
        user_source + system_source > 0,
        "{} reported zero CPU source units after a deliberate CPU burn: {user_source} user, {system_source} system, {user_ms} ms user",
        std::env::consts::OS
    );
    Ok(())
}

#[test]
fn observation_entry_points_are_callable_without_the_trace_switch() {
    // The observation is reachable without the trace switch so a test can
    // prove the capability without printing anything; the subprocess proof
    // that tracing off prints nothing lives in
    // `tests/resource_cost_trace.rs`, where the environment is isolated.
    let _ = observe_cpu_cost();
    let _ = observe_peak_resident_bytes();
}
