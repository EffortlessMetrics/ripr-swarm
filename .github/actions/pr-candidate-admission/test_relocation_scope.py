"""Execute the H inventory check and verified-relocation Result rules (#19956, #15217).

Same fixture driver as the history-sync controls: Bash over the literal run
block with controlled job results; no network or GitHub execution.
"""
from __future__ import annotations

from pathlib import Path
import unittest

from mechanical_relocation import INDIRECT_OWNERS_HEADER
from test_history_sync_scope import HEAD, NativeAdmissionTests, execute, step_block

RECORD = f'not_applicable:mechanical_relocation:{HEAD}'


class RelocationScopeTests(NativeAdmissionTests):
    def relocated(self, **overrides: str) -> tuple[int, str, str]:
        values = dict(ADMISSION_REASON='mechanical_relocation_admitted', GITHUB_PR_EVIDENCE=RECORD)
        values.update(overrides)
        return self.results(**values)

    def test_h_inventory_check_is_required_only_for_admission(self) -> None:
        admission = self.source.split('\n  admission:\n', 1)[1].split('\n  admission-refusal-hygiene:', 1)[0]
        name = 'Check preview relocation owners'
        marker = f'      - name: {name}\n'
        self.assertEqual(admission.count(marker), 1)
        before, step = admission.split(marker)
        self.assertIn('      - name: Select native proof phase\n', before)
        self.assertEqual(step.split('        run: |\n', 1)[0],
                         "        if: steps.phase.outputs.proof_phase == 'admission'\n"
                         "        shell: bash\n")
        self.assertNotIn('continue-on-error:', step.split('\n      - ', 1)[0])
        self.assert_result(self.admitted(ADMISSION_RESULT='failure'),
                           False, 'candidate admission result was failure')

    def test_h_inventory_uses_the_protected_scanner_on_the_preview(self) -> None:
        # A loader outside published source changes the answer without
        # touching the inventory. The checker comes from the first parent.
        check = step_block(self.source, 'Check preview relocation owners')
        setup = r'''
git init -q -b main
git config user.name "Preview fixture"
git config user.email preview@example.invalid
scanner=.github/actions/pr-candidate-admission/mechanical_relocation.py
list=policy/relocation-indirect-owners.txt
mkdir -p crates/ripr/src tools policy "$(dirname "$scanner")"
touch crates/ripr/src/owner.rs tools/loader.rs
cp "$CHECKER" "$scanner"
printf '%s' "$HEADER" > "$list"
load() { echo '#[path = "../crates/ripr/src/owner.rs"] mod owner;' > tools/loader.rs; }
if [ "$EDIT" = rename ]; then load; echo crates/ripr/src/owner.rs >> "$list"; fi
git add .
git commit -q -m base
base="$(git rev-parse HEAD)"
case "$EDIT" in
  loader|missing|silent|wrong_preview|dirty|staged) load ;;
  include) echo 'include!("../crates/ripr/src/owner.rs");' > tools/loader.rs ;;
  unresolved) echo 'include!(CHILD);' > tools/loader.rs ;;
  repaired) load; echo crates/ripr/src/owner.rs >> "$list" ;;
  shadow) load; echo 'raise SystemExit(0)' > "$scanner" ;;
  rename) git mv tools/loader.rs tools/loader.txt ;;
  helper) echo 'raise SystemExit(1)' > "$scanner" ;;
  manifest) touch tools/Cargo.toml ;;
  inventory) echo obsolete >> "$list" ;;
  attributes) touch tools/.gitattributes ;;
  docs|no_parent) touch README.md ;;
esac
git add .
tree="$(git write-tree)"
head="$(echo head | git commit-tree "$tree" -p "$base")"
GITHUB_SHA="$(echo preview | git commit-tree "$tree" -p "$base" -p "$head")"
if [ "$EDIT" = no_parent ]; then GITHUB_SHA="$(echo detached | git commit-tree "$tree")"; fi
git update-ref HEAD "$GITHUB_SHA"
if [ "$EDIT" = wrong_preview ]; then GITHUB_SHA="$head"; fi
if [ "$EDIT" = dirty ]; then echo crates/ripr/src/owner.rs >> "$list"; fi
if [ "$EDIT" = staged ]; then
  echo crates/ripr/src/owner.rs >> "$list"
  git add "$list"
  git show "HEAD:$list" > "$list"
fi
# A docs preview must skip the scanner, even when it is unavailable.
if [ "$EDIT" != missing ] && [ "$EDIT" != docs ]; then
  mkdir -p ".admission-trusted/$(dirname "$scanner")"
  git show "$base:$scanner" > ".admission-trusted/$scanner"
  if [ "$EDIT" = silent ]; then echo 'raise SystemExit(0)' > ".admission-trusted/$scanner"; fi
fi
echo preview_ready
'''
        for edit, success, expected in (
                ('loader', False, 'is stale'), ('repaired', True, ': current'),
                ('include', False, 'is stale'), ('unresolved', False, 'cannot resolve'),
                ('silent', False, '::error::Check relocation owners'),
                ('rename', False, 'is stale'), ('inventory', False, 'is stale'),
                ('manifest', True, ': current'), ('attributes', True, ': current'),
                ('helper', True, ': current'), ('staged', False, 'preview mismatch'),
                ('docs', True, 'unchanged'), ('shadow', False, 'is stale'),
                ('no_parent', False, 'Cannot determine changed relocation inputs'),
                ('dirty', False, 'preview mismatch'),
                ('missing', False, 'mechanical_relocation.py'),
                ('wrong_preview', False, 'preview mismatch')):
            with self.subTest(edit=edit):
                rc, _, console = execute(setup + check, dict(
                    EDIT=edit, HEADER=INDIRECT_OWNERS_HEADER,
                    CHECKER=str(Path(__file__).resolve().with_name('mechanical_relocation.py')),
                    GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null'))
                self.assertIn('preview_ready', console)
                self.assertEqual(rc == 0, success, console)
                self.assertIn(expected, console)

    def test_verified_relocation_record_passes(self) -> None:
        self.assert_result(self.relocated(), True, f'github pr evidence: `{RECORD}`')

    def test_relocation_in_its_singleton_queue_group_passes(self) -> None:
        self.assert_result(self.relocated(EVENT_NAME='merge_group'), True, f'github pr evidence: `{RECORD}`')

    def test_relocation_requires_its_record(self) -> None:
        for evidence in ('', 'produced', f'not_applicable:history_sync:{HEAD}',
                         'not_applicable:mechanical_relocation:' + 'b' * 40):
            with self.subTest(evidence=evidence):
                self.assert_result(self.relocated(GITHUB_PR_EVIDENCE=evidence), False,
                                   'requires github to record PR evidence')

    def test_relocation_record_without_the_admission_refuses(self) -> None:
        self.assert_result(self.results(GITHUB_PR_EVIDENCE=RECORD), False,
                           'without a history-sync admission or a verified relocation')

    def test_relocation_requires_exact_head_full_scope_admission(self) -> None:
        for overrides in (dict(ADMISSION_HEAD='short'), dict(DOCS_ONLY='true'),
                          dict(ADMISSION_STATUS='refused')):
            with self.subTest(**overrides):
                status, summary, console = self.relocated(**overrides)
                self.assertNotEqual(status, 0, console + summary)
                self.assertIn('- status: `fail`', summary)

    def test_relocation_cannot_ride_a_history_sync(self) -> None:
        self.assert_result(self.relocated(ADMISSION_HISTORY_SYNC='validated'), False,
                           'consistent exact-head admission')

    def test_relocation_requires_a_succeeded_implementation_lane(self) -> None:
        self.assert_result(self.relocated(GITHUB_RESULT='skipped'), False, 'fail')


def load_tests(loader: unittest.TestLoader, tests: unittest.TestSuite, pattern: str | None) -> unittest.TestSuite:
    """Run only the relocation controls; test_history_sync_scope runs its own."""
    names = sorted(name for name in vars(RelocationScopeTests) if name.startswith('test_'))
    return unittest.TestSuite(RelocationScopeTests(name) for name in names)


if __name__ == '__main__':
    unittest.main()
