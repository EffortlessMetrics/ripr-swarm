use super::{declared_directory, is_declared_benchmark};
use std::path::Path;

fn declared(configuration: &str) -> Option<String> {
    declared_directory(configuration)
        .map(|directory| directory.to_string_lossy().replace('\\', "/"))
}

#[test]
fn the_configuration_names_the_directory_or_leaves_the_default() {
    for (configuration, expected) in [
        ("{\"version\": 1}", Some("benchmarks")),
        ("{\"benchmark_dir\": \"perf/suite\"}", Some("perf/suite")),
        ("{\"benchmark_dir\": \"./perf\"}", Some("perf")),
        (
            "{\n    // \"benchmark_dir\": \"old\",\n    \"version\": 1\n}",
            Some("benchmarks"),
        ),
        ("{\"benchmark_dir\": \".\"}", None),
        ("{\"benchmark_dir\": \"\"}", None),
        ("{\"benchmark_dir\": \"../src\"}", None),
        ("{\"benchmark_dir\": 3}", None),
        ("{\"version\": 1", None),
        ("[]", None),
    ] {
        assert_eq!(
            declared(configuration).as_deref(),
            expected,
            "{configuration}"
        );
    }
}

#[test]
fn only_files_below_a_declared_directory_are_benchmarks() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-asv-{}", crate::testing::unique_temp_suffix()));
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&root))
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| error.to_string())
    };
    write("asv_bench/asv.conf.json", "{\"version\": 1}")?;
    let is_benchmark = |path: &str| is_declared_benchmark(&root, Path::new(path));
    let read = (
        is_benchmark("asv_bench/benchmarks/interp.py"),
        is_benchmark("asv_bench/benchmarks/io/read.py"),
        is_benchmark("asv_bench/setup.py"),
        is_benchmark("benchmarks/run.py"),
        is_benchmark("src/benchmarks/score.py"),
    );
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(read, (true, true, false, false, false));
    Ok(())
}
