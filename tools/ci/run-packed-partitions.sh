#!/usr/bin/env bash
set -euo pipefail
# Mount private copies at Cargo's original absolute paths. Only receipts cross back.
if [[ "${1:-}" == parallel || "${1:-}" == probe ]]; then
  [[ $PWD == "$GITHUB_WORKSPACE" && $PWD != / && -d target && ! -L target && $EUID != 0 ]]
  [[ $(realpath "$PWD") == "$PWD" && -O "$PWD" ]]
  [[ $(realpath "$RUNNER_TEMP") == "$RUNNER_TEMP" && "$PWD$RUNNER_TEMP" != *[:,\\]* && "$RUNNER_TEMP" != "$PWD"/* ]]
  scratch=$(mktemp -d "$RUNNER_TEMP/ripr-readers.XXXXXX")
  hosted=
  declare -A live=() stop=()
  cleanup() {
    local pid status=$?
    trap - EXIT INT TERM
    # A sudo/unshare parent may block or retain TERM. Notify the unprivileged
    # namespace init directly. Keep our own read end so a quit cannot block.
    for pid in "${!live[@]}"; do
      printf 'stop\n' >&"${stop[$pid]}" || true
      kill -TERM "$pid" 2>/dev/null || true
    done
    for pid in "${!live[@]}"; do wait "$pid" 2>/dev/null || true; done
    if [[ "$hosted" =~ ^/tmp/ripr-overlay\.[a-zA-Z0-9]{12}$ ]]; then
      # Only a fresh root-owned mktemp directory in the sticky system /tmp.
      "${admin[@]}" /usr/bin/rm -rf --one-file-system -- "$hosted" || status=1
    else
      # In a local user namespace OverlayFS can leave a mode-000 work directory.
      for work in "$scratch"/{1,2}/work/work; do
        if [[ -d "$work" && $(realpath "$work") == "$work" ]]; then
          chmod u+rwx -- "$work" || status=1
        fi
      done
    fi
    rm -rf -- "$scratch" || status=1
    exit "$status"
  }
  trap cleanup EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM

  # Hosted Ubuntu restricts user namespaces. Use sudo only for setup, then
  # drop uid, groups and capabilities. The PID namespace reaps detached tests.
  launch=(/usr/bin/unshare --map-current-user --keep-caps)
  groups=--keep-groups
  if [[ "${GITHUB_ACTIONS:-}" == true ]]; then
    admin=(/usr/bin/sudo -n /usr/bin/env -i PATH=/usr/bin:/bin)
    hosted=$("${admin[@]}" /usr/bin/mktemp -d /tmp/ripr-overlay.XXXXXXXXXXXX)
    [[ "$hosted" =~ ^/tmp/ripr-overlay\.[a-zA-Z0-9]{12}$ ]]
    launch=("${admin[@]}" /usr/bin/unshare)
    groups=--clear-groups
  fi
  unset GH_TOKEN GITHUB_TOKEN ACTIONS_RUNTIME_TOKEN ACTIONS_ID_TOKEN_REQUEST_TOKEN
  export NEXTEST_TEST_THREADS=3
  export RIPR_READER_SCRATCH="$scratch"
  (umask 077; env -0 > "$scratch/environment")
  for partition in 1 2; do
    reader="${hosted:-$scratch}/$partition"
    mkfifo "$scratch/$partition.stop"
    exec {control}<>"$scratch/$partition.stop"
    "${launch[@]}" --mount --propagation private --pid --fork --kill-child --mount-proc \
      /bin/bash --noprofile --norc -euc '
        cd /
        /usr/bin/mkdir "$2" "$2/upper" "$2/work"
        if (( EUID == 0 )); then /usr/bin/chown "$3:$4" "$2/upper"; fi
        /usr/bin/mount -i -t overlay overlay -o "lowerdir=$1,upperdir=$2/upper,workdir=$2/work,userxattr" "$1"
        cd "$1"
        exec /usr/bin/setpriv --reuid "$3" --regid "$4" "$5" --no-new-privs \
          --bounding-set=-all --inh-caps=-all --ambient-caps=-all \
          /usr/bin/env -i /usr/bin/setsid /bin/bash tools/ci/run-packed-partitions.sh enter "$6" "$7"
      ' reader "$PWD" "$reader" "$EUID" "$(id -g)" "$groups" "$partition" "$1" < "$scratch/environment" &
    stop[$!]=$control
    live[$!]=$partition
  done
  failed=0
  while (( ${#live[@]} )); do
    status=0
    pids=("${!live[@]}")
    for pid in "${pids[@]}"; do
      if ! kill -0 "$pid" 2>/dev/null; then pids=("$pid"); break; fi
    done
    wait -n -p child "${pids[@]}" || status=$?
    # Bash can forget a completed job for wait -n while retaining its PID status.
    if [[ ! -v child ]]; then
      (( status == 127 )) || exit 1
      child=${pids[0]}
      status=0
      wait "$child" || status=$?
    fi
    printf 'native partition %s exited %s\n' "${live[$child]}" "$status"
    unset 'live[$child]'
    if (( status )); then
      failed=$status
      if [[ "$GITHUB_EVENT_NAME" == merge_group ]]; then exit "$status"; fi
    fi
  done
  if [[ $1 == probe ]]; then
    for n in 1 2; do [[ ! -e "$PWD/target/${scratch##*/}-$n" ]]; done
  fi
  exit "$failed"
fi
if [[ "${1:-}" == enter ]]; then
  [[ $EUID != 0 ]]
  while IFS= read -r -d '' pair; do export "$pair"; done
  shift
  # Linux terminates all remaining processes in a PID namespace on its
  # init's exit, including tests that created their own process group.
  [[ $$ == 1 ]]
  # An inherited host session appears as SID 0 here. Child cleanup needs a visible session.
  /usr/bin/python3 -I -c 'import os, sys; sys.exit(os.getsid(0) != 1 or os.getpgrp() != 1)'
  (IFS= read -r _ < "$RIPR_READER_SCRATCH/$1.stop"; exit 143) &
  if [[ "$2" == probe ]]; then trap '' TERM; fi
  # Namespace setup can leave TERM ignored. Restore it for both readers below PID 1.
  /usr/bin/env --default-signal=TERM /bin/bash tools/ci/run-packed-partitions.sh worker "$1" "$2" &
  wait -n
  exit "$?"
fi
if [[ "${1:-}" == worker ]]; then
  shift
  if [[ $2 == probe ]]; then
    grep -q '^CapEff:[[:space:]]*0*$' /proc/self/status
    grep -q '^NoNewPrivs:[[:space:]]*1$' /proc/self/status
    /usr/bin/python3 -I -c 'import signal, subprocess, sys; sys.exit(subprocess.call(["/bin/sh", "-c", "kill -TERM $$"]) != -signal.SIGTERM)'
    marker="$GITHUB_WORKSPACE/target/${RIPR_READER_SCRATCH##*/}"
    peer=$((3 - $1))
    touch "$marker-$1" "$RIPR_READER_SCRATCH/$1.ready"
    for i in {1..100}; do
      if [[ -f "$RIPR_READER_SCRATCH/$peer.ready" ]]; then break; fi
      sleep 0.1
    done
    [[ -f "$RIPR_READER_SCRATCH/$peer.ready" && -f "$marker-$1" && ! -e "$marker-$peer" ]]
    printf 'partition %s isolated at %s uid=%s\n' "$1" "$GITHUB_WORKSPACE" "$EUID"
    exit 0
  fi
fi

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
  cp -- target/nextest/ci/prepared/{producer,compiler-artifacts,binaries,cargo}.json "$stage/nextest/ci/producer/"
fi
partition_temp="$(mktemp -d "$PWD/target/ripr-partition-$partition.XXXXXX")"
# Preserve Cargo.lock ancestry in each private target. Remove only the directory we allocated.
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
  # List the same binaries before running them (#12915). The verifier uses
  # the full list on partition one to require a disjoint workspace cover.
  TIMEFORMAT="packed-total read $partition list wall=%3R user=%3U sys=%3S"
  time python3 tools/ci/packed-nextest.py read "$partition" list | sort > target/nextest/ci/list-${partition}.txt
  if [ "$partition" = 1 ]; then
    TIMEFORMAT="packed-total read $partition all wall=%3R user=%3U sys=%3S"
    time python3 tools/ci/packed-nextest.py read "$partition" all | sort > target/nextest/ci/list-all.txt
  fi
  set +e
  TIMEFORMAT="packed-total read $partition run wall=%3R user=%3U sys=%3S"
  export RIPR_PACKED_TEST_PARTITION="$partition"
  time python3 tools/ci/packed-nextest.py read "$partition" run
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
wait "$!" || finish=1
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
