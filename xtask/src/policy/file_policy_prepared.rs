//! Native policy uses Cargo's own package selection, with dirty compilation
//! disabled. Validate the compiler stream from that same listing, including
//! all recursively selected dependencies, against the pinned workspace build.
use super::*;

const ROOT: &str = "target/nextest/ci/prepared";
const WORKSPACE_ARGS: [&str; 7] = [
    "--color=auto",
    "test",
    "--no-run",
    "--message-format",
    "json-render-diagnostics",
    "--workspace",
    "--locked",
];
const UNIT_KEYS: [&str; 5] = ["package_id", "target", "profile", "features", "executable"];

type Target = (String, String);

pub(super) fn ripr_target(argv: &[String]) -> Option<Target> {
    let (prefix, tail) = argv.split_last_chunk::<4>()?;
    if tail != &["--", "--list", "--format", "terse"]
        || !prefix.starts_with(&["test".into(), "-p".into(), "ripr".into()])
    {
        return None;
    }
    let mut target = None;
    let mut filter = None;
    let mut words = prefix[3..].iter().map(String::as_str);
    while let Some(word) = words.next() {
        match word {
            "--lib" if target.is_none() => target = Some(("lib".to_string(), "ripr".to_string())),
            "--test" if target.is_none() => {
                let name = words.next()?;
                if name.is_empty() || name.starts_with('-') {
                    return None;
                }
                target = Some(("test".to_string(), name.to_string()));
            }
            "--offline" | "--locked" => (),
            s if !s.starts_with('-') && filter.is_none() => filter = Some(s),
            _ => return None,
        }
    }
    target
}

pub(super) fn is_probe(args: &[String]) -> bool {
    if args == ["-vV"] {
        return true;
    }
    let Some((head, flags)) = args.split_first_chunk::<3>() else {
        return false;
    };
    if head != &["-", "--crate-name", "___"] {
        return false;
    }
    let mut words = flags.iter().map(String::as_str);
    let mut queried = false;
    while let Some(flag) = words.next() {
        match flag {
            "--print=file-names"
            | "--print=sysroot"
            | "--print=split-debuginfo"
            | "--print=crate-name"
            | "--print=cfg" => queried = true,
            "--crate-type"
                if matches!(
                    words.next(),
                    Some("bin" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro")
                ) => {}
            "-Wwarnings" => (),
            _ => return false,
        }
    }
    queried
}

pub(crate) fn native_compiler_probe(argv: &[String]) -> Result<(), String> {
    let (compiler, args) = argv.split_first().ok_or("missing Cargo compiler")?;
    if !is_probe(args)
        || Path::new(compiler).file_name() != Some(std::ffi::OsStr::new("rustc"))
        || *compiler != required("RIPR_NATIVE_COMPILER_PROBE")?
    {
        return Err(format!(
            "native policy refuses dirty compilation or unsupported probe: {argv:?}"
        ));
    }
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let stdout = bounded_probe(compiler, &args, PROBE_TIMEOUT)?;
    std::io::stdout()
        .write_all(&stdout)
        .map_err(|e| e.to_string())
}

type Units = BTreeMap<String, Vec<Value>>;

fn compiler_units(units: &Value) -> Result<Units, String> {
    let mut by_package = Units::new();
    for unit in units
        .as_array()
        .ok_or("missing workspace compiler artifacts")?
    {
        let package = unit["package_id"].as_str().ok_or("missing Cargo package")?;
        if !unit["target"].is_object()
            || !unit["profile"]["test"].is_boolean()
            || !unit["features"].is_array()
            || !unit["fresh"].is_boolean()
            || !unit
                .get("executable")
                .is_some_and(|e| e.is_null() || e.is_string())
        {
            return Err(format!("invalid prepared Cargo unit: {package}"));
        }
        by_package
            .entry(package.to_owned())
            .or_default()
            .push(unit.clone());
    }
    Ok(by_package)
}

fn artifact_digest(path: &str) -> Result<String, String> {
    let path = Path::new(path);
    validate_components(path, true)?;
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let size = std::io::copy(&mut file, &mut digest).map_err(|e| e.to_string())?;
    if size == 0 {
        return Err(format!("empty native executable {}", path.display()));
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn checked_json(path: &str, expected: &Value) -> Result<Value, String> {
    let bytes = read_input(Path::new(path))?;
    if *expected != hash(&bytes) {
        return Err(format!("prepared native product changed: {path}"));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("{path}: {e}"))
}

fn verify_manifest(manifest: &Value, before: &Snapshot, workspace: &str) -> Result<(), String> {
    let subject = &manifest["subject"];
    let proof = &manifest["workspace_preparation"];
    let narrowed = manifest["ripr_library_cfgs"].as_array().is_none_or(|cfgs| {
        cfgs.iter().any(|cfg| {
            cfg.as_str()
                .is_none_or(|s| s.is_empty() || s.starts_with("ripr_lib_test"))
        })
    });
    if narrowed
        || [
            "repository",
            "checkout",
            "tree",
            "run",
            "attempt",
            "plan_digest",
        ]
        .iter()
        .any(|k| subject[k] != before.summary[k])
        || subject["workspace"] != workspace
        || subject["event"] != before.event
        || subject["cargo"] != before.cargo
        || subject["rustc"] != before.rustc
        || subject["build_settings"]["RIPR_LIB_TEST_AREAS"] != ""
        || subject["build_settings"]["RIPR_PACKED_CRATE_ROOT"] != format!("{workspace}/crates/ripr")
        || subject["build_settings"]
            .get("RIPR_PACKED_TESTS_ROOT")
            .is_some_and(|root| {
                root != "" && root != &subject["build_settings"]["RIPR_PACKED_CRATE_ROOT"]
            })
        || manifest["files"]["Cargo.lock"]["sha256"] != before.summary["lock_sha256"]
        || proof["schema"] != "ripr-workspace-preparation-v1"
        || proof["cargo_exit"] != 0
        || proof["nextest_exit"] != 0
        || proof["cargo_argv"] != json!(WORKSPACE_ARGS)
        || proof["compiler_artifacts_sha256"] != manifest["compiler_artifacts_sha256"]
        || proof["binaries_sha256"] != manifest["files"][format!("{ROOT}/binaries.json")]["sha256"]
    {
        return Err("foreign, incomplete or partial native preparation".into());
    }
    Ok(())
}

#[derive(Debug, Serialize)]
struct Product {
    package: String,
    executable: String,
    sha256: String,
    build_script_out_dir: String,
    library_cfgs: Value,
}

impl Product {
    fn verify(&self) -> Result<(), String> {
        if artifact_digest(&self.executable)? != self.sha256 {
            return Err(format!("native executable changed: {}", self.executable));
        }
        Ok(())
    }
}

fn checked_product(
    target: &Target,
    package: &str,
    units: &Units,
    workspace: &str,
    manifest: &Value,
    bins: &Value,
) -> Result<Product, String> {
    let matches = units
        .get(package)
        .ok_or("missing prepared RIPR package")?
        .iter()
        .filter(|row| {
            row["profile"]["test"] == true
                && row["target"]["kind"] == json!([target.0])
                && row["target"]["name"] == target.1
        })
        .collect::<Vec<_>>();
    let [unit] = matches.as_slice() else {
        return Err(format!(
            "missing or ambiguous native preparation for {target:?}"
        ));
    };
    let executable = unit["executable"]
        .as_str()
        .ok_or("native compiler unit lacks an executable")?;
    let file = &manifest["files"][executable];
    let listed = bins["rust-binaries"]
        .as_object()
        .ok_or("missing prepared test inventory")?
        .values()
        .filter(|row| row["package-id"] == package && row["binary-path"] == executable)
        .count();
    let sha256 = file["sha256"]
        .as_str()
        .ok_or("missing native executable digest")?;
    let build = &bins["rust-build-meta"];
    let output = build["build-script-out-dirs"][package]
        .as_str()
        .ok_or("missing prepared RIPR build script directory")?;
    if build["build-directory"] != format!("{workspace}/target")
        || !output.starts_with("debug/")
        || output
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return Err("foreign RIPR build script directory".into());
    }
    if listed != 1
        || !hex(sha256, 64)
        || file["resolved"] != executable
        || !Path::new(executable).starts_with(Path::new(workspace).join("target/debug"))
    {
        return Err(format!("unbound prepared target {target:?}"));
    }
    Ok(Product {
        package: package.to_string(),
        executable: executable.to_string(),
        sha256: sha256.to_string(),
        build_script_out_dir: format!("{workspace}/target/{output}"),
        library_cfgs: manifest["ripr_library_cfgs"].clone(),
    })
}

pub(super) struct Prepared {
    units: Units,
    products: BTreeMap<Target, Product>,
    wrapper: String,
    compiler: String,
}

impl Prepared {
    pub(super) fn load(
        before: &Snapshot,
        selectors: &[FilePolicyTestCommand],
        deadline: &NativeDeadline,
    ) -> Result<Self, String> {
        let manifest = checked_json(
            &format!("{ROOT}/producer.json"),
            &before.summary["producer"],
        )?;
        let workspace = std::env::current_dir().map_err(|e| e.to_string())?;
        let workspace = workspace.to_str().ok_or("non-UTF-8 workspace")?;
        verify_manifest(&manifest, before, workspace)?;
        let wrapper = format!("{workspace}/target/debug/xtask");
        if std::env::current_exe().map_err(|e| e.to_string())? != Path::new(&wrapper)
            || artifact_digest(&wrapper)? != manifest["files"][&wrapper]["sha256"]
            || [
                "RUSTC_WRAPPER",
                "RUSTC_WORKSPACE_WRAPPER",
                "CARGO_BUILD_RUSTC_WRAPPER",
                "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
            ]
            .iter()
            .any(|k| std::env::var_os(k).is_some())
        {
            return Err(
                "native policy requires the prepared xtask and an unwrapped toolchain".into(),
            );
        }
        let compiler = deadline
            .probe("rustup", &["which", "rustc"])?
            .trim()
            .to_string();
        let read = |name: &str| {
            let path = format!("{ROOT}/{name}.json");
            checked_json(&path, &manifest["files"][&path]["sha256"])
        };
        let graph = read("cargo")?;
        let bins = read("binaries")?;
        let units = compiler_units(&checked_json(
            &format!("{ROOT}/compiler-artifacts.json"),
            &manifest["compiler_artifacts_sha256"],
        )?)?;
        let packages = graph["packages"]
            .as_array()
            .ok_or("missing prepared Cargo graph")?
            .iter()
            .filter(|p| {
                p["name"] == "ripr"
                    && p["manifest_path"] == format!("{workspace}/crates/ripr/Cargo.toml")
            })
            .filter_map(|p| p["id"].as_str())
            .collect::<Vec<_>>();
        let [package] = packages.as_slice() else {
            return Err("missing or ambiguous prepared RIPR package".into());
        };
        if graph["workspace_root"] != workspace
            || graph["target_directory"] != format!("{workspace}/target")
            || bins["rust-build-meta"]["target-directory"] != graph["target_directory"]
        {
            return Err("foreign prepared build root".into());
        }
        let mut products = BTreeMap::new();
        for selector in selectors {
            let target = ripr_target(&covered_by_listing_args(LEDGER, selector)?)
                .ok_or("unsupported native selector")?;
            if let std::collections::btree_map::Entry::Vacant(slot) = products.entry(target) {
                let product =
                    checked_product(slot.key(), package, &units, workspace, &manifest, &bins)?;
                product.verify()?;
                slot.insert(product);
            }
        }
        Ok(Self {
            units,
            products,
            wrapper,
            compiler,
        })
    }

    pub(super) fn inventory(&self) -> Value {
        Value::Array(self.products.iter().map(|((kind,target),product)|json!({"kind":kind,"target":target,"product":product})).collect())
    }

    pub(super) fn list(
        &self,
        argv: &[String],
        deadline: &NativeDeadline,
    ) -> Result<(bool, String, String), String> {
        let target = ripr_target(argv).ok_or("unsupported packed listing")?;
        let expected = self
            .products
            .get(&target)
            .ok_or("unprepared native listing")?;
        let mut args = argv.to_owned();
        args.insert(1, "--message-format=json".into());
        let spawn = CoveredBySpawn {
            args,
            timeout: TEST_COVERED_BY_LIST_TIMEOUT,
            description: "prepared native policy listing",
        };
        let envs = [
            ("RUSTC_WRAPPER", self.wrapper.as_str()),
            ("RIPR_NATIVE_COMPILER_PROBE", self.compiler.as_str()),
            ("RIPR_LIB_TEST_AREAS", ""),
        ];
        let output = capture_past_lock_wait(&spawn, &mut |attempt| {
            deadline.capture(attempt.timeout, |timeout| {
                announce_cargo_child(
                    &super::super::cargo_child_label(attempt.description, &attempt.args),
                    || {
                        crate::run::capture_output_with_timeout_typed(
                            "cargo",
                            &attempt.args,
                            &envs,
                            timeout,
                            attempt.description,
                        )
                        .map_err(crate::run::TimedCaptureError::into_message)
                    },
                )
            })
        })?;
        let (ok, stdout, stderr) = enumeration_result(output, spawn.timeout);
        if !ok {
            return Ok((false, String::new(), stderr));
        }
        let listing = validated_listing(&stdout, &self.units, expected)?;
        expected.verify()?;
        Ok((true, listing, stderr))
    }
}

fn validated_listing(text: &str, units: &Units, expected: &Product) -> Result<String, String> {
    let mut finished = false;
    let mut selected = false;
    let mut script = false;
    let mut listing = String::new();
    for line in text.lines() {
        if finished {
            if !line.is_empty() && !line.ends_with(": test") && !line.ends_with(": benchmark") {
                return Err("unexpected output after native Cargo preparation".into());
            }
            listing.push_str(line);
            listing.push('\n');
            continue;
        }
        let row: Value =
            serde_json::from_str(line).map_err(|e| format!("invalid native Cargo message: {e}"))?;
        match row["reason"].as_str() {
            Some("compiler-artifact") => {
                let package = row["package_id"].as_str().ok_or("missing native package")?;
                if row["fresh"] != true
                    || !units.get(package).is_some_and(|options| {
                        options
                            .iter()
                            .any(|unit| UNIT_KEYS.iter().all(|k| row.get(k) == unit.get(k)))
                    })
                {
                    return Err(format!(
                        "native Cargo context differs from workspace preparation: {package}"
                    ));
                }
                if row["profile"]["test"] == true && !row["executable"].is_null() {
                    if selected
                        || package != expected.package
                        || row["executable"] != expected.executable
                    {
                        return Err("unexpected or repeated native test executable".into());
                    }
                    selected = true;
                }
            }
            Some("build-script-executed") if row["package_id"] == expected.package => {
                if script
                    || row["out_dir"] != expected.build_script_out_dir
                    || row["cfgs"] != expected.library_cfgs
                {
                    return Err("native RIPR build script differs from the sealed inventory".into());
                }
                script = true;
            }
            Some("build-script-executed" | "compiler-message") => (),
            Some("build-finished") if row["success"] == true && selected && script => {
                finished = true
            }
            _ => return Err("incomplete or failed native Cargo listing".into()),
        }
    }
    if !finished || !listing.lines().any(|s| s.ends_with(": test")) {
        return Err("missing or empty prepared native inventory".into());
    }
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit() -> Value {
        json!({"reason":"compiler-artifact","package_id":"ripr","target":{"kind":["test"],"name":"case"},
            "profile":{"test":true,"opt_level":"0"},"features":["default"],"fresh":true,
            "executable":"/ws/target/debug/deps/case-123"})
    }
    #[test]
    fn listing_must_be_fresh_and_match_every_recursive_compiler_unit() -> Result<(), String> {
        let test = unit();
        let dependency = json!({"reason":"compiler-artifact","package_id":"shared","target":{"kind":["lib"],"name":"shared"},
            "profile":{"test":false},"features":["client"],"fresh":true,"executable":null});
        let units = compiler_units(&json!([dependency, test]))?;
        let expected = Product {
            package: "ripr".into(),
            executable: test["executable"].as_str().ok_or("executable")?.into(),
            sha256: "a".repeat(64),
            build_script_out_dir: "/ws/target/debug/build/ripr/out".into(),
            library_cfgs: json!([]),
        };
        let script = json!({"reason":"build-script-executed","package_id":"ripr","cfgs":[],"out_dir":expected.build_script_out_dir});
        let finish = json!({"reason":"build-finished","success":true});
        let parse = |a: &Value, b: &Value| {
            validated_listing(
                &format!("{a}\n{script}\n{b}\n{finish}\ncase: test\n"),
                &units,
                &expected,
            )
        };
        assert_eq!(parse(&dependency, &test)?, "case: test\n");
        for (key, bad) in [
            ("fresh", json!(false)),
            ("features", json!(["other"])),
            ("package_id", json!("foreign")),
            ("target", json!({"kind":["lib"],"name":"case"})),
            ("executable", json!("different")),
            ("profile", json!({"test":true,"opt_level":"3"})),
        ] {
            let mut altered = test.clone();
            altered[key] = bad.clone();
            assert!(parse(&dependency, &altered).is_err(), "{key}");
            let mut changed = dependency.clone();
            changed[key] = bad;
            assert!(parse(&changed, &test).is_err(), "dependency {key}");
        }
        let mut narrowed = script.clone();
        narrowed["cfgs"] = json!(["ripr_lib_tests"]);
        for invalid in [
            format!("{test}\n{finish}\ncase: test"),
            format!("{narrowed}\n{test}\n{finish}\ncase: test"),
            format!("{script}\n{script}\n{test}\n{finish}\ncase: test"),
            format!("{script}\n{test}\n{test}\n{finish}\ncase: test"),
            format!("{script}\n{dependency}\n{finish}\ncase: test"),
            format!("{script}\n{test}\ncase: test"),
            format!("{script}\n{test}\n{finish}\n"),
            format!("{script}\n{test}\n{finish}\ncase: test\n{test}"),
        ] {
            assert!(
                validated_listing(&invalid, &units, &expected).is_err(),
                "{invalid}"
            );
        }
        Ok(())
    }

    #[test]
    fn inventory_rejects_foreign_or_ambiguous_prepared_executables() -> Result<(), String> {
        let selected = unit();
        let path = selected["executable"].as_str().ok_or("path")?;
        let target = ("test".into(), "case".into());
        let units = compiler_units(&json!([selected]))?;
        let mut manifest = json!({"files":{path:{"resolved":path,"sha256":"a".repeat(64)}}});
        let mut bins = json!({"rust-binaries":{"case":{"package-id":"ripr","binary-path":path}},
            "rust-build-meta":{"build-directory":"/ws/target","build-script-out-dirs":{"ripr":"debug/build/ripr/out"}}});
        checked_product(&target, "ripr", &units, "/ws", &manifest, &bins)?;
        let duplicates = compiler_units(&json!([selected, selected]))?;
        checked_product(&target, "ripr", &duplicates, "/ws", &manifest, &bins)
            .err()
            .ok_or("duplicate compiler units accepted")?;
        checked_product(&target, "ripr", &units, "/other", &manifest, &bins)
            .err()
            .ok_or("foreign workspace accepted")?;
        manifest["files"][path]["resolved"] = json!("/ws/another");
        checked_product(&target, "ripr", &units, "/ws", &manifest, &bins)
            .err()
            .ok_or("redirected executable accepted")?;
        manifest["files"][path]["resolved"] = json!(path);
        bins["rust-binaries"]["case"]["package-id"] = json!("other");
        checked_product(&target, "ripr", &units, "/ws", &manifest, &bins)
            .err()
            .ok_or("foreign package accepted")?;
        Ok(())
    }

    #[test]
    fn producer_and_plan_bindings_include_attempt_and_full_library_context() -> Result<(), String> {
        let summary = json!({"repository":"org/repo","checkout":"a".repeat(40),"tree":"b".repeat(40),"plan_digest":"d".repeat(64),
            "run":"45","attempt":"3","lock_sha256":"c".repeat(64)});
        let before = Snapshot {
            summary: summary.clone(),
            event: "merge_group".into(),
            cargo: "cargo 1.100".into(),
            rustc: "rustc 1.100".into(),
        };
        let mut subject = summary;
        subject["event"] = json!(before.event);
        subject["cargo"] = json!(before.cargo);
        subject["rustc"] = json!(before.rustc);
        subject["workspace"] = json!("/ws");
        subject["build_settings"] =
            json!({"RIPR_LIB_TEST_AREAS":"","RIPR_PACKED_CRATE_ROOT":"/ws/crates/ripr"});
        let manifest = json!({
            "subject":subject,"ripr_library_cfgs":[],"compiler_artifacts_sha256":"c".repeat(64),
            "workspace_preparation":{"schema":"ripr-workspace-preparation-v1","cargo_argv":WORKSPACE_ARGS,"cargo_exit":0,"nextest_exit":0,
                "binaries_sha256":"b".repeat(64),"compiler_artifacts_sha256":"c".repeat(64)},
            "files":{"Cargo.lock":{"sha256":subject["lock_sha256"]},format!("{ROOT}/binaries.json"):{"sha256":"b".repeat(64)}}
        });
        verify_manifest(&manifest, &before, "/ws")?;
        for root in ["", "/ws/crates/ripr", "/foreign"] {
            let mut changed = manifest.clone();
            changed["subject"]["build_settings"]["RIPR_PACKED_TESTS_ROOT"] = json!(root);
            assert_eq!(
                verify_manifest(&changed, &before, "/ws").is_ok(),
                root != "/foreign"
            );
        }
        for pointer in [
            "/subject/checkout",
            "/subject/repository",
            "/subject/tree",
            "/subject/attempt",
            "/subject/run",
            "/subject/plan_digest",
            "/subject/cargo",
            "/subject/rustc",
            "/subject/event",
            "/subject/workspace",
            "/subject/build_settings/RIPR_PACKED_CRATE_ROOT",
            "/subject/build_settings/RIPR_LIB_TEST_AREAS",
            "/files/Cargo.lock/sha256",
            "/workspace_preparation/cargo_exit",
            "/workspace_preparation/nextest_exit",
            "/workspace_preparation/cargo_argv",
            "/workspace_preparation/binaries_sha256",
            "/compiler_artifacts_sha256",
        ] {
            let mut altered = manifest.clone();
            *altered.pointer_mut(pointer).ok_or(pointer.to_string())? = json!("wrong");
            assert!(
                verify_manifest(&altered, &before, "/ws").is_err(),
                "{pointer}"
            );
        }
        for narrowed in [
            json!(["ripr_lib_tests"]),
            json!(["ripr_lib_test_skip=\"analysis\""]),
            Value::Null,
        ] {
            let mut altered = manifest.clone();
            altered["ripr_library_cfgs"] = narrowed;
            verify_manifest(&altered, &before, "/ws")
                .err()
                .ok_or("narrowed library preparation accepted")?;
        }
        Ok(())
    }
}
