#!/usr/bin/env bash
set -euo pipefail
workspace_identity() {
  # Conditional callers suppress errexit inside this function.
  git rev-parse HEAD || return
  git status --porcelain=v1 --untracked-files=all || return
  git for-each-ref --format='%(refname):%(objectname)' || return
  git config --local --list || return
  git hash-object Cargo.lock .config/nextest.toml .github/workflows/rust-gates.yml .github/workflows/rust-test-shards.yml || return
}
if [[ "${1:-}" == prepare ]]; then
  checkout_status="$(git status --porcelain=v1 --untracked-files=all)"
  [[ -z "$checkout_status" ]] || { echo "::error::dirty packed checkout"; exit 1; }
  evidence="$(mktemp -d "$RUNNER_TEMP/ripr-packed-shards.XXXXXX")"
  workspace_identity > "$evidence/baseline"
  echo "path=$evidence" >> "$GITHUB_OUTPUT"
  exit 0
fi
partition="${1:?missing partition}"
[[ "$partition" = 1 || "$partition" = 2 ]] || exit 1
evidence="${PACKED_EVIDENCE:?missing prepared evidence}"
reports=(
  target/ripr/reports/discarded-matcher-cli-5713
  "target/nextest/ci/python-symlink-source-admission-cli-${GITHUB_RUN_ID}-${GITHUB_RUN_ATTEMPT}.txt"
  target/ripr/reports/repair-card-usability.json
  target/ripr/reports/repair-card-usability.md
  target/ripr/reports/blind-journey-execute.json
  target/ripr/reports/blind-journey-execute.md
)
finish=0
workspace_identity | cmp -s "$evidence/baseline" - || {
  echo "::error::Workspace identity changed before partition $partition"
  exit 1
}
stage="$evidence/shard-$partition"
mkdir -p "$stage/nextest/ci" target/nextest/ci
rm -rf -- target/nextest/ci/discovery
rm -f target/nextest/ci/{junit.xml,run-context.txt,shard-*.status,list-*.txt,native-argv-*.bin}
export RIPR_PACKED_LIST_CONFIG="$RUNNER_TEMP/ripr-packed-list-config.toml"
cp -- "$RIPR_PACKED_LIST_CONFIG" target/nextest/ci/nextest-list-tool-config.toml
if [ "$partition" = 1 ]; then
  mkdir -p "$stage/nextest/ci/producer"
  cp -- target/nextest/ci/prepared/{producer,compiler-artifacts,binaries}.json "$stage/nextest/ci/producer/"
fi
partition_temp="$(mktemp -d "$RUNNER_TEMP/ripr-partition-$partition.XXXXXX")"
# Only this invocation owns the directory returned by mktemp. Evidence is staged separately.
cleanup_partition_temp() {
  local status=$?
  if ! rm -rf -- "$partition_temp"; then
    echo "::error::Could not remove temporary directory for partition $partition" >&2
    if [[ "$status" == 0 ]]; then status=1; fi
  fi
  exit "$status"
}
trap cleanup_partition_temp EXIT
partition_config="target/nextest/ci/packed-partition-$partition.toml"
python3 - "$partition_temp" > "$partition_config" <<'PYCONF'
import json
import sys
print("[env]")
for key in ("TMPDIR", "TMP", "TEMP"):
  print(f"{key} = {{value = {json.dumps(sys.argv[1])}, relative = false, force = true}}")
PYCONF
for report in "${reports[@]}"; do
  if [ -e "$report" ] || [ -L "$report" ]; then
    echo "::error::Stale shard report before partition $partition: $report"
    exit 1
  fi
done
(
  set -euo pipefail
  export RIPR_PACKED_PARTITION_TMP="$partition_temp"
  checkout_sha="$(git rev-parse HEAD)"
  {
    printf 'repository=%s\ncheckout_sha=%s\nrun_id=%s\nrun_attempt=%s\n' "$GITHUB_REPOSITORY" "$checkout_sha" "$GITHUB_RUN_ID" "$GITHUB_RUN_ATTEMPT"
    printf 'profile=ci\nshard=%s/2\nproducer_sha256=%s\n' "$partition" "${PACKED_PRODUCER:?}"
    printf 'command=cargo nextest run --workspace --profile ci --partition hash:%s/2\n' "$partition"
    printf 'command_semantics=normalized-test-selection\nnative_list_supervision=native-list-v1\n'
    cargo-nextest nextest --version
    rustc --version
    cargo --version
    printf 'input_blobs (Cargo.lock, nextest.toml, rust-gates.yml, rust-test-shards.yml):\n'
    git hash-object Cargo.lock .config/nextest.toml .github/workflows/rust-gates.yml .github/workflows/rust-test-shards.yml
  } > target/nextest/ci/run-context.txt
  # The partition lists let `verify` prove the shards are a disjoint cover.
  # Listing reuses the build step's binaries; shard 1 also lists the whole
  # workspace. The lists are taken before the run, from the same binaries
  # the run executes: taken after it, shard 4 spent 4.3 to 6.1 minutes here
  # on every run (4 to 16 seconds on the other shards), with the cause
  # hidden by the discarded stderr (#12915).
  python3 tools/ci/packed-nextest.py read "$partition" list | sort > target/nextest/ci/list-${partition}.txt
  if [ "$partition" = 1 ]; then
    python3 tools/ci/packed-nextest.py read "$partition" all | sort > target/nextest/ci/list-all.txt
  fi
  set +e
  export RIPR_PACKED_TEST_PARTITION="$partition"
  python3 tools/ci/packed-nextest.py read "$partition" run
  test_exit=$?
  set -e
  printf 'nextest_exit=%s\n' "$test_exit" >> target/nextest/ci/run-context.txt
  printf '%s\n' "$test_exit" > target/nextest/ci/shard-${partition}.status
  if [ "$test_exit" -eq 0 ] && ! grep -Eq '<testsuites [^>]*tests="[1-9][0-9]*"' target/nextest/ci/junit.xml; then
    echo "::error::nextest shard ${partition} succeeded without a fresh JUnit report naming at least one test"
    exit 1
  fi
  exit "$test_exit"
) &
pid=$!
if wait "$pid"; then
  :
else
  finish=1
fi
for file in target/nextest/ci/{junit.xml,run-context.txt,shard-*.status,list-*.txt,native-argv-*.bin,nextest-list-tool-config.toml}; do
  if [ -f "$file" ]; then cp -- "$file" "$stage/nextest/ci/"; fi
done
if [ -d target/nextest/ci/discovery ]; then
  cp -R -- target/nextest/ci/discovery "$stage/nextest/ci/"
fi
if [ -d target/nextest/ci/build-metrics ]; then
  cp -R -- target/nextest/ci/build-metrics "$stage/nextest/ci/"
fi
for report in "${reports[@]}"; do
  if [ -e "$report" ]; then
    mkdir -p -- "$stage/$(dirname "${report#target/}")"
    mv -- "$report" "$stage/${report#target/}"
  fi
done
workspace_identity | cmp -s "$evidence/baseline" - || {
  echo "::error::Workspace identity changed during partition $partition"
  exit 1
}
exit "$finish"
