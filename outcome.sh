case "$RIPR_INPUT_FORMAT" in json | json-compact | sarif | sarif-compact) ;; *) exit 0 ;; esac
[ -s "$RIPR_REPORT" ] || exit 0
# `finding_count` is what the analysis recorded; a bounded document
# (`"document_complete": false`) or SARIF `results` can hold fewer.
facts="$(awk '
  { s = $0
    if (complete == "" && match(s, /"analysis_complete"[[:space:]]*:[[:space:]]*(true|false)/)) { complete = substr(s, RSTART, RLENGTH); sub(/.*:[[:space:]]*/, "", complete) }
    if (s ~ /"document_complete"[[:space:]]*:[[:space:]]*false/) part = "part"
    if (!seen) { i = index(s, "\"analysis_outcome\""); if (!i) next; seen = 1; s = substr(s, i) }
    if (count == "" && match(s, /"finding_count"[[:space:]]*:[[:space:]]*[0-9]+/)) { count = substr(s, RSTART, RLENGTH); sub(/.*:[[:space:]]*/, "", count) }
    if (kind == "" && match(s, /"kind"[[:space:]]*:[[:space:]]*"[a-z_]+"/)) { kind = substr(s, RSTART, RLENGTH); sub(/.*:[[:space:]]*"/, "", kind); sub(/"$/, "", kind) }
  }
  END { print complete "|" kind "|" count "|" part }' "$RIPR_REPORT")" || exit 0
complete="${facts%%|*}"; rest="${facts#*|}"; kind="${rest%%|*}"; rest="${rest#*|}"; count="${rest%%|*}"; part="${rest#*|}"
recorded="the analysis recorded ${count:-an unknown number of} finding(s)"
case "$RIPR_INPUT_FORMAT" in sarif*) recorded="$recorded (SARIF \`results\` can list fewer)" ;; esac
[ -z "$part" ] || recorded="$recorded, and the report holds only part of them (\`\"document_complete\": false\`)"
outcome=""; warning=""
if [ "$complete" = false ]; then
  outcome="**Analysis incomplete${kind:+ (\`$kind\`)}: this is not a clean result.** The report names what was not analyzed under \`limitations\`; $recorded."
  warning="The $RIPR_INPUT_FORMAT report says the analysis was incomplete${kind:+ ($kind)}; this is not a clean result. See its limitations."
elif [ "$complete" = true ]; then
  case "$kind" in
    no_scope | no_changed_lines | no_behavioral_candidates)
      outcome="**No changed behavior was checked (\`$kind\`): zero findings here is not a clean result.** ripr found no changed behavior to check in this diff."
      [ "$kind" != no_scope ] || warning="The $RIPR_INPUT_FORMAT report says ripr had nothing to check (no_scope); zero findings is not a clean result." ;;
    *) outcome="Analysis complete${kind:+ (\`$kind\`)}: $recorded." ;;
  esac
fi
[ -z "$warning" ] || echo "::warning title=ripr check did not examine everything::$warning"
[ -z "$outcome" ] || [ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "$outcome" >> "$GITHUB_STEP_SUMMARY"
