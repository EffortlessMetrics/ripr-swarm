#![cfg(not(ripr_lib_test_skip = "analysis::language::perl"))]
//! Full finding-projection controls for the keyed packet index (#8878).
//!
//! Packets here are ingestion-valid at exactly 10,000 entries per capped array
//! and run the whole `packet_to_findings_with_currentness` projection, in two
//! relation shapes. The `*_DIGEST` constants are SHA-256 digests of the full
//! `Debug` rendering of the produced findings, recorded by running this same
//! test body against the pre-index implementation (`9c9c785a5`). The historical
//! view restores only the two native ID fields to their legacy format and
//! omits later default metadata; every other projected field remains covered
//! by those original constants rather than a self-generated replacement.
//!
//! The packet builders and three historical projection controls retain the
//! pre-index inputs and assertions. The normalization controls additionally
//! exercise the current metadata representation.

use super::tests::{consume, packet_test_options};
use super::*;
use std::collections::BTreeMap;

const FIXTURE: &str = include_str!(
    "../../../../../../fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json"
);

const CAP: usize = 10_000;

const DISTRIBUTED_DIGEST: &str = "9e46cf0bdd8a90bae7b9c8e9a53253fd5a4a7a1dcf918353fb09c256c6e84382";
const STAR_DIGEST: &str = "3c5a917b57d1dad697d528ac58601eed5788a37e431bab21e7eb21bc228ebdc9";
const DUPLICATES_DIGEST: &str = "184b6c0c43daaec058efaf722fdca36b352a4706bf22386a46651e0ad6324e94";

fn digest(packet: &PerlFactPacket) -> (String, usize) {
    let findings = packet_to_findings_with_currentness(packet, &BTreeMap::new(), |_, _| {
        crate::domain::SourceCurrentness::UnresolvedSubject
    });
    // These snapshots predate `analysis_scope` (#9941), `confidence_basis`
    // (#10700), the absent related-test support field (#5564), the related-test
    // `role` (#5563) and the absent optional fields in `LATER_ABSENT_FIELDS`.
    // Retain their original field set.
    let rendered = historical_projection_debug(&findings);
    let mut hasher = Sha256::new();
    hasher.update(rendered.as_bytes());
    (hex_bytes(&hasher.finalize()), findings.len())
}

/// This index regression uses no settled change lines: display geometry is
/// still the observed owner declaration, and expression is the behavior hint.
/// Restore exactly the legacy finding/probe IDs from those independently
/// retained fields; the native identity contract is tested separately.
fn historical_projection_debug(findings: &[crate::domain::Finding]) -> String {
    let mut historical = findings.to_vec();
    for finding in &mut historical {
        let legacy = format!(
            "probe:{}:{}:{}:perl",
            finding.probe.location.file.display(),
            finding.probe.location.line,
            finding.probe.expression,
        );
        finding.id = legacy.clone();
        finding.probe.id = crate::domain::ProbeId(legacy);
    }
    pre_index_debug(&format!("{historical:#?}"))
}

/// Optional fields added after the pre-index recording, keyed by the struct
/// that owns them. Each is `#[serde(default)]` and reads as `None` or empty from
/// older artifacts, and the Perl preview producer leaves every one unset: it has no
/// old-file line or old condition for a removal, no Python family override, and
/// no typed stage limitation beyond its summaries. The rendering at `9473e16adc`
/// (the last commit these digests passed under `lang-perl`) and at `0cb91422`
/// differ only by these lines (#17207). A `Some` value, and a same-named line
/// owned by another struct (for example `Finding.static_limit_kind`, which
/// predates the recording), stay observable.
const LATER_ABSENT_FIELDS: [(&str, &str); 6] = [
    // #14965 (#15702): a producer-owned category on each stage.
    ("StageEvidence", "static_limit_kind: None,"),
    // #15420 (#16015): the old condition of a whole old line.
    ("Probe", "before_condition: None,"),
    // #6910 (#12539): the alignment reason a family selection replaced.
    ("Finding", "superseded_alignment_reason: None,"),
    // #15335 (#16531): the old-file line of a removal finding.
    ("Finding", "base_line: None,"),
    // #18014: the old path of a removal finding in a renamed file.
    ("Finding", "base_file: None,"),
    // #13453: the tests a stage names; the Perl preview producer names none.
    ("StageEvidence", "attributed_tests: [],"),
];

// Ignore later default metadata while retaining the original projection bytes.
// A row's absent support and its default `role: Contributing` (the
// compatibility value older artifacts read as, and the only role the Perl
// projection produces) are additive fields the pre-index implementation did not
// have, as are the `LATER_ABSENT_FIELDS`. `Some` support, `ExaminedOnly` and
// equally named text outside the owning struct's direct fields stay observable.
// The indentation is the derived pretty-Debug layout, not a parser for
// arbitrary source or user text: an opener is a line ending in ` {`, `(` or
// `[`, its direct fields sit four columns deeper, and it closes at its own
// indentation.
fn pre_index_debug(rendered: &str) -> String {
    // (indent, struct name) of each open brace, bracket or paren.
    let mut open: Vec<(usize, &str)> = Vec::new();
    let mut lines = Vec::new();
    for line in rendered.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if open.last().is_some_and(|&(open_indent, _)| {
            open_indent == indent && matches!(trimmed, "}," | "}" | ")," | ")" | "]," | "]")
        }) {
            open.pop();
            lines.push(line);
            continue;
        }
        let owner = open
            .last()
            .filter(|&&(open_indent, _)| indent == open_indent + 4)
            .map(|&(_, name)| name);
        let later_default = owner.is_some_and(|owner| {
            matches!(
                (owner, trimmed),
                ("RelatedTest", "miss_support: None," | "role: Contributing,")
            ) || LATER_ABSENT_FIELDS.contains(&(owner, trimmed))
        });
        if let Some(head) = trimmed.strip_suffix(" {") {
            open.push((indent, head.rsplit(": ").next().unwrap_or(head)));
        } else if trimmed.ends_with('(') || trimmed.ends_with('[') {
            open.push((indent, ""));
        }
        if trimmed != "analysis_scope: Diff,"
            && trimmed != "confidence_basis: [],"
            && !later_default
        {
            lines.push(line);
        }
    }
    lines.join("\n")
}

#[derive(Clone, Copy)]
enum Shape {
    /// Change `i` relates to test `i`.
    Distributed,
    /// One change relates to every test.
    Star,
}

/// An ingestion-valid packet with exactly `CAP` entries in every capped array.
fn capped_packet(shape: Shape) -> Result<PerlFactPacket, String> {
    sized_packet(shape, CAP)
}

/// The same packet shape with `size` entries in every capped array.
fn sized_packet(shape: Shape, size: usize) -> Result<PerlFactPacket, String> {
    let mut packet = consume(FIXTURE)?;
    let file = packet.files.first().cloned().ok_or("file")?;
    let owner = packet.owners.first().cloned().ok_or("owner")?;
    let change = packet.changes.first().cloned().ok_or("change")?;
    let test = packet.tests.first().cloned().ok_or("test")?;
    let oracle = packet.oracles.first().cloned().ok_or("oracle")?;
    let relation = packet.relations.first().cloned().ok_or("relation")?;
    let command = packet.verify_commands.first().cloned().ok_or("command")?;

    packet.files.clear();
    packet.owners.clear();
    packet.changes.clear();
    packet.tests.clear();
    packet.oracles.clear();
    packet.relations.clear();
    packet.verify_commands.clear();
    packet.limitations.clear();
    packet.dynamic_boundaries.clear();

    for i in 0..size {
        let mut f = file.clone();
        f.file_id = format!("file:f-{i}");
        f.path = format!("lib/My/App-{i}.pm");
        packet.files.push(f);

        let mut o = owner.clone();
        o.owner_id = format!("perl:My::App::owner_{i}");
        o.file_id = format!("file:f-{i}");
        packet.owners.push(o);

        let (change_owner, change_id) =
            (format!("perl:My::App::owner_{i}"), format!("change:c-{i}"));
        let mut c = change.clone();
        c.change_id = change_id;
        c.owner_id = change_owner;
        c.file_id = format!("file:f-{i}");
        packet.changes.push(c);

        let mut t = test.clone();
        t.test_id = format!("test:t-{i}");
        t.file_id = format!("file:f-{}", (i + 1) % size);
        packet.tests.push(t);

        let mut k = oracle.clone();
        k.oracle_id = format!("oracle:k-{i}");
        k.test_id = format!("test:t-{i}");
        k.target_owner_id = Some(match shape {
            Shape::Distributed => format!("perl:My::App::owner_{i}"),
            Shape::Star => "perl:My::App::owner_0".to_string(),
        });
        packet.oracles.push(k);

        let mut r = relation.clone();
        r.relation_id = format!("relation:r-{i}");
        r.test_id = format!("test:t-{i}");
        r.oracle_id = Some(format!("oracle:k-{i}"));
        match shape {
            Shape::Distributed => {
                r.change_id = format!("change:c-{i}");
                r.owner_id = format!("perl:My::App::owner_{i}");
            }
            Shape::Star => {
                r.change_id = "change:c-0".to_string();
                r.owner_id = "perl:My::App::owner_0".to_string();
            }
        }
        packet.relations.push(r);

        let mut v = command.clone();
        v.command_id = format!("verify:v-{i}");
        v.test_id = Some(format!("test:t-{i}"));
        packet.verify_commands.push(v);
    }
    packet.packet_fingerprint = packet.recompute_packet_fingerprint();
    packet.validate_ingestion(&packet_test_options())?;
    for len in [
        packet.files.len(),
        packet.owners.len(),
        packet.changes.len(),
        packet.tests.len(),
        packet.oracles.len(),
        packet.relations.len(),
    ] {
        assert_eq!(
            len, size,
            "every capped array sits exactly at the requested size"
        );
    }
    Ok(packet)
}

/// Mixed duplicate keys and command/provenance edge cases (not ingestion-valid
/// by design: it pins first-match behaviour that ingestion makes unreachable).
fn duplicates_packet() -> Result<PerlFactPacket, String> {
    let mut packet = consume(FIXTURE)?;
    let test = packet.tests.first().cloned().ok_or("test")?;
    let mut later_test = test.clone();
    later_test.name = "later duplicate".to_string();
    later_test.file_id = "file:missing".to_string();
    packet.tests.push(later_test);
    let file = packet.files.first().cloned().ok_or("file")?;
    let mut later_file = file.clone();
    later_file.path = "lib/Later.pm".to_string();
    later_file.provenance_refs = vec!["provenance:later".to_string()];
    packet.files.push(later_file);
    let relation = packet.relations.first().cloned().ok_or("relation")?;
    let mut later_relation = relation.clone();
    later_relation.test_id = "test:missing".to_string();
    later_relation.oracle_id = None;
    packet.relations.push(later_relation);
    let oracle = packet.oracles.first().cloned().ok_or("oracle")?;
    let mut later_oracle = oracle.clone();
    later_oracle.test_id = "test:other".to_string();
    packet.oracles.push(later_oracle);
    let provenance = packet.provenance.first().cloned().ok_or("provenance")?;
    packet.provenance.push(provenance);

    let command = packet.verify_commands.first().cloned().ok_or("command")?;
    let test_id = test.test_id.clone();
    for (id, argv) in [
        ("verify:a-empty", vec![]),
        ("verify:z-tie", vec!["z"]),
        ("verify:m-tie", vec!["m1"]),
        ("verify:m-tie", vec!["m2"]),
    ] {
        let mut c = command.clone();
        c.command_id = id.to_string();
        c.test_id = Some(test_id.clone());
        c.argv = argv.into_iter().map(str::to_string).collect();
        packet.verify_commands.push(c);
    }
    Ok(packet)
}

fn check(packet: &PerlFactPacket, expected: &str, label: &str) {
    let (actual, findings) = digest(packet);
    assert!(findings > 0, "{label}: projection produced findings");
    assert_eq!(actual, expected, "{label}: findings digest");
}

/// The pre-index code took 41 s (distributed) and 28 s (star) at the cap in a
/// debug build under load, while the indexed path takes ~1-2 s: the old
/// scans were quadratic, so doubling the packet quadrupled the time. Compare
/// half the cap with the full cap on the same runner instead of bounding
/// seconds, so runner speed cancels out.
fn assert_projection_scales(shape: Shape, label: &str) -> Result<(), String> {
    let half = sized_packet(shape, CAP / 2)?;
    let full = sized_packet(shape, CAP)?;
    crate::testing::scale::assert_growth_within(label, CAP / 2, CAP, 3, |size| {
        let packet = if size == CAP { &full } else { &half };
        let (_, findings) = digest(packet);
        assert!(findings > 0, "{label}: projection produced findings");
    });
    Ok(())
}

#[test]
fn distributed_projection_time_grows_linearly_with_the_packet() -> Result<(), String> {
    assert_projection_scales(Shape::Distributed, "distributed")
}

#[test]
fn star_projection_time_grows_linearly_with_the_packet() -> Result<(), String> {
    assert_projection_scales(Shape::Star, "star")
}

#[test]
fn distributed_cap_projection_matches_pre_index_output() -> Result<(), String> {
    let packet = capped_packet(Shape::Distributed)?;
    check(&packet, DISTRIBUTED_DIGEST, "distributed");
    Ok(())
}

#[test]
fn star_cap_projection_matches_pre_index_output() -> Result<(), String> {
    let packet = capped_packet(Shape::Star)?;
    check(&packet, STAR_DIGEST, "star");
    Ok(())
}

#[test]
fn duplicate_key_projection_matches_pre_index_output() -> Result<(), String> {
    check(&duplicates_packet()?, DUPLICATES_DIGEST, "duplicates");
    Ok(())
}

#[test]
fn pre_index_debug_normalizes_only_absent_related_test_support() {
    let rendered = r#"[
    Finding {
        analysis_scope: Diff,
        miss_support: None,
        related_tests: [
            RelatedTest {
                name: "miss_support: None,",
                miss_support_extra: None,
                detail: OtherRecord {
                    miss_support: None,
                },
                miss_support: None,
            },
        ],
        other_records: [
            OtherRecord {
                miss_support: None,
            },
        ],
        other: OtherRecord {
            miss_support: None,
        },
    },
]"#;
    let expected = r#"[
    Finding {
        miss_support: None,
        related_tests: [
            RelatedTest {
                name: "miss_support: None,",
                miss_support_extra: None,
                detail: OtherRecord {
                    miss_support: None,
                },
            },
        ],
        other_records: [
            OtherRecord {
                miss_support: None,
            },
        ],
        other: OtherRecord {
            miss_support: None,
        },
    },
]"#;
    assert_eq!(pre_index_debug(rendered), expected);
}

#[test]
fn pre_index_debug_preserves_non_default_related_test_support() -> Result<(), String> {
    let packet = duplicates_packet()?;
    let mut findings = packet_to_findings_with_currentness(&packet, &BTreeMap::new(), |_, _| {
        crate::domain::SourceCurrentness::UnresolvedSubject
    });
    let related_test = findings
        .iter_mut()
        .flat_map(|finding| finding.related_tests.iter_mut())
        .next()
        .ok_or("expected a related test in the duplicate-key fixture")?;
    related_test.miss_support = Some(crate::domain::RelatedTestMissSupport {
        value: "row-owned miss_support: None, evidence".to_string(),
        flow_sink: None,
    });
    let rendered = pre_index_debug(&format!("{findings:#?}"));
    assert!(rendered.contains("miss_support: Some("));
    assert!(rendered.contains("row-owned miss_support: None, evidence"));
    let mut hasher = Sha256::new();
    hasher.update(rendered.as_bytes());
    assert_ne!(hex_bytes(&hasher.finalize()), DUPLICATES_DIGEST);
    Ok(())
}

#[test]
fn pre_index_debug_normalizes_only_default_related_test_role() {
    let rendered = r#"[
    Finding {
        analysis_scope: Diff,
        role: Contributing,
        related_tests: [
            RelatedTest {
                name: "role: Contributing, and RelatedTest {",
                role_extra: Contributing,
                detail: OtherRecord {
                    role: Contributing,
                },
                role: Contributing,
                miss_support: None,
            },
            RelatedTest {
                role: ExaminedOnly,
                miss_support: Some(
                    RelatedTestMissSupport {
                        value: "role: Contributing,",
                        flow_sink: None,
                    },
                ),
            },
        ],
        other_records: [
            OtherRecord {
                role: Contributing,
            },
        ],
        other: OtherRecord {
            role: Contributing,
        },
    },
]"#;
    let expected = r#"[
    Finding {
        role: Contributing,
        related_tests: [
            RelatedTest {
                name: "role: Contributing, and RelatedTest {",
                role_extra: Contributing,
                detail: OtherRecord {
                    role: Contributing,
                },
            },
            RelatedTest {
                role: ExaminedOnly,
                miss_support: Some(
                    RelatedTestMissSupport {
                        value: "role: Contributing,",
                        flow_sink: None,
                    },
                ),
            },
        ],
        other_records: [
            OtherRecord {
                role: Contributing,
            },
        ],
        other: OtherRecord {
            role: Contributing,
        },
    },
]"#;
    let normalized = pre_index_debug(rendered);
    assert_eq!(normalized, expected);
    // A role strip that ignored context would also drop the finding-level,
    // nested and later-sibling `role: Contributing,` lines.
    let broad_strip = normalized
        .lines()
        .filter(|line| !line.contains("role: Contributing,"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_ne!(broad_strip, expected);
}

#[test]
fn pre_index_debug_normalizes_only_owned_absent_later_fields() {
    let rendered = r#"[
    Finding {
        base_line: None,
        base_file: None,
        superseded_alignment_reason: None,
        static_limit_kind: None,
        probe: Probe {
            before_condition: None,
            base_line: None,
            base_file: None,
            detail: OtherRecord {
                before_condition: None,
            },
        },
        ripr: RiprEvidence {
            static_limit_kind: None,
            reach: StageEvidence {
                static_limit_kind: None,
                state: Yes,
                summary: "static_limit_kind: None,",
            },
            infect: StageEvidence {
                static_limit_kind: Some(
                    DynamicDispatch,
                ),
                state: Unknown,
            },
        },
        notes: [
            "base_line: None,",
        ],
        other: OtherRecord {
            base_line: None,
            base_file: None,
            superseded_alignment_reason: None,
        },
    },
    Finding {
        base_line: Some(
            7,
        ),
        superseded_alignment_reason: Some(
            "replaced",
        ),
    },
]"#;
    let expected = r#"[
    Finding {
        static_limit_kind: None,
        probe: Probe {
            base_line: None,
            base_file: None,
            detail: OtherRecord {
                before_condition: None,
            },
        },
        ripr: RiprEvidence {
            static_limit_kind: None,
            reach: StageEvidence {
                state: Yes,
                summary: "static_limit_kind: None,",
            },
            infect: StageEvidence {
                static_limit_kind: Some(
                    DynamicDispatch,
                ),
                state: Unknown,
            },
        },
        notes: [
            "base_line: None,",
        ],
        other: OtherRecord {
            base_line: None,
            base_file: None,
            superseded_alignment_reason: None,
        },
    },
    Finding {
        base_line: Some(
            7,
        ),
        superseded_alignment_reason: Some(
            "replaced",
        ),
    },
]"#;
    assert_eq!(pre_index_debug(rendered), expected);
}

#[test]
fn historical_projection_keeps_set_later_fields_observable() -> Result<(), String> {
    let packet = duplicates_packet()?;
    let findings = packet_to_findings_with_currentness(&packet, &BTreeMap::new(), |_, _| {
        crate::domain::SourceCurrentness::UnresolvedSubject
    });
    let first = findings.first().ok_or("expected a finding")?;
    // Control: the produced findings leave every later field unset, which is
    // what the pinned digest describes.
    assert!(findings.iter().all(|finding| {
        let stages = [
            &finding.ripr.reach,
            &finding.ripr.infect,
            &finding.ripr.propagate,
            &finding.ripr.reveal.observe,
            &finding.ripr.reveal.discriminate,
        ];
        finding.base_line.is_none()
            && finding.base_file.is_none()
            && finding.superseded_alignment_reason.is_none()
            && finding.probe.before_condition.is_none()
            && stages.iter().all(|stage| stage.static_limit_kind.is_none())
    }));
    let baseline = historical_projection_debug(&findings);
    assert!(baseline.contains("static_limit_kind: None,"));
    for field in [
        "base_line",
        "base_file",
        "superseded_alignment_reason",
        "before_condition",
        "static_limit_kind",
    ] {
        let mut changed = findings.clone();
        let target = changed.first_mut().ok_or("expected a finding")?;
        match field {
            "base_line" => target.base_line = Some(first.probe.location.line),
            "base_file" => target.base_file = Some(first.probe.location.file.clone()),
            "superseded_alignment_reason" => {
                target.superseded_alignment_reason = Some("replaced".to_string())
            }
            "before_condition" => target.probe.before_condition = Some("x > 0".to_string()),
            "static_limit_kind" => {
                target.ripr.infect.static_limit_kind =
                    Some(crate::domain::StaticLimitKind::DynamicDispatch)
            }
            _ => return Err("unknown later field".to_string()),
        }
        let rendered = historical_projection_debug(&changed);
        assert!(rendered.contains(&format!("{field}: Some(")), "{field}");
        assert_ne!(
            rendered, baseline,
            "{field} must remain observable when set"
        );
    }
    Ok(())
}

fn first_related(
    findings: &mut [crate::domain::Finding],
) -> Option<&mut crate::domain::RelatedTest> {
    findings
        .iter_mut()
        .flat_map(|finding| finding.related_tests.iter_mut())
        .next()
}

#[test]
fn pre_index_debug_preserves_non_default_related_test_role_support_and_name() -> Result<(), String>
{
    let packet = duplicates_packet()?;
    let mut findings = packet_to_findings_with_currentness(&packet, &BTreeMap::new(), |_, _| {
        crate::domain::SourceCurrentness::UnresolvedSubject
    });
    let digest_of = |findings: &[crate::domain::Finding]| {
        let rendered = historical_projection_debug(findings);
        let mut hasher = Sha256::new();
        hasher.update(rendered.as_bytes());
        (rendered, hex_bytes(&hasher.finalize()))
    };
    // Control: the produced rows are all the default role, which the pinned
    // digest describes.
    assert!(
        findings
            .iter()
            .flat_map(|finding| finding.related_tests.iter())
            .all(
                |row| row.role == crate::domain::RelatedTestRole::Contributing
                    && row.miss_support.is_none()
            )
    );
    let (_, original) = digest_of(&findings);
    assert_eq!(original, DUPLICATES_DIGEST);
    first_related(&mut findings)
        .ok_or("expected a related test")?
        .role = crate::domain::RelatedTestRole::ExaminedOnly;
    let (examined, examined_digest) = digest_of(&findings);
    assert!(examined.contains("role: ExaminedOnly,"));
    assert_ne!(examined_digest, original);
    first_related(&mut findings)
        .ok_or("expected a related test")?
        .miss_support = Some(crate::domain::RelatedTestMissSupport {
        value: "row-owned miss_support: None, and role: Contributing, evidence".to_string(),
        flow_sink: None,
    });
    let (supported, supported_digest) = digest_of(&findings);
    assert!(supported.contains("role: ExaminedOnly,"));
    assert!(supported.contains("miss_support: Some("));
    assert!(supported.contains("row-owned miss_support: None, and role: Contributing, evidence"));
    assert_ne!(supported_digest, examined_digest);
    first_related(&mut findings)
        .ok_or("expected a related test")?
        .name
        .push_str(" role: Contributing,");
    let (renamed, renamed_digest) = digest_of(&findings);
    assert!(renamed.contains(" role: Contributing,"));
    assert_ne!(renamed_digest, supported_digest);
    Ok(())
}

#[test]
fn historical_id_view_preserves_material_projection_fields() -> Result<(), String> {
    let packet = duplicates_packet()?;
    let findings = packet_to_findings_with_currentness(&packet, &BTreeMap::new(), |_, _| {
        crate::domain::SourceCurrentness::UnresolvedSubject
    });
    assert!(!findings.is_empty());
    let baseline = historical_projection_debug(&findings);
    assert!(baseline.contains("id: \"probe:lib/My/App.pm:6:return_value:perl\""));
    let mut changed_ids = findings.clone();
    changed_ids[0].id = "changed-native-finding".to_string();
    changed_ids[0].probe.id = crate::domain::ProbeId("changed-native-probe".to_string());
    assert_eq!(historical_projection_debug(&changed_ids), baseline);

    for field in ["file", "line", "expression", "class", "role", "support"] {
        let mut changed = findings.clone();
        match field {
            "file" => changed[0].probe.location.file = "lib/Wrong.pm".into(),
            "line" => changed[0].probe.location.line += 1,
            "expression" => changed[0].probe.expression.push_str(":changed"),
            "class" => {
                changed[0].class = if changed[0].class == crate::domain::ExposureClass::Exposed {
                    crate::domain::ExposureClass::NoStaticPath
                } else {
                    crate::domain::ExposureClass::Exposed
                }
            }
            "role" => {
                first_related(&mut changed)
                    .ok_or("missing related test")?
                    .role = crate::domain::RelatedTestRole::ExaminedOnly
            }
            "support" => {
                first_related(&mut changed)
                    .ok_or("missing related test")?
                    .miss_support = Some(crate::domain::RelatedTestMissSupport {
                    value: "row-owned evidence".to_string(),
                    flow_sink: None,
                })
            }
            _ => return Err("unknown material field".to_string()),
        }
        assert_ne!(
            historical_projection_debug(&changed),
            baseline,
            "{field} must remain observable"
        );
    }
    Ok(())
}
