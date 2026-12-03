use super::super::observe::Response;
use super::*;
use crate::release_authority::publication_inputs::RetainedRole;
use serde_json::json;
use std::io::Write;
use zip::{CompressionMethod, System, ZipWriter, write::SimpleFileOptions};

const REPO: &str = "fixture/source";
const COMMIT: &str = "1111111111111111111111111111111111111111";
const TREE: &str = "2222222222222222222222222222222222222222";
const BLOB: &str = "4444444444444444444444444444444444444444";
const ARTIFACT: &str = "repos/fixture/source/actions/artifacts/33";
const RUN: &str = "repos/fixture/source/actions/runs/22";

struct Api {
    replies: BTreeMap<(String, String), (u16, Vec<u8>)>,
    calls: Vec<(String, String)>,
}

impl Api {
    fn bytes(&mut self, path: &str, accept: &str, bytes: Vec<u8>) {
        self.replies
            .insert((path.into(), accept.into()), (200, bytes));
    }

    fn json(&mut self, path: &str, value: &Value) -> Result<(), String> {
        self.bytes(
            path,
            JSON,
            serde_json::to_vec(value).map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    fn change(&mut self, path: &str, pointer: &str, value: Value) -> Result<(), String> {
        let entry = self
            .replies
            .get_mut(&(path.into(), JSON.into()))
            .ok_or("fixture response missing")?;
        let mut json: Value = serde_json::from_slice(&entry.1).map_err(|e| e.to_string())?;
        let prior = json.pointer_mut(pointer).ok_or("fixture pointer missing")?;
        if *prior == value {
            return Err("fixture mutation altered nothing".into());
        }
        *prior = value;
        entry.1 = serde_json::to_vec(&json).map_err(|e| e.to_string())?;
        Ok(())
    }
}

impl GitHubRead for Api {
    fn get(&mut self, path: &str, accept: &str) -> Result<Response, String> {
        self.calls.push((path.into(), accept.into()));
        let (status, body) = self
            .replies
            .get(&(path.into(), accept.into()))
            .ok_or_else(|| format!("unexpected fixture GET {path} ({accept})"))?;
        Ok(Response {
            status: *status,
            body: body.clone(),
        })
    }
}

fn archive(files: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut writer = ZipWriter::new_stream(Vec::new());
    for (name, bytes) in files {
        writer
            .start_file(
                *name,
                SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Deflated)
                    .system(System::Unix)
                    .unix_permissions(0o644),
            )
            .map_err(|e| e.to_string())?;
        writer.write_all(bytes).map_err(|e| e.to_string())?;
    }
    writer
        .finish()
        .map(|writer| writer.into_inner())
        .map_err(|e| e.to_string())
}

fn fixture() -> Result<(Api, Vec<Value>), String> {
    let body = b"Fixture release body.\n";
    let files: &[(&str, &[u8])] = &[
        ("server.bin", b"public\0\xff"),
        ("manifest.json", b"{\"fixture\":true}"),
        ("checks/receipt.json", b"{\"ok\":true}"),
    ];
    let zip = archive(files)?;
    let digest = sha256_hex(&zip);
    let mut api = Api {
        replies: BTreeMap::new(),
        calls: Vec::new(),
    };
    api.json("repos/fixture/source", &json!({"id":17,"full_name":REPO}))?;
    api.json(
        RUN,
        &json!({
            "id":22,"repository":{"id":17,"full_name":REPO},"head_sha":COMMIT,
            "run_attempt":9,"status":"completed","conclusion":"failure"
        }),
    )?;
    api.json(
        ARTIFACT,
        &json!({
            "id":33,"expired":false,"digest":format!("sha256:{digest}"),
            "workflow_run":{"id":22,"repository_id":17,"head_sha":COMMIT}
        }),
    )?;
    api.bytes(&format!("{ARTIFACT}/zip"), BYTES, zip);
    api.json(
        &format!("repos/{REPO}/git/commits/{COMMIT}"),
        &json!({"sha":COMMIT,"tree":{"sha":TREE}}),
    )?;
    api.json(
        &format!("repos/{REPO}/git/trees/{TREE}"),
        &json!({
            "sha":TREE,"truncated":false,"tree":[
                {"path":"notes.md","mode":"100644","type":"blob","sha":BLOB}
            ]
        }),
    )?;
    api.bytes(
        &format!("repos/{REPO}/git/blobs/{BLOB}"),
        RAW,
        body.to_vec(),
    );
    let mut members = vec![json!({
        "name":"release-body.md","role":"release_body","channel":"github",
        "size":body.len(),"sha256":sha256_hex(body),"source":{
            "kind":"git_blob","repository":REPO,"repository_id":17,
            "commit":COMMIT,"path":"notes.md","blob":BLOB
        }
    })];
    for (name, bytes) in files {
        let role = if name.starts_with("checks/") {
            "retained_control"
        } else {
            "public_subject"
        };
        members.push(json!({
            "name":name,"role":role,
            "channel":"github","size":bytes.len(),"sha256":sha256_hex(bytes),
            "source":{"kind":"github_actions_artifact","repository":REPO,
                "repository_id":17,"run_id":22,"artifact_id":33,
                "head_sha":COMMIT,"artifact_sha256":digest,"member":name}
        }));
    }
    Ok((api, members))
}

fn metadata(values: &[Value]) -> Result<Vec<RetainedMember>, String> {
    // Component fixtures supply metadata, never VerifiedShipInputs or live
    // authority. The production capture constructor requires that capability.
    values
        .iter()
        .cloned()
        .map(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
        .collect()
}

fn refusal<T>(result: Result<T, String>) -> Result<String, String> {
    result
        .err()
        .ok_or_else(|| "invalid retained origin was admitted".to_string())
}

fn replace_archive(
    api: &mut Api,
    members: &mut [Value],
    files: &[(&str, &[u8])],
) -> Result<(), String> {
    let bytes = archive(files)?;
    let digest = sha256_hex(&bytes);
    for member in members
        .iter_mut()
        .filter(|v| v["source"]["kind"] == "github_actions_artifact")
    {
        member["source"]["artifact_sha256"] = json!(digest);
    }
    api.change(ARTIFACT, "/digest", json!(format!("sha256:{digest}")))?;
    api.bytes(&format!("{ARTIFACT}/zip"), BYTES, bytes);
    Ok(())
}

#[test]
fn origin_captures_all_members_without_attempt_qualification() -> Result<(), String> {
    let (mut api, values) = fixture()?;
    let members = metadata(&values)?;
    let captured = capture_members(&mut api, &members)?;
    assert_eq!(captured.len(), 4);
    assert_eq!(captured[0].1, b"Fixture release body.\n");
    assert_eq!(captured[1].1, b"public\0\xff");
    assert_eq!(captured[2].1, b"{\"fixture\":true}");
    assert_eq!(captured[3].0.role(), RetainedRole::RetainedControl);
    assert_eq!(captured[3].1, b"{\"ok\":true}");
    assert_eq!(
        api.calls
            .iter()
            .filter(|(path, _)| path.ends_with("/zip"))
            .count(),
        1
    );
    assert!(
        api.calls
            .iter()
            .all(|(path, _)| !path.contains("/attempts/"))
    );
    // The latest attempt in this fixture failed; this reader establishes
    // bytes/origin only and returns no qualification or creation-attempt fact.
    api.bytes(&format!("{ARTIFACT}/zip"), BYTES, b"changed later".to_vec());
    assert_eq!(captured[1].1, b"public\0\xff");
    assert_eq!(captured[3].1, b"{\"ok\":true}");
    Ok(())
}

#[test]
fn origin_refuses_rebound_repository_run_artifact_and_bytes() -> Result<(), String> {
    for (path, changes, expected) in [
        (
            "repos/fixture/source",
            vec![("/id", json!(18)), ("/full_name", json!("fixture/other"))],
            "retained source repository id or name changed",
        ),
        (
            RUN,
            vec![
                ("/id", json!(23)),
                ("/repository/id", json!(18)),
                ("/repository/full_name", json!("fixture/other")),
                (
                    "/head_sha",
                    json!("5555555555555555555555555555555555555555"),
                ),
            ],
            "retained artifact run repository or head differs",
        ),
        (
            ARTIFACT,
            vec![
                ("/id", json!(34)),
                ("/expired", json!(true)),
                ("/workflow_run/id", json!(23)),
                ("/workflow_run/repository_id", json!(18)),
                (
                    "/workflow_run/head_sha",
                    json!("5555555555555555555555555555555555555555"),
                ),
                ("/digest", json!(format!("sha256:{}", "0".repeat(64)))),
            ],
            "retained artifact identity, origin, availability or digest differs",
        ),
    ] {
        for (pointer, value) in changes {
            let (mut api, values) = fixture()?;
            let members = metadata(&values)?;
            assert_eq!(capture_members(&mut api, &members)?.len(), 4);
            api.change(path, pointer, value)?;
            assert_eq!(
                refusal(capture_members(&mut api, &members))?,
                expected,
                "{path} {pointer}"
            );
        }
    }
    let (mut api, values) = fixture()?;
    let members = metadata(&values)?;
    api.bytes(&format!("{ARTIFACT}/zip"), BYTES, b"other archive".to_vec());
    let error = capture_members(&mut api, &members)
        .err()
        .unwrap_or_default();
    assert!(error.contains("archive digest differs"), "{error}");
    api.bytes(
        "repos/fixture/source",
        JSON,
        b"{\"id\":17,\"id\":17,\"full_name\":\"fixture/source\"}".to_vec(),
    );
    let error = capture_members(&mut api, &members)
        .err()
        .unwrap_or_default();
    assert!(error.contains("unambiguous JSON"), "{error}");
    Ok(())
}

#[test]
fn origin_requires_complete_archive_controls_and_refuses_role_aliases() -> Result<(), String> {
    for files in [
        vec![
            ("server.bin", b"public\0\xff".as_slice()),
            ("manifest.json", b"{\"fixture\":true}".as_slice()),
        ],
        vec![
            ("server.bin", b"public\0\xff".as_slice()),
            ("manifest.json", b"{\"fixture\":true}".as_slice()),
            ("checks/receipt.json", b"{\"ok\":true}".as_slice()),
            ("extra.bin", b"extra".as_slice()),
        ],
    ] {
        let (mut api, mut values) = fixture()?;
        replace_archive(&mut api, &mut values, &files)?;
        let error = refusal(capture_members(&mut api, &metadata(&values)?))?;
        assert!(error.contains("complete catalog"), "{error}");
    }
    let (mut api, mut values) = fixture()?;
    replace_archive(
        &mut api,
        &mut values,
        &[
            ("server.bin", b"public\0\xff"),
            ("manifest.json", b"{\"fixture\":true}"),
            ("checks/receipt.json", b"{\"no\":true}"),
        ],
    )?;
    let error = refusal(capture_members(&mut api, &metadata(&values)?))?;
    assert!(
        error.contains("checks/receipt.json") && error.contains("other size or bytes"),
        "{error}"
    );
    let (mut api, mut values) = fixture()?;
    let mut alias = values[3].clone();
    alias["name"] = json!("promoted-control.bin");
    alias["role"] = json!("public_subject");
    values.push(alias);
    let error = refusal(capture_members(&mut api, &metadata(&values)?))?;
    assert!(error.contains("aliased to another role"), "{error}");
    assert!(
        api.calls.is_empty(),
        "role aliases refuse before origin access"
    );
    let (mut api, mut values) = fixture()?;
    values[3]["source"]["run_id"] = json!(23);
    let error = refusal(capture_members(&mut api, &metadata(&values)?))?;
    assert!(error.contains("contradictory origin identities"), "{error}");
    let (mut api, values) = fixture()?;
    assert_eq!(capture_members(&mut api, &metadata(&values)?)?.len(), 4);
    Ok(())
}

#[test]
fn origin_binds_git_commit_path_regular_mode_blob_and_actual_body() -> Result<(), String> {
    let commit = format!("repos/{REPO}/git/commits/{COMMIT}");
    let tree = format!("repos/{REPO}/git/trees/{TREE}");
    for (path, pointer, value, expected) in [
        (
            commit.as_str(),
            "/sha",
            json!(TREE),
            "retained Git commit differs",
        ),
        (
            tree.as_str(),
            "/sha",
            json!(COMMIT),
            "retained Git tree identity or completeness differs",
        ),
        (
            tree.as_str(),
            "/truncated",
            json!(true),
            "retained Git tree identity or completeness differs",
        ),
        (
            tree.as_str(),
            "/tree/0/path",
            json!("other.md"),
            "retained Git path is absent",
        ),
        (
            tree.as_str(),
            "/tree/0/mode",
            json!("120000"),
            "retained Git path is not the exact regular blob",
        ),
        (
            tree.as_str(),
            "/tree/0/type",
            json!("commit"),
            "retained Git path is not the exact regular blob",
        ),
        (
            tree.as_str(),
            "/tree/0/sha",
            json!(TREE),
            "retained Git path is not the exact regular blob",
        ),
    ] {
        let (mut api, values) = fixture()?;
        api.change(path, pointer, value)?;
        assert_eq!(
            refusal(capture_members(&mut api, &metadata(&values)?))?,
            expected,
            "{pointer}"
        );
    }
    let (mut api, values) = fixture()?;
    api.bytes(
        &format!("repos/{REPO}/git/blobs/{BLOB}"),
        RAW,
        b"other release body".to_vec(),
    );
    let error = refusal(capture_members(&mut api, &metadata(&values)?))?;
    assert!(
        error.contains("release-body.md") && error.contains("other size or bytes"),
        "{error}"
    );
    let (mut api, values) = fixture()?;
    let entry = api
        .replies
        .get_mut(&(format!("{ARTIFACT}/zip"), BYTES.into()))
        .ok_or("fixture download missing")?;
    entry.0 = 404;
    assert_eq!(
        refusal(capture_members(&mut api, &metadata(&values)?))?,
        format!("retained source GET {ARTIFACT}/zip did not yield complete bounded bytes")
    );
    let (mut api, values) = fixture()?;
    assert_eq!(capture_members(&mut api, &metadata(&values)?)?.len(), 4);
    Ok(())
}
