#!/usr/bin/env bash
# Scratch (never merged): walk examples/python-bulk-discount and
# examples/typescript-discount-threshold READMEs verbatim with installed ripr.
set -u
ROUTE=${1:?route}; SRC=${2:?examples dir}
OUT=${OUT:-$PWD/examples-out}; mkdir -p "$OUT"; SUMMARY="$OUT/summary.tsv"; : > "$SUMMARY"
fails=0
record() { printf '%s\t%s\t%s\t%s\n' "$ROUTE" "$1" "$2" "${3:-}" | tee -a "$SUMMARY"; }
run() { local step=$1 req=$2; shift 2
  "$@" > "$OUT/$step.out" 2> "$OUT/$step.err"; local rc=$?
  echo "::group::$step (exit $rc)"; cat "$OUT/$step.out"; echo "--- stderr"; cat "$OUT/$step.err"; echo "::endgroup::"
  record "$step" "$rc"; if [ "$req" = req ] && [ "$rc" != 0 ]; then fails=$((fails+1)); echo "::error::$ROUTE $step exited $rc"; fi; return $rc; }
expect() { grep -q -- "$2" "$OUT/$1.out" || { fails=$((fails+1)); record "$1-expect" 1 "missing: $2"; echo "::error::$ROUTE $1 lacks '$2'"; }; }
W=$(mktemp -d); cp -R "$SRC/python-bulk-discount" "$SRC/typescript-discount-threshold" "$W/"
cd "$W/python-bulk-discount"
run py_check req ripr check --root project --diff change.diff
expect py_check "preview language"; expect py_check "units == 20"
cp strengthened/test_pricing.py project/tests/test_pricing.py
run py_recheck req ripr check --root project --diff change.diff
expect py_recheck "1 appear noticed by tests"
if python -m pytest --version >/dev/null 2>&1; then (cd project && run py_pytest opt python -m pytest -q); fi
cd "$W/typescript-discount-threshold"
run ts_check req ripr check --root project --diff change.diff
expect ts_check "preview language"; expect ts_check "subtotal =="
cp strengthened/pricing.test.ts project/test/pricing.test.ts
run ts_recheck req ripr check --root project --diff change.diff
expect ts_recheck "1 appear noticed by tests"
if command -v npm >/dev/null; then (cd project && run ts_npm_install opt npm install --no-audit --no-fund && run ts_npm_test opt npm test); fi
echo "failures: $fails"; exit $(( fails > 0 ))
