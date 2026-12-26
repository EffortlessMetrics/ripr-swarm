# Go judged-corpus synthetic inputs, v1

The Go pack for #6545 selects owned source changes before an analyzer or judge sees them. Run `cargo xtask check-fixture-contracts` from the repository root. The pack requires no Go toolchain, external repositories or installed assertion libraries.

Each row in `manifest.json` inherits the SHA-256 selection identity in `SHA256SUMS` and the manifest-level configuration. A row names a module under `input/<id>`, its old and candidate source trees, a unified diff under `diffs/`, and the corresponding structural expectation. Rows are ordered by case ID. Each tree identity hashes the concatenation of sorted UTF-8 file names, NUL, lowercase SHA-256 of file bytes, and LF. The base tree is stored. Replacing the old exact span with the candidate text yields the candidate tree. Byte offsets and byte columns are zero-based and half-open. Lines are one-based. A selected probe is identified by tree, changed path, owner, side, span and probe kind. A comment-only edit retains its source anchor and sets the probe to null.

The manifest schema describes the language-owned input to the shared corpus. Direction and evidence are source-based expectations. The nullable slots are reserved for references from the shared adjudication and runtime owners. This seed generation permits only null there. The schema reserves a single terminal label per independent judgment reference. A row can list several prospective miss risks without asserting that any error occurred. A successful integrity check reports selected and unjudged counts. It cannot satisfy a gate requiring judged controls. Independent terminal judgments under #6550 must keep false-actionable and false-exposed mutually exclusive and conservative under-credit distinct. #6314 and #6315 own the federated case and judgment contracts and their loader.

The integer Clamp edit preserves both return values at equality. Discount changes 10 to 0 at equality, which its tests at 99 and 101 miss. These directions follow #6373's correction to the proposed SPEC-0414 example. Static expectations for imported test libraries describe the specified framework behavior. The snapshots have no runtime evidence.

To inspect a patch independently, copy its base directory to a temporary Git repository and run `git apply --check --unidiff-zero /absolute/path/to/case.diff` there. The fixture gate also checks exact patch bytes, spans, both tree identities, selection membership and the retained denominator floor. A change to a selected file, patch, or semantic expectation requires a reviewed selection digest update.

A consumer requiring independently judged controls can check readiness with the following command after integrity validation. It exits 1 on the retained seed because all selected rows are unjudged.

```sh
jq -e '(.cases | length) > 0 and all(.cases[]; .judgment.independent_judgment_ref != null)' fixtures/go-judged-corpus/manifest.json
```

## Selected upstream regression

`upstream/selection.json` pins the first public Go subject for #6547. It has
its own SHA-256 selection digest, source and test file digests, raw patch
and upstream commit/tree IDs. `check-fixture-contracts` checks this material
without network access or a Go installation and reports its denominator
separately. The retained module contains five verbatim files from the MIT
licensed parent of the [Masterminds/semver fix](https://github.com/Masterminds/semver/commit/f1b17e8202e84e45fcb8cf0b68b49acb2bd7cb16).
The patch is the complete `git diff --full-index --no-renames --unified=0`
from that parent to the fix. `input/LICENSE.txt` accompanies the source.

The `<=4.5` constraint should accept version `3.7.0`. At the parent,
`constraintLessThanEqual` compared minor versions even when the major version
was lower. The fix restricts that comparison to equal major versions.
The upstream `TestConstraintsCheck` table adds both a direct comparison and a
range containing that upper bound. `TestRewriteRange` is an independent
passing control in the same test file.

To replay the separating test offline, start from the repository root with
Git and the Go toolchain installed. The temporary modules have no external
dependencies. `-count=1` requests a fresh run each time.

```sh
subject="$PWD/fixtures/go-judged-corpus/upstream/masterminds-semver-less-equal"
replay_dir=$(mktemp -d)
cp -R "$subject/input/." "$replay_dir/"
cd "$replay_dir"
git init -q
export GOWORK=off GOPROXY=off GOTOOLCHAIN=local CGO_ENABLED=0
run_tests() { go test -count=1 -v -run '^(TestConstraintsCheck|TestRewriteRange)$' .; }
run_tests
git apply --unidiff-zero --include=constraints_test.go "$subject/change.patch"
run_tests
git apply --unidiff-zero --include=constraints.go "$subject/change.patch"
run_tests
```

At the parent and after both patches, both selected tests pass. With the new
test rows and old production code, `TestConstraintsCheck` fails on `3.7.0`
for `<=4.5` and `1.5.0 - 4.5`. `TestRewriteRange` passes in all three runs.
Applying only the production edit to a fresh parent also passes both tests.

This one repository supplies a table-driven regression and a reachable test
location. Additional build contexts, projects and limitation cases belong to
the wider #6547 selection. The retained test exercises upstream behavior.
Independent analyzer judgments and repair yield are still unmeasured.
