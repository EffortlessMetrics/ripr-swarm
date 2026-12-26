//! Exercise the Linux manifest job with fixture bytes packaged by the server archive writers.
use super::*;
use crate::policy::distribution::parse_distribution_contract;
use crate::run::{capture_output_in_dir_with_envs, run_output_owned_in};
use serde_json::{Value, json};
use std::error::Error;
use yaml_rust2::{Yaml, YamlLoader};

const WORKFLOW: &str = ".github/workflows/server-archive-qualification.yml";
const REHEARSAL: &str = ".github/workflows/release-server-binaries.yml";
const RECEIPT: &str = "dist/server-archive-qualification-receipt.json";
const VERSION: &str = "0.11.0";
type TestResult<T = ()> = Result<T, Box<dyn Error>>;

fn write_json(path: &Path, value: &Value) -> TestResult<String> {
    fs::write(path, serde_json::to_vec(value)?)?;
    Ok(sha256_file(path)?)
}

struct Fixture {
    root: PathBuf,
    sha: String,
    tree: String,
    git_dir: String,
    steps: Vec<Yaml>,
    expected: Vec<Value>,
}

impl Fixture {
    fn new() -> TestResult<Self> {
        let root = crate::tests::temp_dir("server-size-receipt");
        let repo = crate::repo_root()?;
        let git = |rev: &str| -> Result<String, String> {
            run_output_owned_in("git", &["rev-parse".into(), rev.into()], &repo)
                .map(|value| value.trim().to_owned())
        };
        let workflow = fs::read_to_string(repo.join(WORKFLOW))?;
        let yaml = YamlLoader::load_from_str(&workflow)?;
        let steps = yaml[0]["jobs"]["manifest"]["steps"]
            .as_vec()
            .ok_or("manifest steps missing")?
            .clone();
        let mut fixture = Self {
            root,
            steps,
            sha: git("HEAD")?,
            tree: git("HEAD^{tree}")?,
            git_dir: git("--absolute-git-dir")?,
            expected: Vec::new(),
        };
        for dir in [".github/workflows", "dist", "build-identities"] {
            fs::create_dir_all(fixture.root.join(dir))?;
        }
        for path in [WORKFLOW, REHEARSAL, "Cargo.lock"] {
            fs::copy(repo.join(path), fixture.root.join(path))?;
        }
        let policy = fs::read_to_string(repo.join("policy/distribution.toml"))?;
        let lock = sha256_file(&repo.join("Cargo.lock"))?;
        let qualification_hash = sha256_file(&repo.join(WORKFLOW))?;
        let rehearsal_hash = sha256_file(&repo.join(REHEARSAL))?;
        for (index, row) in parse_distribution_contract("policy/distribution.toml", &policy)?
            .target
            .iter()
            .enumerate()
        {
            let target = &row.rust_target;
            let executable = &row.executable;
            let payload = fixture.root.join(target);
            fs::create_dir(&payload)?;
            // Each target has different bytes but exactly the same file sizes.
            let bytes = format!("fixture-{index}");
            fs::write(payload.join(executable), bytes.as_bytes())?;
            fs::write(payload.join("LICENSE-MIT"), b"mit")?;
            fs::write(payload.join("LICENSE-APACHE"), b"apache")?;
            fs::write(payload.join("README-server.txt"), b"notice")?;
            let files = payload::payload_file_identities(&payload, executable)?;
            let aggregate = payload::aggregate_payload_digest(&files)?;
            let exe_hash = sha256_file(&payload.join(executable))?;
            let asset = server_asset_name(VERSION, target, &row.archive);
            let archive = fixture.root.join("dist").join(&asset);
            match row.archive.as_str() {
                "zip" => create_zip_archive(&payload, &archive)?,
                "tar.gz" => create_tar_gz_archive(&payload, &archive)?,
                other => return Err(format!("unhandled fixture archive {other}").into()),
            }
            let archive_hash = sha256_file(&archive)?;
            let archive_size = fs::metadata(&archive)?.len();
            // The real per-target receipt, as the archive writer leaves it.
            write_release_server_receipt_in(
                &fixture.root.join("dist"),
                VERSION,
                target,
                executable,
                &row.archive,
                &payload,
                &archive,
            )?;
            fs::write(
                archive.with_file_name(format!("{asset}.sha256")),
                &archive_hash,
            )?;

            let retained = fixture.root.join(format!(
                "payload-identities/ripr-final-native-payload-{target}"
            ));
            fs::create_dir_all(&retained)?;
            fs::write(retained.join("payload-identity.md"), "fixture")?;
            let runtime =
                json!({"state":"unqualified", "source":"EffortlessMetrics/ripr-swarm#4489"});
            let identity = json!({"target":target, "version":VERSION, "executable":executable, "files":files,
                "source":{"commit_sha":fixture.sha,"tree_sha":fixture.tree}, "cargo_lock_sha256":lock,
                "payload_aggregate_sha256":aggregate, "native_runtime_evidence":runtime, "selected_features":[]});
            let producer = json!({"target":target, "version":VERSION, "executable":executable, "features":[],
                "source_commit":fixture.sha,"source_tree":fixture.tree,"cargo_lock_sha256":lock,"executable_sha256":exe_hash});
            let identity_hash = write_json(&retained.join("payload-identity.json"), &identity)?;
            let producer_hash = write_json(&retained.join("producer-build.json"), &producer)?;
            let build = json!({"target":target,"candidate_sha":fixture.sha,"candidate_tree":fixture.tree,
                "version":VERSION, "cargo_lock_sha256":lock, "qualification_workflow_sha256":qualification_hash,
                "rehearsal_workflow_sha256":rehearsal_hash, "rustc_verbose_version":"fixture",
                "cargo_verbose_version":"fixture","selected_features":[], "archive_file":asset,"archive_sha256":archive_hash,
                "archive_size_bytes":archive_size, "executable_size_bytes":9,"payload_total_size_bytes":24,
                "archive_readback_verified":true,"payload_identity_sha256":identity_hash,"producer_build_sha256":producer_hash,
                "payload_aggregate_sha256":aggregate,"producer_executable_sha256":exe_hash,"payload_file_count":4,
                "native_runtime_evidence":runtime});
            write_json(
                &fixture.root.join(format!("build-identities/{target}.json")),
                &build,
            )?;
            fixture.expected.push(build);
        }
        // The manifest, SHA256SUMS and assembly receipt come from the one
        // validated server assembler, as `release-server-manifest` writes them.
        let dist = fixture.root.join("dist");
        let outputs = render_release_server_assembly(&dist, VERSION, "fixture")?;
        fs::write(
            dist.join(format!("ripr-server-manifest-v{VERSION}.json")),
            outputs.manifest,
        )?;
        fs::write(dist.join("SHA256SUMS"), outputs.checksums)?;
        fs::write(
            dist.join(format!("ripr-server-assembly-v{VERSION}.receipt.json")),
            outputs.assembly_receipt,
        )?;
        Ok(fixture)
    }

    fn step(&self, name: &str) -> TestResult<std::process::ExitStatus> {
        let step = self
            .steps
            .iter()
            .find(|step| step["name"].as_str() == Some(name))
            .ok_or("manifest step missing")?;
        // The writer must use Actions' default success condition after verification.
        assert!(
            step["if"].is_badvalue(),
            "unexpected step condition on {name}"
        );
        assert_eq!(step["shell"].as_str(), Some("bash"));
        let expected_targets = step["env"]["EXPECTED_TARGETS"].as_str().unwrap_or("");
        let output = capture_output_in_dir_with_envs(
            "bash",
            &[
                "-c".to_owned(),
                step["run"].as_str().ok_or("step has no script")?.to_owned(),
            ],
            &self.root,
            name,
            &[
                ("GIT_DIR", &self.git_dir),
                ("EXPECTED_TARGETS", expected_targets),
                ("QUALIFICATION_VERSION", VERSION),
                ("CANDIDATE_SHA", &self.sha),
                ("CANDIDATE_REF", ""),
                ("REPOSITORY", "fixture"),
                ("RULESET_MODE", "fixture"),
                ("RULESET_SOURCE_URL", ""),
                ("RULESET_RESPONSE_SHA256", ""),
                ("RULESET_ID", ""),
            ],
            &[],
        )?;
        eprintln!("{name}: {} {}", output.status, output.stderr);
        Ok(output.status)
    }
}

#[test]
fn manifest_receipt_binds_each_size_to_its_target_and_executable_digest() -> TestResult {
    let fx = Fixture::new()?;
    let assemble = "Assemble retained payload and producer identities";
    let verify = "Verify aggregate checksums and artifact identities";
    let write = "Write qualification receipt";
    assert!(
        fx.steps
            .windows(2)
            .any(|pair| pair[0]["name"].as_str() == Some(verify)
                && pair[1]["name"].as_str() == Some(write)),
        "receipt writer must follow verification"
    );
    assert!(fx.step("Verify exact manifest inventory")?.success());
    assert!(fx.step(assemble)?.success());
    assert!(fx.step(verify)?.success());
    assert!(fx.step(write)?.success());
    let receipt_path = fx.root.join(RECEIPT);
    let receipt: Value = serde_json::from_slice(&fs::read(&receipt_path)?)?;
    let rows = receipt["build_identities"]
        .as_array()
        .ok_or("missing build identities")?;
    assert_eq!(rows.len(), 5);
    for expected in &fx.expected {
        assert!(rows.contains(expected));
        eprintln!(
            "{}: exe 9 B {}, payload 24 B {}, archive {} B {}",
            expected["target"],
            expected["producer_executable_sha256"],
            expected["payload_aggregate_sha256"],
            expected["archive_size_bytes"],
            expected["archive_sha256"]
        );
    }
    fs::remove_file(&receipt_path)?;

    for filename in ["payload-identities.json", "producer-builds.json"] {
        let path = fx.root.join(filename);
        let original = fs::read(&path)?;
        let mut swapped: Vec<Value> = serde_json::from_slice(&original)?;
        swapped[1] = swapped[0].clone();
        write_json(&path, &json!(swapped))?;
        assert_eq!(
            fx.step(verify)?.code(),
            Some(1),
            "accepted duplicate {filename} in place of a required target"
        );
        assert!(!receipt_path.exists());
        fs::write(path, original)?;
    }

    let path = fx.root.join("build-identities.json");
    let original = fs::read(&path)?;
    for field in [
        "archive_size_bytes",
        "executable_size_bytes",
        "payload_total_size_bytes",
    ] {
        let mut changed: Vec<Value> = serde_json::from_slice(&original)?;
        let size = changed[0][field].as_u64().ok_or("missing fixture size")?;
        changed[0][field] = json!(size + 1);
        write_json(&path, &json!(changed))?;
        assert_eq!(
            fx.step(verify)?.code(),
            Some(1),
            "accepted incorrect {field}"
        );
        assert!(!receipt_path.exists());
    }
    fs::write(path, original)?;

    // Rebind both retained receipt hashes to the wrong, equal-size executable.
    // The staged payload still names the original bytes.
    let build = &fx.expected[0];
    let target = build["target"].as_str().ok_or("missing target")?;
    let path = fx.root.join(format!(
        "payload-identities/ripr-final-native-payload-{target}/producer-build.json"
    ));
    let mut producer: Value = serde_json::from_slice(&fs::read(&path)?)?;
    producer["executable_sha256"] = fx.expected[1]["producer_executable_sha256"].clone();
    let mut wrong = build.clone();
    wrong["producer_build_sha256"] = json!(write_json(&path, &producer)?);
    wrong["producer_executable_sha256"] = producer["executable_sha256"].clone();
    write_json(
        &fx.root.join(format!("build-identities/{target}.json")),
        &wrong,
    )?;
    assert!(fx.step(assemble)?.success());
    assert_eq!(
        fx.step(verify)?.code(),
        Some(1),
        "accepted another platform's executable digest"
    );
    assert!(!receipt_path.exists());
    fs::remove_dir_all(fx.root)?;
    Ok(())
}
