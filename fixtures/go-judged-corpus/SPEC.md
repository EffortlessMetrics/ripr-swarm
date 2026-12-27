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
