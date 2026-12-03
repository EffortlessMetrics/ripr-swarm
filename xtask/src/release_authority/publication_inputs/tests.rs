use super::*;
use crate::release_authority::release_authorization_packet::tests::{
    Kind, REPOSITORY, REPOSITORY_ID, draft, oid, parsed, set_operations,
};
use crate::release_crates_io_transaction::{
    CratesIoTransactionRequest, PackageNode, package_set_sha256,
};
use crate::release_github_transaction::model::{
    ExpectedSubject, GitHubReleaseTransactionRequest, subject_inventory_sha256,
};

/// Ship, catalog and transaction-request fixture bytes, in that order.
pub(in crate::release_authority) type WireInputs = (Vec<u8>, Vec<u8>, Vec<u8>);

/// Test-only wire fixture, shared with the private whole-observation control.
/// It has no production constructor and is never live authority itself.
pub(in crate::release_authority) struct Case {
    pub(in crate::release_authority) packet_draft: Json,
    pub(in crate::release_authority) ship: Json,
    pub(in crate::release_authority) catalog: Json,
    pub(in crate::release_authority) request: Json,
    scope: Vec<u8>,
    kind: Kind,
}

fn bytes(value: &Json) -> Result<Vec<u8>, String> {
    Ok(
        crate::exact_schema_json::parse(value.to_string().as_bytes())?
            .to_string()
            .into_bytes(),
    )
}

fn refusal<T>(result: Result<T, String>, label: &str) -> Result<String, String> {
    result
        .err()
        .ok_or_else(|| format!("{label}: invalid publication inputs were admitted"))
}

pub(in crate::release_authority) fn case(kind: Kind) -> Result<Case, String> {
    let mut packet_draft = draft(kind);
    let mut members = Vec::new();
    let (github, crates_io, request, subjects) = match kind {
        Kind::PublicRc | Kind::StableGithub => {
            let subjects = vec![ExpectedSubject {
                name: "server.tar.gz".into(),
                kind: "server_archive".into(),
                size: 3,
                sha256: sha256_hex(b"abc"),
            }];
            let inventory = subject_inventory_sha256(&subjects)?;
            let body_sha256 = sha256_hex(b"release text");
            members.push(json!({
                "name": "release-body.md", "role": "release_body", "channel": "github",
                "size": 12, "sha256": body_sha256,
                "source": {"kind": "git_blob", "repository": REPOSITORY,
                    "repository_id": REPOSITORY_ID, "commit": oid('3'),
                    "path": "release/body.md", "blob": oid('6')},
            }));
            for (name, role, content) in [
                ("server.tar.gz", "public_subject", b"abc".as_slice()),
                (
                    "qualification.json",
                    "retained_control",
                    b"retained control".as_slice(),
                ),
            ] {
                members.push(artifact_member(name, role, "github", content));
            }
            let github = json!({"body_sha256": body_sha256,
                "subject_inventory_sha256": inventory, "subjects": subjects});
            let rc = kind == Kind::PublicRc;
            let request = json!({
                "schema": "ripr.release.github_transaction.request.v1", "repository": REPOSITORY,
                "mode": if rc { "public_rc" } else { "stable" }, "product_version": "0.11.0",
                "candidate_sha": oid('1'), "candidate_tree": oid('2'),
                "tag": if rc { "v0.11.0-rc.1" } else { "v0.11.0" },
                "title": "Release fixture", "body_sha256": body_sha256, "prerelease": rc,
                "ship_packet_sha256": "0".repeat(64),
                "stable_decision_sha256": (!rc).then(|| "e".repeat(64)),
                "subject_inventory_sha256": inventory, "subjects": subjects,
                "provenance": {"signer_workflow": format!("{REPOSITORY}/.github/workflows/release.yml"),
                    "source_ref": "refs/heads/main"},
                "withheld_channels": {"crates_io": false, "npm": false,
                    "vs_marketplace": false, "open_vsx": false},
            });
            let packet_subjects = json!([{"class": "server_archive", "name": subjects[0].name,
                "sha256": format!("sha256:{}", subjects[0].sha256)}]);
            (github, Json::Null, request, packet_subjects)
        }
        Kind::StableCrates => {
            let packages = vec![
                PackageNode {
                    name: "support".into(),
                    version: "0.2.0".into(),
                    crate_sha256: sha256_hex(b"support"),
                    size: 7,
                    requires: vec![],
                },
                PackageNode {
                    name: "facade".into(),
                    version: "0.11.0".into(),
                    crate_sha256: sha256_hex(b"facade"),
                    size: 6,
                    requires: vec!["support".into()],
                },
            ];
            let inventory = package_set_sha256(&packages)?;
            members.push(artifact_member(
                "support-0.2.0.crate",
                "package_archive",
                "crates_io",
                b"support",
            ));
            members.push(artifact_member(
                "facade-0.11.0.crate",
                "package_archive",
                "crates_io",
                b"facade",
            ));
            let selection = json!({"package_set_sha256": inventory, "packages": packages});
            let request = json!({
                "schema": "ripr.release.crates_io_transaction.request.v1", "registry": "crates.io",
                "candidate_sha": oid('1'), "candidate_tree": oid('2'),
                "ship_packet_sha256": "0".repeat(64), "stable_decision_sha256": "e".repeat(64),
                "package_set_sha256": inventory, "packages": packages,
            });
            let mut packet_subjects = packages
                .iter()
                .map(|package| {
                    json!({"class": "crate",
                        "name": format!("{}-{}.crate", package.name, package.version),
                        "sha256": format!("sha256:{}", package.crate_sha256)})
                })
                .collect::<Vec<_>>();
            packet_subjects.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            (Json::Null, selection, request, json!(packet_subjects))
        }
        _ => return Err("unsupported publication-input fixture".into()),
    };
    packet_draft["subjects"] = subjects;
    packet_draft["transaction"]["schema"] = request["schema"].clone();
    let mut case = Case {
        packet_draft,
        ship: json!({"schema": "ripr.release.ship_packet.v1", "publication_inputs": {
            "schema": "ripr.release.publication_inputs.v1", "decision": "ship",
            "repository": {"id": REPOSITORY_ID, "name": REPOSITORY},
            "product_version": "0.11.0", "source": {"commit": oid('1'), "tree": oid('2')},
            "retained_catalog_sha256": "0".repeat(64), "github": github, "crates_io": crates_io,
            "signed_provenance": {"disposition": "required"},
        }}),
        catalog: json!({"schema": "ripr.release.retained_catalog.v1", "members": members}),
        request,
        scope: b"Accepted selection: no signed source provenance attestation.".to_vec(),
        kind,
    };
    case.refresh()?;
    Ok(case)
}

fn artifact_member(name: &str, role: &str, channel: &str, content: &[u8]) -> Json {
    json!({"name": name, "role": role, "channel": channel, "size": content.len(),
        "sha256": sha256_hex(content), "source": {"kind": "github_actions_artifact",
            "repository": REPOSITORY, "repository_id": REPOSITORY_ID,
            "run_id": 202, "artifact_id": 303, "head_sha": oid('8'),
            "artifact_sha256": "a".repeat(64), "member": name}})
}

impl Case {
    pub(in crate::release_authority) fn refresh(&mut self) -> Result<(), String> {
        self.ship["publication_inputs"]["retained_catalog_sha256"] =
            json!(sha256_hex(&bytes(&self.catalog)?));
        let ship_sha = sha256_hex(&bytes(&self.ship)?);
        self.request["ship_packet_sha256"] = json!(ship_sha);
        self.packet_draft["evidence"]["ship_packet"] = json!(format!("sha256:{ship_sha}"));
        let id = if self.kind == Kind::StableCrates {
            serde_json::from_value::<CratesIoTransactionRequest>(self.request.clone())
                .map_err(|error| error.to_string())?
                .request_id()?
        } else {
            serde_json::from_value::<GitHubReleaseTransactionRequest>(self.request.clone())
                .map_err(|error| error.to_string())?
                .request_id()?
        };
        self.packet_draft["transaction"]["request_id"] = json!(id);
        Ok(())
    }

    pub(in crate::release_authority) fn wire(&self) -> Result<WireInputs, String> {
        Ok((
            bytes(&self.ship)?,
            bytes(&self.catalog)?,
            bytes(&self.request)?,
        ))
    }

    fn check(&self) -> Result<Inputs, String> {
        let (ship, catalog, request) = self.wire()?;
        bind_inputs(
            &parsed(&self.packet_draft)?,
            &ship,
            &catalog,
            &request,
            |_| Ok(Some(self.scope.clone())),
        )
    }

    fn select_nonclaim(&mut self) -> Result<(), String> {
        self.ship["publication_inputs"]["signed_provenance"] = json!({
            "disposition": "not_applicable_with_reason", "reason": "Retained selected scope",
            "nonclaim": NONCLAIM, "accepted_scope": {"kind": "git_blob", "repository": REPOSITORY,
                "commit": oid('3'), "path": "docs/selected-scope.md", "sha256": sha256_hex(&self.scope),
                "section": "0.6 accepted deferrals"},
        });
        self.refresh()
    }
}

#[test]
fn ship_inputs_bind_existing_request_owners_and_manifest_versions() -> Result<(), String> {
    for kind in [Kind::PublicRc, Kind::StableGithub, Kind::StableCrates] {
        let case = case(kind)?;
        let bound = case.check()?;
        assert_eq!(
            bound.request_id,
            case.packet_draft["transaction"]["request_id"]
        );
        assert!(!bound.catalog.members.is_empty());
        assert!(matches!(
            bound.projection.signed_provenance,
            SelectedPolicy::Required {}
        ));
        if kind == Kind::StableCrates {
            let packages = &bound
                .projection
                .crates_io
                .as_ref()
                .ok_or("no crate selection")?
                .packages;
            assert_eq!(packages[0].version, "0.2.0");
            assert_eq!(packages[1].requires, ["support"]);
        } else {
            assert_eq!(bound.projection.product_version, "0.11.0");
            assert_eq!(
                bound
                    .catalog
                    .members
                    .iter()
                    .filter(|m| m.role() == RetainedRole::RetainedControl)
                    .count(),
                1
            );
        }
    }
    Ok(())
}

#[test]
fn ship_nonclaim_requires_explicit_approved_scope_and_exact_bytes() -> Result<(), String> {
    let mut case = case(Kind::StableGithub)?;
    // Denial of attestation creation does not alter Required verification.
    set_operations(
        &mut case.packet_draft,
        &[
            "create_annotated_tag",
            "github_asset_upload",
            "github_release_create",
            "read_event_artifact_attestation",
            "record_consumption_receipt",
            "request_named_environment",
        ],
    );
    assert!(matches!(
        case.check()?.projection.signed_provenance,
        SelectedPolicy::Required {}
    ));
    case.select_nonclaim()?;
    assert!(matches!(
        case.check()?.projection.signed_provenance,
        SelectedPolicy::NotApplicableWithReason { .. }
    ));
    let (ship, catalog, request) = case.wire()?;
    let packet = parsed(&case.packet_draft)?;
    for (seen, expected) in [
        (Ok(None), "accepted scope Git bytes are unavailable"),
        (
            Ok(Some(b"changed scope".to_vec())),
            "accepted scope bytes differ from the selected content digest",
        ),
        (
            Err("scope read unavailable".to_string()),
            "scope read unavailable",
        ),
    ] {
        assert!(
            bind_inputs(&packet, &ship, &catalog, &request, |_| seen)
                .is_err_and(|error| error == expected)
        );
    }
    for (field, expected) in [
        ("disposition", "publication_inputs: unknown variant ``"),
        (
            "nonclaim",
            "selected nonclaim lacks an exact supported scope binding",
        ),
        ("accepted_scope", "publication_inputs: invalid type: string"),
        (
            "reason",
            "selected nonclaim lacks an exact supported scope binding",
        ),
    ] {
        let previous = case.ship["publication_inputs"]["signed_provenance"].clone();
        case.ship["publication_inputs"]["signed_provenance"][field] = json!("");
        case.refresh()?;
        let observed = refusal(case.check(), field)?;
        if matches!(field, "disposition" | "accepted_scope") {
            assert!(observed.starts_with(expected), "{field}: {observed}");
        } else {
            assert_eq!(observed, expected, "{field}");
        }
        case.ship["publication_inputs"]["signed_provenance"] = previous;
    }
    Ok(())
}

#[test]
fn ship_input_join_refuses_rebound_source_version_request_and_inventory() -> Result<(), String> {
    for (changed, expected) in [
        (
            "repository",
            "ship projection schema, decision or source identity is not admitted",
        ),
        (
            "commit",
            "ship projection schema, decision or source identity is not admitted",
        ),
        (
            "tree",
            "GitHub request differs from the authenticated ship/packet identities",
        ),
        (
            "version",
            "GitHub request differs from the authenticated ship/packet identities",
        ),
        (
            "body",
            "GitHub request differs from the authenticated ship/packet identities",
        ),
        (
            "stable",
            "GitHub request differs from the authenticated ship/packet identities",
        ),
        (
            "subjects",
            "exact request identity or complete subject inventory differs from the live packet",
        ),
        (
            "schema",
            "GitHub request differs from the authenticated ship/packet identities",
        ),
    ] {
        let mut case = case(Kind::StableGithub)?;
        match changed {
            "repository" => case.ship["publication_inputs"]["repository"]["id"] = json!(99),
            "commit" => case.ship["publication_inputs"]["source"]["commit"] = json!(oid('9')),
            "tree" => case.request["candidate_tree"] = json!(oid('9')),
            "version" => case.ship["publication_inputs"]["product_version"] = json!("0.12.0"),
            "body" => case.request["body_sha256"] = json!("9".repeat(64)),
            "stable" => case.request["stable_decision_sha256"] = json!("9".repeat(64)),
            "subjects" => {
                case.packet_draft["subjects"][0]["sha256"] =
                    json!(format!("sha256:{}", "9".repeat(64)));
            }
            "schema" => case.packet_draft["transaction"]["schema"] = json!("other-request/v1"),
            _ => return Err("unknown join mutation".into()),
        }
        case.refresh()?;
        assert_eq!(refusal(case.check(), changed)?, expected, "{changed}");
    }
    let mut case = case(Kind::StableGithub)?;
    case.request["title"] = json!("A different authorizer-unapproved request");
    assert!(
        case.check().is_err_and(|error| {
            error == "exact request identity or complete subject inventory differs from the live packet"
        }),
        "same files cannot borrow another request id"
    );
    Ok(())
}

#[test]
fn ship_input_projection_refuses_unknown_missing_and_noncanonical_wire() -> Result<(), String> {
    for (changed, expected) in [
        ("extra", "publication_inputs: unknown field `permit`"),
        ("missing", "publication_inputs: missing field `crates_io`"),
        (
            "decision",
            "ship projection schema, decision or source identity is not admitted",
        ),
        ("policy", "publication_inputs: unknown variant `verified`"),
        (
            "required_extra",
            "publication_inputs: unknown field `waiver`",
        ),
        (
            "artifact_attempt",
            "retained catalog: unknown field `run_attempt`",
        ),
        (
            "git_repository_id",
            "retained catalog: missing field `repository_id`",
        ),
    ] {
        let mut case = case(Kind::StableGithub)?;
        match changed {
            "extra" => case.ship["publication_inputs"]["permit"] = json!(true),
            "missing" => {
                case.ship["publication_inputs"]
                    .as_object_mut()
                    .ok_or("projection")?
                    .remove("crates_io");
            }
            "decision" => case.ship["publication_inputs"]["decision"] = json!("do_not_ship"),
            "policy" => {
                case.ship["publication_inputs"]["signed_provenance"] =
                    json!({"disposition": "verified"});
            }
            "required_extra" => {
                case.ship["publication_inputs"]["signed_provenance"]["waiver"] = json!(true);
            }
            "artifact_attempt" => case.catalog["members"][1]["source"]["run_attempt"] = json!(2),
            "git_repository_id" => {
                case.catalog["members"][0]["source"]
                    .as_object_mut()
                    .ok_or("source")?
                    .remove("repository_id");
            }
            _ => return Err("unknown wire mutation".into()),
        }
        case.refresh()?;
        let observed = refusal(case.check(), changed)?;
        if changed == "decision" {
            assert_eq!(observed, expected);
        } else {
            assert!(observed.starts_with(expected), "{changed}: {observed}");
        }
    }
    let case = case(Kind::StableGithub)?;
    let (ship, catalog, request) = case.wire()?;
    let original = String::from_utf8(ship).map_err(|e| e.to_string())?;
    for changed in [
        format!("{original}\n"),
        original.replacen(
            "\"schema\":\"ripr.release.ship_packet.v1\"",
            "\"schema\":\"ignored\",\"schema\":\"ripr.release.ship_packet.v1\"",
            1,
        ),
    ] {
        let mut packet = parsed(&case.packet_draft)?;
        packet.evidence.insert(
            EvidenceKind::ShipPacket,
            Some(format!("sha256:{}", sha256_hex(changed.as_bytes()))),
        );
        assert!(
            bind_inputs(&packet, changed.as_bytes(), &catalog, &request, |_| Ok(
                None
            ))
            .is_err_and(|error| error == "publication input is not exact canonical JSON")
        );
    }
    Ok(())
}

#[test]
fn retained_catalog_refuses_omissions_aliases_and_source_rebinding() -> Result<(), String> {
    // A distinct logical control and distinct physical member are useful.
    // The case-alias negative below changes only the logical name; neither
    // public inventory nor physical source aliasing can reject it instead.
    let control = artifact_member(
        "case-alias-control.json",
        "retained_control",
        "github",
        b"distinct control",
    );
    let mut useful = case(Kind::StableGithub)?;
    useful.catalog["members"]
        .as_array_mut()
        .ok_or("members")?
        .push(control.clone());
    useful.refresh()?;
    assert_eq!(useful.check()?.catalog.members.len(), 4);

    for (changed, expected) in [
        (
            "missing",
            "catalog is missing selected members or has an ambiguous release body",
        ),
        (
            "extra",
            "catalog public member differs from the complete selected inventory",
        ),
        (
            "case_alias",
            "catalog member name/size/digest is invalid, duplicated or case-aliased",
        ),
        (
            "control_role",
            "a public subject cannot be relabelled as retained control",
        ),
        (
            "physical_alias",
            "one physical retained member is reused under multiple catalog roles or names",
        ),
        (
            "artifact_head",
            "one artifact id is rebound to different origin facts",
        ),
        (
            "foreign_repository",
            "catalog source belongs to another repository identity",
        ),
        (
            "traversal",
            "Actions catalog source needs exact run/artifact/head/archive/member identities",
        ),
        (
            "size",
            "catalog public member differs from the complete selected inventory",
        ),
    ] {
        let mut case = case(Kind::StableGithub)?;
        match changed {
            "missing" => {
                case.catalog["members"]
                    .as_array_mut()
                    .ok_or("members")?
                    .remove(1);
            }
            "case_alias" => {
                let mut member = control.clone();
                member["name"] = json!("SERVER.TAR.GZ");
                case.catalog["members"]
                    .as_array_mut()
                    .ok_or("members")?
                    .push(member);
            }
            "extra" | "physical_alias" => {
                let mut member = case.catalog["members"][1].clone();
                member["name"] = json!("extra.bin");
                if changed == "physical_alias" {
                    member["role"] = json!("retained_control");
                } else {
                    member["source"]["member"] = member["name"].clone();
                }
                case.catalog["members"]
                    .as_array_mut()
                    .ok_or("members")?
                    .push(member);
            }
            "control_role" => case.catalog["members"][1]["role"] = json!("retained_control"),
            "artifact_head" => case.catalog["members"][2]["source"]["head_sha"] = json!(oid('9')),
            "foreign_repository" => {
                case.catalog["members"][1]["source"]["repository_id"] = json!(99);
            }
            "traversal" => {
                case.catalog["members"][1]["source"]["member"] = json!("../server.tar.gz");
            }
            "size" => case.catalog["members"][1]["size"] = json!(4),
            _ => return Err("unknown catalog mutation".into()),
        }
        case.refresh()?;
        assert_eq!(refusal(case.check(), changed)?, expected, "{changed}");
    }
    Ok(())
}

#[test]
fn publication_input_capture_is_bounded_and_owns_the_read_bytes() -> Result<(), String> {
    let dir = crate::tests::temp_dir("publication-input-capture");
    let path = dir.join("input.json");
    std::fs::write(&path, b"captured").map_err(|e| e.to_string())?;
    let path_text = path.to_str().ok_or("fixture path is not UTF-8")?;
    let captured = read_input(path_text)?;
    std::fs::write(&path, b"different").map_err(|e| e.to_string())?;
    assert_eq!(captured, b"captured");
    for (content, expected) in [
        (
            Vec::new(),
            "publication input must contain 1 byte through 1 MiB",
        ),
        (
            vec![b'x'; MAX_INPUT + 1],
            "publication input must be a regular file of at most 1 MiB",
        ),
    ] {
        std::fs::write(&path, content).map_err(|e| e.to_string())?;
        assert!(read_input(path_text).is_err_and(|error| error == expected));
    }
    assert!(
        read_input(dir.to_str().ok_or("fixture root UTF-8")?).is_err_and(|error| {
            error == "publication input must be a regular file of at most 1 MiB"
                || error.starts_with("open publication input")
        })
    );
    std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
}
