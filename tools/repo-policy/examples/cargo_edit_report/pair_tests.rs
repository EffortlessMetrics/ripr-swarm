use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

struct CaptureDir(PathBuf);

impl Drop for CaptureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn reuse_checks_native_status_expected_source_and_the_observed_bytes()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "cargo-edit-pair-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir_all(root.parent().ok_or("missing temporary directory")?)?;
    fs::create_dir(&root)?;
    let scratch = CaptureDir(root);
    let root = &scratch.0;
    let argv = [
        "cargo",
        "build",
        "--offline",
        "--locked",
        "-j",
        "1",
        "--timings",
        "--message-format=json",
        "-p",
        "p",
        "--lib",
    ];
    let plan=json!({
       "schema":1,"plan":[["cold",argv],["warm",argv]],"host":"Linux","root":"/src","target":"/src/target",
       "initial_target":"absent","cargo":"cargo 1.95.0\nhost: test","rustc":"rustc 1.95.0\nhost: test",
       "lock":digest(b"lock"),"cargo_config":digest(b""),"env":{"CARGO_INCREMENTAL":"0","CARGO_BUILD_JOBS":"1"}
    }).to_string();
    fs::write(root.join("plan.json"), &plan)?;
    let plan_pin = digest(plan.as_bytes());
    let source = json!({"head":"a".repeat(40),"tree":"b".repeat(40),"changes_sha256":digest(b""),"paths":[]});
    let mut selections = Vec::new();
    for (label, fresh) in [("cold", false), ("warm", true)] {
        let artifact = json!({"reason":"compiler-artifact","package_id":"path+file:///src/p#1.0.0",
            "target":{"name":"p","kind":["lib"],"crate_types":["lib"],"edition":"2021","src_path":"/src/p/lib.rs"},
            "profile":{"opt_level":"0","debug_assertions":true,"overflow_checks":true,"debuginfo":0,"test":false},
            "features":[],"filenames":["/src/target/debug/p.rlib"],"executable":null,"fresh":fresh});
        let raw = format!(
            "{artifact}\n{}\n",
            json!({"reason":"build-finished","success":true})
        );
        fs::write(root.join(format!("{label}.stdout")), &raw)?;
        let receipt =
            json!({"label":label,"context":plan_pin,"before":source,"after":source,"argv":argv,
            "status":0,"guard":null,"wall":0.5,"stdout_sha256":digest(raw.as_bytes())})
            .to_string();
        fs::write(root.join(format!("{label}.json")), &receipt)?;
        let mut sel = source.clone();
        sel.as_object_mut().ok_or("bad fixture")?.remove("paths");
        sel["label"] = json!(label);
        sel["receipt_sha256"] = json!(digest(receipt.as_bytes()));
        selections.push(sel);
    }
    let req = json!({"schema":1,"plan_sha256":plan_pin,"left":selections[0],"right":selections[1]});
    let check = |request: &Value| -> Result<Value, String> {
        compare(
            root,
            serde_json::from_value(request.clone()).map_err(|e| e.to_string())?,
        )
    };
    let result = check(&req)?;
    assert_eq!(
        result["left"]["rebuilt"]
            .as_array()
            .ok_or("missing rebuilt set")?
            .len(),
        1
    );
    assert_eq!(result["right"]["fresh"], 1);
    assert!(result["right"]["timings_html_sha256"].is_null());
    let mut foreign = req.clone();
    foreign["right"]["head"] = json!("c".repeat(40));
    assert!(matches!(check(&foreign), Err(e) if e=="changed or unexpected source"));
    let path = root.join("warm.stdout");
    let good = fs::read(&path)?;
    fs::write(&path, fs::read(root.join("cold.stdout"))?)?;
    assert!(matches!(check(&req), Err(e) if e.contains("digest mismatch")));
    fs::write(&path, good)?;
    let receipt_path = root.join("warm.json");
    let mut receipt: Value = serde_json::from_slice(&fs::read(&receipt_path)?)?;
    receipt["status"] = json!(23); // A program may fail after Cargo emits a successful build terminal.
    let bytes = serde_json::to_vec(&receipt)?;
    fs::write(receipt_path, &bytes)?;
    let mut failed = req;
    failed["right"]["receipt_sha256"] = json!(digest(&bytes));
    assert!(matches!(check(&failed), Err(e) if e=="failed, stale or different invocation"));
    Ok(())
}
