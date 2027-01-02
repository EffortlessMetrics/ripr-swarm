# RIPR-SPEC-0007: Repository Configuration

Status: proposed

## Problem

`ripr` needs a repository-owned configuration surface before SARIF, CI policy,
badge remapping, and editor defaults can become predictable for real
workspaces.

Without a checked-in config file, each entry point has to rely on command-line
flags, editor initialization options, or built-in defaults. That makes CLI,
LSP, reports, and future CI policy harder to keep aligned.

## Behavior

`ripr` should discover and parse the nearest repository-owned `ripr.toml` file
from the selected root.

The configuration layer should:

- walk from the selected root toward its parents for the nearest `ripr.toml`;
- stop after checking a Cargo manifest with a `[workspace]` table or at a
  `.git` boundary; a package-only `Cargo.toml` does not stop discovery;
- use behavior-preserving defaults when the file is absent;
- treat a present `ripr.toml` directory entry, including a dangling or
  self-referencing symlink, as present rather than as built-in defaults
  (`load_for_root`, workspace-status presence, Python repair
  config-profile detection, first-pr preflight, and agent-receipt
  config fingerprinting share that presence rule);
- refuse, before opening it, a `ripr.toml` entry that is a symbolic link
  whose resolved target lies outside the enclosing repository (the nearest
  directory with a `.git` entry, or the link's own directory when there is
  none); the refusal is one fixed message naming the entry and the repair,
  without the resolved path or any target content, and a link whose target
  stays inside the repository still loads (#14310, Unix);
- reject malformed config with actionable errors;
- reject unknown keys so typos do not silently change policy;
- derive misplaced-key hints from the complete parser reason, and recognize
  retired keys by their exact parsed table and key;
- accept an explicitly registered old spelling from the first deprecated minor
  release up to the retirement release, validate it as its replacement, and
  warn with both paths and the retirement release. Reject both spellings in
  one table. After retirement the old spelling is an error with migration
  advice (#7453);
- keep explicit CLI options ahead of repository config;
- keep explicit LSP initialization options ahead of repository config;
- allow repository config to set the default analysis mode;
- allow repository config to set whether unchanged tests are included;
- allow repository config to set oracle-strength policy for supported oracle
  shapes;
- allow repository config to set finding and seam diagnostic severity policy;
- allow optional `[[overrides]]` rows to override only severity and oracle
  policy for one Cargo package name or repository-relative path glob, with
  the most specific match winning and unknown crate names failing closed;
- allow repository config to point at a relative suppressions file;
- allow repository config to set report related-test caps where the command
  supports that cap;
- make loaded, missing, and malformed config state observable through
  `ripr doctor`;
- provide `ripr config validate [--root PATH]` for isolated ancestor-aware TOML
  validation without workspace tool probes;
- have `ripr config validate` check the suppressions manifest the config
  selects (#15308): a configured `[suppressions] path` that names no file, or
  a manifest path that is a dangling link, fails; a present manifest at the
  default or configured path is parsed with the same parser `check` uses and
  its violations fail validation; an absent default
  `.ripr/suppressions.toml` stays silent; a valid manifest is named on its
  own line with its entry count;
- have `ripr config validate` fail when an exact-path key
  (`analysis.production_like_targets`, `analysis.test_harnesses[].target`,
  `languages.*.handwritten_files`) names no regular file under the root
  (#15495), naming every offending key and value; existence uses workspace
  discovery's no-follow check, so a path reached through a link counts as
  missing; glob keys are not checked. An entry that resolves but whose
  spelling differs in case from the real directory entries (possible on
  case-insensitive filesystems) also fails validation, naming the key, the
  configured spelling and the real one (#16396); a wrong-case entry on a
  case-sensitive host stays missing and the refusal names the real spelling;
  only case differences are detected, not Unicode normalization or NTFS 8.3
  short-name and trailing-dot aliases;
- keep output schemas stable unless a later scoped PR explicitly adds config
  metadata.

Precedence is:

```text
explicit CLI or LSP option > ripr.toml > built-in default
```

Scoped amendment (RIPR-SPEC-0136): when the LSP client supports the
server-originated `workspace/configuration` pull model, the five governed LSP
session keys resolve per key as

```text
valid pulled setting > LSP initialization option > ripr.toml > built-in default
```

so initialization options become the compatibility fallback for keys the pull
did not return. In the push-fallback and initialization-only modes the
precedence above is unchanged.

### Literal artifact-root ignore advice (#8751, #9011)

For an in-repository artifact root selected from `RIPR_CACHE_DIR` or
`[perl].cache_dir`, doctor's artifact-ignore warning and the changed-scope
artifact disclosure must recommend a root-anchored, directory-only Gitignore
rule for that literal root. Escape `\`, `*`, `?`, `[` and `]` in the rule;
ordinary roots retain their existing spelling. For example, `build/cache*`
requires `/build/cache\*/`, which covers its descendants without ignoring
source siblings such as `build/cache1/user.rs` or `build/cache-other/user.rs`.

Gitignore rule encoding is separate from shell quoting and Git pathspec
semantics. The ignore probe still passes the plain filesystem pathname to
`check-ignore`; tracking and untracking retain plain roots under Git's global
`--literal-pathspecs` mode, and emitted shell commands retain argument quoting.
This obligation does not change artifact-root ownership, input filtering,
configuration precedence, or output schemas. Newline-containing and non-UTF-8
path advice is outside this bounded contract.

For a project whose root has a `Cargo.toml`, doctor's warning for the default
`target/ripr` root recommends `/target/` instead. Rust repair requires Cargo's
whole build directory `target/` to be Git-ignored (a child-only rule is
insufficient), so the advice must also satisfy that preflight (#9006): doctor
judges the default root covered only when `target/` itself is ignored (a
child-only `/target/ripr/` rule is still flagged), and the changed-scope
artifact disclosure names `/target/` too. Roots
relocated by `RIPR_CACHE_DIR` or `[perl].cache_dir`, and projects without a
`Cargo.toml`, keep the literal-root rule above.

### Self-ignoring default output tree

Once a workspace output guard has established that `target/ripr` is contained, ripr gives
that tree a `target/ripr/.gitignore` containing `*`: immediately when the tree
already exists, otherwise on the first atomic write into it under the same
path spelling the guard used. ripr's own default output therefore stays out of
`git status` and needs no `.gitignore` edit from the user; a tree written under
a different spelling is marked by the next guarded run, and until then the
artifact-ignore probe reports it as uncovered. The guard itself creates no directory, so a
command that refuses after its guard leaves nothing behind. The file is
created exclusively and never rewritten: a user's own `target/ripr/.gitignore`
is kept as written. ripr never creates or edits the repository's own
`.gitignore`. With an explicit `RIPR_CACHE_DIR`, which waives the cache
guard's containment check, the tree is marked only after the check passes on
its own.

Because Git applies that rule to the tree's contents rather than to the
`target/ripr` name, the artifact-ignore probe treats the existing default
root as covered when the root itself is ignored, or when its ignore file is
exactly the one ripr writes and a would-be entry inside it is ignored. A
user-owned ignore file there is judged by the root probe alone, because it may
unignore part of the tree, and the Cargo `target` probe never uses the
fallback.
Before the first write, the default root needs no warning: doctor and the
first-`check` note warn only for relocated in-repository roots. A Cargo
project's whole-`target/` requirement above is unchanged, because the
self-ignore file covers only `target/ripr`. `check` runs the guard before its
first-run ignore note, so a tree an older ripr left unignored is judged as the
run leaves it.
The committed-source probe that names gitignored source files a diff cannot
see skips ignored records inside a `target/ripr` tree, at the repository top
or under a nested root: ripr's own output is not source, so it costs no walk
of the cache and cannot fail a check through that probe's git calls.

Doctor runs the same output containment guard without writing (#14114).
When `ripr check` and `ripr pilot` would refuse the default output location,
because `target` is a regular file or a link that dangles, loops or leaves the
workspace, doctor fails an `output_location` check with the guard's reason,
recommends no analysis command, including whole-repository pilot, and drops its
`✓ Cache` line. `RIPR_CACHE_DIR` waives the check exactly as it waives the cache
guard, and a usable output location adds no check.

That variable moves only the cache. `ripr pilot` whose report directory is under
the workspace's `target/ripr` (the default, or an `--out` there, as ripr's printed
pilot command does), however the path to the workspace is spelled, still refuses
a linked report location that leaves the workspace: `target`, `target/ripr`, any
direct child of it, `target/ci`, or any existing component of the report
directory. That includes a linked `target/ripr/cache` it would not write once the
cache has moved. It also refuses such a path with a `..` below the workspace
root. A refusal of a link or `..` names both settings that move its output,
`RIPR_CACHE_DIR` and an `--out` outside `target/`, in an example bound to the
workspace with `--root`. When only pilot would refuse its default directory,
doctor adds a `pilot_output_location` advisory and does not recommend pilot
(#9365); outside Git that leaves no command, so the safe next action is the
repair. While any `!` check blocks, the
verbose start-here block gives that recovery instead of packet refresh advice,
as the compact screen already does.

Without `--root`, doctor diagnoses the root `ripr check` would analyze from the
invocation directory (#15304): the enclosing Cargo workspace, package,
JavaScript or Python workspace, or Git top level. It uses the same shared
resolver and stderr disclosure as check. Language detection, the `enabled`
tip and `Root:` therefore describe the tree check analyzes, and a run from a
Python subdirectory of a Rust workspace is not told to replace `rust` with
`python`. `--root .` diagnoses the invocation directory alone. If that resolver
fails, doctor says so on stderr and diagnoses the invocation directory.
The tip's replacement list drops `rust` only when it is the built-in default and
no Rust marker is found (#7648). A `rust` written in `[languages].enabled` is the
user's selection and stays in the list; a `[languages]` table without `enabled`,
or no `ripr.toml`, leaves the default.

### Doctor blocking and advisory marks (#9033)

Doctor's human output marks a blocking failure with `!` and an advisory with
`~`. A failed core check or a failed required runtime probe is blocking: it
uses `!` and the completed run exits 3 (#5102). An advisory never changes the exit status: the
artifact root not covered by git ignore rules, the artifact root tracked by
git, and an unwritable cache each use `~`. `ripr doctor --help` documents both
marks. This obligation does not change JSON fields or output schemas.

A missing language runtime (`python3`/`python`, `node`) is advisory in every
profile (#17341, #17615). `ripr check` parses Python and TypeScript itself and
never spawns either interpreter, so a sandbox or container without them gets
the same findings. Doctor still probes the primary runtime of each detected or
enabled language and reports it with `required: false`; a missing one prints a
`~` line saying check runs without it and naming the install route for the
verify commands ripr prints, and doctor still recommends `ripr check`.

When a repository has a `.mcp.json`, doctor also checks that it registers a
`ripr` server whose command is `ripr` and whose args are exactly `mcp`,
`--stdio` (what `ripr init --mcp` writes). A missing entry, a mismatched entry
or an unparseable file is an advisory `~` line and an advisory `mcp_config`
check in JSON; it never changes the exit status. The repair advice follows
what `ripr init --mcp` can do: run it when the entry is missing (including a
missing `mcpServers` key), add `--force` to replace a customized `ripr` entry,
and fix or remove the file first when it is not a JSON object or `mcpServers`
is not an object, which init refuses. A `.mcp.json` that is a symlink is not
verified; one over 1 MiB is reported as unreadable. A matching entry also
with no URL and an omitted or `stdio` transport gets a separate `mcp_stdio_executable` check using doctor's existing PATH
lookup. An executable found on this shell's PATH passes this prerequisite.
A missing executable yields an advisory with the PATH recovery step and
leaves overall status unchanged. The check does not launch the server.

### Generated MCP registration (#13050)

The `ripr` server entry that `ripr init --mcp` writes to `.mcp.json`, and
`ripr init --agents cursor --mcp` to `.cursor/mcp.json`, is one shared value:
command `ripr`, args `mcp`, `--stdio`, and
`"env": {"RIPR_MCP_TOOLS_LIST": "slim"}`. The slim listing omits only each tool's
`outputSchema` (docs/interop/mcp.md), cutting the `tools/list` every agent
session pays at start; results still carry `structuredContent`. An existing
`ripr` entry is left alone without `--force`, and doctor ignores `env`. Slim is
the server default since #13803; the explicit value keeps older ripr builds
slim, and a host that validates results against `outputSchema` sets it to
`full`. Acceptance: the init unit tests compare the written entry with
this value for both files.

### Suppression manifest declarations

The configured suppression file and explicit `--suppression-policy` input share
`parse_suppressions_manifest`. Repeated top-level `schema_version` headers and
repeated field names within one `[[suppressions]]` entry are invalid, including
identical values and empty or malformed first values. Each duplicate diagnostic
names the field, repeated declaration line, and original declaration line;
third declarations still cite the first line. Later declarations do not overwrite the
first parsed value or declaration identity. Both loaders reject the manifest
when violations are present.
Both loaders name the supplied policy path in every parser diagnostic. The
implicit loader uses the configured root-relative path; duplicate diagnostics
retain the original and repeated declaration lines. Diagnostic values and
terminal escaping are preserved.

Declaration tracking resets for each entry, so field names may be reused in
separate entries. This is distinct from the existing duplicate exact-selector
rule across entries: repeating a `finding_id` or `(test, path)` selector is
invalid. Duplicate path-glob selectors are outside that exact-selector check.

Supported bare keys, double-quoted entry string values, and the integer schema
header retain their existing syntax. Single-quoted string values and quoted
keys remain unsupported. This repair adds no broader TOML or calendar support.

### Repository-controlled suppression path stays inside the repository (#14310)

The implicit loader for the repository-controlled `suppressions.path` resolves
every path component before reading. `..`, absolute and prefixed paths, a link
or link chain whose target leaves the analyzed root, a dangling or looping link,
and a final entry that is not a regular file all stop with one fixed refusal
that names the entry and the repair, before any target bytes are read and
without printing the resolved path. A link whose target stays inside the root
still loads. A missing ordinary path, or an analyzed root that no longer exists,
means no accepted debt. The explicit `--suppression-policy` path is an operator
choice and is not confined. The check is not atomic against a concurrent
writer replacing checkout entries during the run; ripr does not execute
repository code, so that requires a separate local process.

### Unused default suppression disclosure (#7759)

After successful analysis, `ripr check` in human, human-full, JSON or GitHub
format emits one stderr line when no explicit `--suppression-policy` was
supplied and `.ripr/suppressions.toml` resolves to a file under the analyzed
root. The line names the unused default path and the explicit flag needed
to apply it. It is a presence disclosure, not validation: malformed unused
content remains nonfatal. The command does not parse or apply this file,
change stdout or change exit semantics. A foreign working-directory file,
a missing file, or a directory at that path does not trigger the note.
An explicit policy retains its loader and typed refusal contract from
RIPR-SPEC-0241. Implicit SARIF/badge and repository consumers do not receive
a false skipped-policy note and keep their existing policy authority.

### Owner-scoped selector and review-comments policy (#13895)

One suppression decision reaches both `ripr check` and the CI path
(`review-comments` into `gate evaluate`), and it survives edits to the
suppressed expression.

**Function selector.** A `kind = "exposure_gap"` entry may select by owning
function instead of `finding_id`: `path` is the exact root-relative file
(no glob) and `function` is the owner name exactly as the finding's owner
symbol carries it after the file, for example `retry_allowed`,
`impl Retry::allowed` or `inner::helper`. For Python, TypeScript, JavaScript
and Perl, whose owner symbols start with the language
(`python:pricing.py::shipping`), it is what follows the file there too
(#21855). It is a separate field from `owner`,
which stays the human or team that owns the exception. An exposure-gap entry
needs `finding_id`, a `path` glob, or `path` + `function`; `function` without
`path`, with `finding_id`, with a glob `path`, or on a `test_efficiency` entry
is rejected, as is a duplicate `(path, function)` and any unknown field. A
`finding_id` hashes the parsed expression, so editing a suppressed function
changes it; the function selector ignores `finding_id` and keeps matching. It
is exact and fails closed: another file, another function in the same file, a
missing owner, or an owner the producer disambiguated with a `#<n>` suffix
(duplicate owners; `#L<line>` before #18075) never matches. Expired entries still do not apply.

**Stale id warning and suppression health (#14129).** An unmatched
`finding_id` entry that is not a known ripr 0.10 id keeps its "did not match
any current finding" warning and adds that finding ids hash the parsed
expression and that `path` + `function` selects the owning function across
edits. The warning points to the current finding in `findings[]` from
`ripr check --format json` on the same diff. When available for an unambiguous
function, `canonical_gap.file` supplies `path` (use the literal repository-relative
filename if escaped) and `canonical_gap.owner` supplies `function`.
A filename containing a literal backslash cannot use `path` + `function`,
even on Unix. To suppress the finding, use its current `finding_id`.
The refusal for a `./` path points back to `canonical_gap.file`.
Omitting `static_class` selects every
finding in that function. Retaining a valid `static_class` limits the match to
findings of that class. An unknown value ignored on the id entry is rejected on
the function entry. A changed `const` or `static` has no owning function.
`ripr review-comments` reports only expired
entries, not unmatched ones. An unmatched path-glob or `path` + `function` entry keeps the plain
warning. `ripr policy suppression-health` names a `path` + `function` entry
`<path>::<function>`, the label the check matcher reports for it, and reports
a rejected `function` entry as a `config_error` finding. A finding with no
function owner (a changed `const` or `static`), a same-named function in
another file, and a same-named function in a nested module of the same file
are not matched by the selector.

**Review-comments.** `ripr review-comments --suppression-policy PATH` loads
the same file with the same loader as `ripr check` (relative paths resolve
against `--root`; a missing or malformed file is an error; not combinable with
`--gap-ledger`) and applies the same matcher to the selected seams. Matching
seams leave `comments` and `summary_only` and appear in the existing
`suppressed` array with reason `suppressed_by_policy` and a message naming the
policy entry; `gate evaluate` already reads that array as non-blocking.
`finding_id` selectors join seams through the producer-id join the repair
paths use and apply only when the id names exactly one seam of the whole
diff-scoped inventory, judged over every seam the streamed analysis observed
and not over the selected or capped subset; an id shared with an unselected
sibling, an id carrying a collision ordinal (`.N`), or an id whose inventory is
unavailable is reported and not applied. `path` globs match the seam file. A
`static_class` entry never applies to a review seam (different vocabulary) and
is reported as not applied rather than skipped silently. A `function` entry without `static_class`
covers every seam of that function, including seams added later, so give it an
`expires` date. Expired and ambiguous selectors are reported as warnings.
Known fail-closed limitation: suppression runs after the brief cap, so
policy-suppressed seams still occupy cap slots and can push an unsuppressed
seam out of the rendered set; the cap omission stays disclosed. The default `.ripr/suppressions.toml` remains opt-in (#7998): without
the flag it is disclosed on stderr, never applied.

**Check output.** `review-comments --check-output` honors findings that
document marks `suppressed: true`: each finding id joins its seam under the
same uniqueness rule. The check run's `suppressed_by` selector is not widened
to its owner function, so a finding the run left unsuppressed stays blocking.
With both inputs the union applies. Static evidence only: a
suppression is an accepted exception, not a claim that a test would notice.

## Required Evidence

Repository configuration evidence should cover:

- absent config preserving previous defaults;
- valid config changing each supported policy surface;
- nested selected roots discovering the nearest config and respecting
  repository boundaries;
- explicit CLI options overriding config values;
- explicit LSP initialization options overriding config values;
- malformed values returning actionable errors;
- unknown keys failing closed;
- duplicate suppression headers and same-entry fields naming both declaration
  lines and failing closed through the implicit and explicit loaders;
- empty or malformed first values and third declarations retaining the original
  declaration identity, with valid field-name reuse across separate entries;
- unsafe relative-path shapes being rejected where paths are configurable;
- escaped NUL characters in relative paths being rejected before filesystem
  use, while Unicode, spaces, and existing path normalization remain supported;
- empty or NUL-bearing `perl.executable` values failing shared configuration
  validation with a key-named diagnostic that does not echo the path; omitted
  values keep the default and valid paths retain exact spelling and the existing
  user opt-in boundary, without existence or execution probes;
- `ripr doctor` never executing a Perl exporter PATH hit whose canonical
  path lies under the analyzed root unless
  `RIPR_ALLOW_REPO_PERL_EXECUTABLE=1` is set (#5349): the hit is reported as
  refused (not run) with the canonical resolved path inside the checkout as the reason
  and the opt-in / move-outside-the-repo next step; a symlink or relative
  PATH entry pointing into the root is refused by canonicalization, while a
  relative PATH entry resolving outside the root still probes as before;
  the refusal is shown on the default (non-verbose) human screen as well
  as in `--verbose` and as `exporter.state: "refused"` in `--json`, names
  the canonical path that was judged, and takes precedence over an
  incompatible hit for the other exporter name; a candidate that cannot
  be canonicalized is judged by its ancestor-resolved location (the
  longest existing ancestor is canonicalized and the remaining suffix
  appended lexically) and is refused when that location lies inside the
  root, so unresolvable in-checkout candidates fail closed while
  provably outside candidates still probe; an approved PATH hit is
  executed through the canonical path that was judged, so swapping the
  relative or symlink PATH spelling after judgement cannot redirect
  execution (residual: an actor who can replace the canonical target
  file itself, outside the checkout, between judgement and spawn can
  still affect what runs; doctor does not claim to close that race);
- `ripr doctor` reporting loaded config path, missing-config defaults, and
  malformed config errors without printing config source text;
- `ripr doctor` separating installed-binary analysis readiness (the default
  `analysis` profile) from RIPR source-build prerequisites
  (`--profile source-build`), with the Cargo/rustc probes run in the selected
  root;
- `ripr config validate` accepting valid config, following the existing
  missing-config defaults path, and returning path-qualified errors for
  malformed or policy-invalid config;
- `ripr config validate --root --root` reporting a missing path even when a
  directory named `--root` exists; `--root ./--root` still selects that directory;
- this option-token rule remaining local to `config validate`; other dash-prefixed
  directory paths remain accepted, and shared value parsing is unchanged;
- output schemas remaining unchanged when severity or report caps come from
  config;
- literal artifact-root rule advice from both consumers, with a real Git
  descendant-positive/source-sibling-negative control and separate raw-path
  versus encoded-rule assertions;
- docs and example config staying aligned with supported keys.

## Non-Goals

This spec does not require:

- SARIF output;
- CI blocking policy;
- badge count remapping;
- user-global config;
- hidden `.ripr/ripr.toml` discovery;
- automatic config migration;
- broad analyzer refactors;
- unsaved-buffer overlays or deep editor analysis by default.

## Acceptance Examples

A valid default policy matching `src/**` leaves ordinary check findings
unchanged without the flag, while stderr explains how to apply it. With
`--suppression-policy .ripr/suppressions.toml`, matching findings are marked
suppressed and no skipped-policy note appears. An invalid unused file keeps
the ordinary JSON document unchanged; the same file supplied explicitly
produces the existing non-consumable `suppression_policy_invalid` refusal.

### Missing config preserves defaults

```text
Given a workspace without ripr.toml,
when ripr check runs,
then the command uses built-in defaults that match the generated conservative
policy profile.
```

### Repository config sets defaults

```text
Given ripr.toml sets analysis.mode = "deep",
when ripr check runs without an explicit mode flag,
then the analysis input uses deep mode.
```

### Explicit CLI options win

```text
Given ripr.toml sets analysis.mode = "deep",
when ripr check runs with --mode fast,
then the analysis input uses fast mode.
```

### Explicit LSP initialization options win

```text
Given ripr.toml enables LSP seam diagnostics,
when the editor sends initializationOptions.seamDiagnostics = false,
then the LSP server keeps seam diagnostics disabled for that session.
```

### Valid pulled LSP settings win over initialization options (pull mode)

```text
Given the LSP client supports workspace/configuration,
and initializationOptions.checkMode = "fast",
when the pulled ripr section returns checkMode = "ready",
then the LSP session uses ready mode,
and initialization options supply only the keys the pull did not return.
```

### PR evidence uses the selected workspace's language settings (#21942)

When writing ordinary PR evidence, validate the selected workspace's
configuration even for an explicit range or changes entirely outside the
workspace. An invalid configuration stops the command with exit code 2.
Apply the same resolved `[languages]` selection and file patterns as
`ripr check` to the selected workspace's part of the diff. The base and head
select the Git range. The selected checkout supplies configuration and
source files. Keep the PR command's draft mode and unchanged tests. This
command does not start a configured exporter.

A check can cover its requested scope completely while a file pattern or
Git attribute leaves part of the PR out. The packet retains the full changed-path
inventory, reports incomplete coverage of that wider diff, and counts only
observed candidate-side gaps. Missing language coverage also limits the
packet. A severe gap in another language still counts for targeted review.
Only Rust source receives a Cargo mutation command. Verification of an
existing packet and canonical snapshot comparison remain separate operations.

### Malformed config is actionable

```text
Given ripr.toml contains an unknown key or invalid value,
when ripr loads the config,
then the user-facing error names the config path and parse problem.

Given --candidate-tree selects an immutable tree with malformed ripr.toml,
when check refuses that config,
then the human diagnostic explains how to fix or remove the candidate's file
and rerun with a new candidate-tree identity; editing only the worktree file
cannot repair that immutable subject. A config-free candidate uses the built-in
defaults, not a parent or worktree config. The JSON refusal retains its redacted
first-line message plus the parser's source-free reason (#14441), its
config_invalid identity and analysis/config-load route.
```

### Unknown keys name the nearest valid key (#13682)

```text
Given ripr.toml contains a key that is one small edit (including one adjacent
swap) from a valid key in the same table, such as `[analysis] modee` or `mdoe`,
when ripr loads the config,
then the load fails and the error adds `did you mean `mode`?`, built only from
the parser's fixed key names; an unrelated key gets no suggestion. The
source-free summary keeps the hint only when it names a known key.
The source-free summary also keeps the parser's reason without file content
(#14441): an unknown key becomes `unknown key, expected one of ...` (the key
is dropped; the expected list is ripr's schema), and a grammar reason such as
`unclosed table, expected `]`` keeps its fixed wording only when every
backticked token is punctuation. Wrong-type and value lines never pass.
The reason is read only from the parser's own layout (an `invalid ripr.toml:
TOML parse error at line N, column M` header with no quoted text before it,
then the gutter, `N | ` excerpt and caret lines) and only when the message
after it is a single line; a key or value whose newline splits the message,
or a semantic diagnostic whose echoed value imitates that layout, keeps the
location alone.

Given schemas/config/ripr-toml.schema.json and the docs/CONFIGURATION.md
reference table,
then their keys, types, enums and integer floors equal what the parser accepts.
```

### Rejected closed-set values name the nearest accepted value (#14176)

```text
Given ripr.toml sets analysis.mode, an [oracles] strength, a [severity.*]
severity or a [languages] enabled entry to a value that is an accepted
spelling in another case, padded with whitespace, or one small edit away,
such as `mode = "Draft"` or `enabled = ["Rust"]`,
when ripr loads the config,
then the load still fails (values stay case-sensitive) and the error ends
with `(did you mean `draft`?)`, built only from that key's fixed accepted
values; an unrelated value such as `mode = "slow"` gets no suggestion, a
[severity.findings] value is never pointed at `off`, and the typed diagnostic
keeps the same span, rejected value and accepted-value list.
```

A rejected value that equals an accepted one once `_` or a space is read as
`-` names that accepted value before edit distance is consulted (#15481):

```text
Given ripr.toml sets [perl] producer = "perl_lsp", one edit from both
`perllsp` and `perl-lsp`,
when ripr loads the config,
then the error ends with `(did you mean `perl-lsp`?)`; `producer = "perlsp"`,
with no separator typed, still ends with `(did you mean `perllsp`?)`.
```

### Per-crate overrides (#2671)

```text
Given ripr.toml sets repo-wide severity and two [[overrides]] rows with
different finding severity for crates/alpha/** and crates/beta/**,
when check renders findings from those crates,
then each crate uses its override; unmatched paths keep the repo-wide value.

Given ripr.toml omits [[overrides]] or sets overrides = [],
when check renders the same findings,
then the output is identical to the repo-wide policy.

Given an [[overrides]] row names crate = "missing",
when load_for_root binds workspace packages,
then loading fails with a diagnostic that names the unknown crate and known
packages rather than silently ignoring the row.

Given one row selects crate = "alpha" and another selects a broader path glob,
when both match a file in that package,
then the crate-name selector wins.

Given two equally specific path rows set opposite snapshot_strength values,
when their document order is reversed,
then the later row wins and the check-artifact config identity changes.

Given ripr.toml at the workspace root names crate = "beta",
when load_for_root starts from crates/alpha,
then the sibling package binds instead of being reported unknown.

Given members = ["crates/*/plugins/*"] and crate = "parser",
when that nested package exists,
then the crate selector binds rather than failing as unknown.

Given crate = "alpha" and a nested workspace package under that directory,
when a file belongs to the nested package,
then the parent crate overlay does not apply.

Given --candidate-tree and a crate selector,
when the candidate tree's manifests are bound,
then a matching package name applies and an unknown name fails closed.
```

### Duplicate suppression declarations fail closed

```text
Given one suppression entry declares expires twice,
when either suppression loader reads the policy,
then the policy is rejected with the repeated and original declaration lines;
and an explicit --suppression-policy error names the supplied file.

Given the top-level schema_version header is declared twice,
when the policy is loaded,
then duplicate-header diagnostics name both declaration lines and loading fails.

Given two suppression entries reuse owner, reason, and expires field names
with distinct exact selectors,
when the policy is loaded,
then those field-name declarations remain valid;
and repeating an exact finding_id or (test, path) selector across entries still
fails under the separate exact-selector rule.
```

### Doctor makes config state inspectable

```text
Given ripr doctor runs for a workspace,
when repo config is loaded, missing, or malformed,
then doctor reports the config path or default state and never prints the
config source text.
```

### Implicit check names a closer config it skipped

```text
Given a Cargo workspace with ripr.toml at the workspace root and a different
ripr.toml in a member crate,
when ripr check runs from that member without --root,
then the workspace file still governs the run,
and stderr names both files and which one governed,
and `--root .` from that directory loads the closer file instead.
```

A directory that holds Rust sources inside a Cargo package and declares no
manifest of its own analyzes nothing as a root (#20825). `check`, `init` and
`doctor` do not offer it: the closer-config warnings of `check` and `init` drop
the `--root` route, and `doctor` and `init` recommend the root plain
`ripr check` resolves from there (by the same resolver). `doctor` reports its
checks for the selected directory, so it names the `ripr doctor --root` that
checks the recommended root. `init` still writes
`ripr.toml` where it was asked to and says that directory is not the analysis
root; `doctor` says when the recommended command does not load that file.
Without a verified Git top-level nothing is adopted. `status` given such a
directory prints its `ripr pilot` commands (when no repair gap is known, after
a pilot that analyzed nothing, and in the routed-to-check warning) and the
commands under `missing_commands` in `ripr status --json` for the root plain
`ripr check` resolves. The no-gap reason and each missing command's reason
name the `ripr status --root` that reads what they write. With a seam known
from artifacts left under such a directory and an artifact still missing,
status offers no next command and warns `selected_root_inside_cargo_package` with that same status command.
Commands status repeats from a recorded pilot or repair attempt, and
other commands, are not covered yet.

### Doctor enable tip produces a loadable configuration

```text
Given a workspace with detected source for a preview language whose adapter
is compiled into this binary and eligible for an enable tip (TypeScript and
Python; Perl never gets a tip), and that language is not enabled,
when ripr doctor runs,
then doctor prints one `[languages] enabled` snippet that keeps every language
already enabled, names only values `languages.enabled` accepts (JavaScript
maps to `typescript`), and names the enable step beside the recommended first
command;
and a workspace with no such language gets neither.
```

### Present dangling or unreadable config is not built-in defaults

```text
Given a workspace whose ripr.toml is a symlink to a missing file,
or a regular file whose lookup or read fails with a non-absence error,
when first-pr preflight or an agent-receipt config fingerprint runs,
then the config is present but unreadable,
and it is not described as using built-in defaults.
```

### A config link that leaves the repository is refused unread (#14310)

```text
Given a workspace whose ripr.toml is a symbolic link,
and the link resolves to a path outside the enclosing repository,
when check, diff, pilot or a structured-output route loads configuration,
then the run stops with one fixed refusal naming the entry and the repair,
and the target is not opened,
and neither the resolved path nor any target content is printed.
Given the same link resolving inside the repository,
then the configuration loads as a regular file would.
```

### Doctor checks the pytest the Python verify route runs (#13617)

```text
Given a Python root that is not unittest-only and has no project `.venv` or
`venv`,
when ripr doctor runs,
then doctor checks that PATH `python` (the interpreter of the printed
`python -m pytest` verify command) imports pytest, from a fresh private
empty directory with PYTHONSAFEPATH=1 and PYTHONPATH unset, without
starting pytest, so no checkout or temp-directory code is executed;

Given a project `.venv` or `venv` that statically lists pytest in
site-packages,
when ripr doctor runs,
then doctor reports a pass for that venv interpreter (the one the printed
verify command names) and does not probe PATH `python`;

Given a project venv whose site-packages statically lacks pytest,
when doctor reports the probe,
then it is a non-required failure that never changes the exit code and names
one install command for the venv interpreter, joined to the selected root and
shell-quoted: `uv pip install --python <venv python> pytest` when `uv.lock`
exists, otherwise `<venv python> -m pip install pytest`; the generic static
hint is suppressed so only one message is shown;

Given a project venv whose layout is not statically readable,
when doctor reports the probe,
then it is reported as not verified (a failure, never a pass).
```

The virtualenv is read statically and never executed. The printed verify
command names the project venv interpreter when one exists (RIPR-SPEC-0028,
#13801), and doctor now follows that same interpreter via static facts, so it
never executes an interpreter from the checkout.

### Doctor exit codes distinguish findings, usage errors, and clean runs (#5102)

```text
Given a workspace where a doctor check fails,
when ripr doctor completes its diagnosis (human or --json),
then the full report is written and doctor exits 3 via
CommandError::Decision, with stderr naming `doctor found issues`;

Given an invalid doctor invocation (for example `ripr doctor --bogus`),
when no check has run,
then doctor exits 2 via CommandError::Failure;

Given a workspace where every doctor check passes,
when ripr doctor runs,
then doctor exits 0.
```

Operational failures before a report exists stay exit 2.
`ripr help --json` projects this as the `doctor_findings` exit kind for
`cmd:doctor`.

The `git_head` diagnosis shares RIPR-SPEC-0084's HEAD discriminator. A quiet
failed lookup alone is not an unborn branch: corrupt packed/loose refs,
recursive ref cycles and inaccessible refs retain Git's reason and a repair
for the metadata or its read access. Doctor records a failed `git_head` check,
renders `!`, exits 3, and emits a `doctor_recovery` canonical action naming
`git_head`; it recommends neither a first commit nor a check command. A
genuine unborn branch retains the advisory and first-commit guidance, with
exit 0 when the other checks pass. An unanswered probe never claims unborn.

When `HEAD` resolves but RIPR-SPEC-0084's default-base search finds no
candidate (a depth-1 CI checkout that fetched only its own commit, a
repository whose branch is neither `main` nor `master` with no `origin/HEAD`),
a bare `ripr check` stops with that search's message. Doctor records an
advisory `git_default_base` check whose evidence ends with that same message,
keeps exit 0 when the other checks pass, and recommends a check with an
explicit base, bound to the diagnosed root, instead of a bare `ripr check`.
The command never carries a placeholder (#17363): it names a branch that shares
history with `HEAD` and lacks commits on it, from the same branch search as the
message above (the current branch's upstream first, else the branch lacking the
fewest commits of `HEAD` among all probed branches); else `--base HEAD~1` when `HEAD` has a parent; else, on the
first commit, `--base HEAD --worktree`, with a note that only uncommitted
tracked edits can be compared. A shallow clone, a set `analysis.base_ref`, or
an unanswered Git probe names no command and points to the repair in the check
above. The probe runs only after `HEAD` resolved, so an unanswered Git
never produces the advisory, and a failed prerequisite still outranks it.

When the repository is mid-merge, mid-rebase, mid-am, mid-cherry-pick or
mid-revert (Git's operation marker exists, or, under the reftable ref backend,
the root ref `CHERRY_PICK_HEAD` or `REVERT_HEAD` itself exists; a branch of
that name does not count), doctor records an
advisory `git_operation` check
naming the operation and its finish and abort commands, and keeps exit 0 when
the other checks pass. While conflict markers remain, `ripr check` quarantines
their regions, including regions a zero-context diff splits across hunks,
records the `unresolved_conflict_markers` limitation and exits 2 instead of
listing findings from rival source states. An unanswered Git probe never
produces the advisory.

With a resolved default base, doctor reports `git_base` and names the ref.
A shared ancestor with HEAD passes. If none is available, a shallow clone gets
the `git fetch --unshallow` and Actions `fetch-depth: 0` repairs. For unrelated
histories in a full clone, choose a `--base` on HEAD's history. These advisories
keep exit 0 when other checks pass. For an origin without a default-branch
pointer, doctor suggests `git remote set-head origin --auto`. Doctor leaves
fetching and ref changes to the user.

### Doctor separates analysis readiness from source-build prerequisites

```text
Given a Rust workspace whose selected toolchain is missing cargo or rustc, or
whose rustc is older than RIPR's build MSRV,
when ripr doctor runs with the default analysis profile,
then the cargo and rustc checks are reported as advisory, the report status is
pass, and doctor exits 0;
and a missing cargo discloses that evidence read from `cargo metadata` is
withheld.

Given the same workspace,
when ripr doctor runs with --profile source-build,
then the cargo and rustc checks fail, the report status is fail, and doctor
exits 3;
and a missing cargo or rustc names an install route on its own failing line;
and the run does not print the analysis-profile start-here packet, recovery
states, proof-rail note, or "Recommended first command: ripr check";
and enabled language runtimes are reported but do not decide that profile's
status.

Default human `ripr doctor` is a compact screen (≤24 physical lines) with
failures first and a `Fix:` line each; `-v`/`--verbose` restores the full
detail dump. `ripr doctor --json` remains the complete typed report. Compact
`--profile source-build` still reports enabled primary language runtimes as
advisory lines; optional extra tools stay behind verbose. Compact still
discloses a refused `[perl].executable` (not run) and names its
`RIPR_ALLOW_REPO_PERL_EXECUTABLE=1` recovery route. A failing `cargo_toml`
or required runtime does not recommend `ripr check`. The compact enablement
tip is one physical line and names `enabled = [...]` under `[languages]`,
not as same-line TOML. A tool probe that ran and then exited nonzero
(`git --version failed`) or timed out gets a `Fix:` that names repair of
the binary on PATH, not a missing-tool install; JSON evidence is
unchanged. Compact advisory lines spell control characters. Human path
and evidence text spell control characters so a newline-bearing root stays
within the line budget; JSON keeps the raw path. Verbose config failures
keep source-free parser reasons and the allowlisted misplaced-key hint.

Given a selected root with its own rustup toolchain selection,
when doctor probes cargo or rustc,
then the probe runs in the selected root rather than the caller's directory.

Given explicit compiler environment values and --profile source-build,
when doctor evaluates tool_rustc,
then RUSTC takes precedence over CARGO_BUILD_RUSTC and otherwise PATH rustc;
and a bare executable name uses PATH while a relative path containing a
separator resolves from the selected root, with spaces kept literally;
and a missing, malformed, below-minimum or failing selected compiler fails
without retrying a lower-priority compiler;
and an empty or non-Unicode selected value fails with its variable named;
and the bounded probe, no-auto-install policy and MSRV check remain in force.
The analysis profile keeps its existing PATH behavior. Cargo configuration
files, compiler wrappers and successful build qualification are outside this
prerequisite check. Non-Unicode overrides are conservatively refused, not a
claim to duplicate Cargo's invalid-Unicode fallback behavior.

Given a git root whose Cargo workspace lives in a subdirectory (for example
`rust/Cargo.toml` with `[workspace]` and no Cargo.toml at the git top level),
when ripr doctor runs from that git root,
then the cargo_toml check passes and names the nested manifest (Cargo.toml
found at rust/Cargo.toml via workspace root rust/);
and a root with Rust sources but no Cargo.toml, or an empty root under the
Rust-only default, still fails cargo_toml;
and doctor's selected --root is not rebound to the nested workspace;
and the bounded nested walk visits each level's entries in name order, so in a
tree with more directories than its cap, which manifests it sees (and so which
it names) depends on directory names, not on filesystem listing order
(#14230).

Given a git root with a TypeScript marker (`package.json` or `tsconfig.json`)
and a nested Cargo workspace (`rust/Cargo.toml`) and no Cargo.toml or `.rs`
files at the selected root,
when ripr doctor runs from that git root,
then the cargo_toml check stays required and passes naming the nested
manifest;
and a TypeScript-only or Python-only root with no nested or ancestor
Cargo.toml still skips cargo_toml;
and `[languages] enabled = ["typescript"]` still skips even when a nested
Cargo.toml exists;
and doctor's selected --root is not rebound;
and language detection remains a shallow root scan (the locator stays
cargo-only).

Given a root whose projects sit below the shallow marker scan (for example
`backend/Cargo.toml` and `frontend/package.json` with no marker at the root
or in `src/`) and a loaded `ripr.toml` whose `[languages] enabled` names
languages,
when ripr doctor runs with the human screen,
then the detected-languages line says where the scan looked and names the
languages the loaded ripr.toml enables, instead of "none detected" (#15195);
and with no ripr.toml the line and the JSON list rust when the cargo_toml
check credits a crate below the root, and the line says "none detected" when
nothing is credited (#21034);
and any detected language keeps the ordinary detected-languages line;
and the marker scan is unchanged.
```

### Literal artifact-root rule excludes no source sibling

Given the configured artifact root `build/cache*` exists without an ignore
rule, doctor's warning recommends `/build/cache\*/`. When that exact advice
is written to `.gitignore`, Git ignores `build/cache*/nested/a.json` and leaves
`build/cache1/user.rs` and `build/cache-other/user.rs` unignored; doctor then
reports the artifact root as ignored. The changed-scope disclosure recommends
the same escaped rule when it excluded a file under that root.

### Doctor advisories never block

Given a repository whose ignore rules do not cover the artifact root, or whose
index tracks an artifact root, or whose cache directory is unwritable, doctor
prints each advisory starting with `~ ` and exits with the status of its core
checks alone; only a failed core check or required runtime probe prints `!`
and exits 3.

### Doctor cache-writability probe depth (#6707)

Doctor's cache probe checks every directory a production cache writes
entries into, as listed by the caches' own constructors. For a sharded
cache it also probes subdirectory creation inside each existing per-key
directory (`sharded_dir/<key>`), because publication creates a generation
directory there. The file probe writes and syncs a small payload so a
volume with free inodes but no free blocks is reported. A probe whose
cleanup removal fails is reported instead of silently leaving
`.ripr-doctor-probe-*` residue. When the workspace root is missing,
doctor does not run the cache probe at all.
### Doctor refuses a checkout-local Perl exporter on PATH (#5349)

```text
Given a Perl checkout with `bin/perllsp` on a relative or checkout-local PATH,
when ripr doctor runs without RIPR_ALLOW_REPO_PERL_EXECUTABLE=1,
then doctor reports the exporter as refused (not run), states that the
resolved path is inside the analyzed checkout, and names the opt-in or
moving the exporter outside the repo as the next step;
and the exporter is never executed.
Given the same checkout with RIPR_ALLOW_REPO_PERL_EXECUTABLE=1, or an
exporter outside the root reached through a relative PATH entry,
when ripr doctor runs,
then the exporter is probed as before.
Given a refused `perl-ripr-facts` and a version-only `perllsp` outside
the root, when ripr doctor runs, then the report is the refusal, not
the incompatible hit.
Given a PATH candidate that cannot be canonicalized but whose
ancestor-resolved location lies inside the root, when ripr doctor
runs without the opt-in, then it is refused and never executed.
Given an approved exporter reached through a symlink, when ripr
doctor runs, then doctor executes the canonical target it judged,
not the symlink spelling.
```

## Test Mapping

- `crates/ripr/src/config/schema_parity_tests.rs` (#13682) pins nearest-key
  suggestions, the source-free summary allowlist, and schema/parser/docs parity.
- `crates/ripr/src/config/value_hint_tests.rs` (#14176) pins nearest-value
  suggestions for closed-set values, the unrelated-value and oversized-value
  negatives, and the unchanged typed diagnostic.

- `hostile_repos::doctor_distinguishes_healthy_and_unborn_heads`
- `hostile_repos::corrupt_packed_refs_without_base_is_not_reported_as_unborn`
- `hostile_repos::corrupt_loose_refs_without_base_are_not_reported_as_unborn`
- `hostile_repos::looping_ref_without_base_is_not_reported_as_unborn`
- `hostile_repos::unreadable_ref_without_base_is_not_reported_as_unborn`
- `output::doctor::tests::unborn_head_verdict_claims_nothing_when_the_probe_never_answered`
- `output::doctor::tests::unresolvable_default_base_is_advised_and_not_sent_to_bare_ripr_check`
- `output::doctor::tests::shallow_checkout_without_a_base_branch_is_advised`
- `output::doctor::tests::no_default_base_recommendation_names_explicit_base_bound_to_root`
- `generated_review_workflow::doctor_packet_refresh_and_first_check_preserve_physical_root_identity`

- `crates/ripr/src/analysis/diff/path/tests.rs::artifact_root_gitignore_entry_escapes_patterns_separately_from_paths`
  pins literal rule escaping and unchanged raw path spelling.
- `crates/ripr/src/cli/commands/doctor_tests.rs::ripr_artifact_tracking_untrack_names_only_indexed_roots`
  pins the `~ ` advisory mark on the tracked-artifacts warning.
- `crates/ripr/src/cli/commands/doctor_tests.rs::ripr_artifact_ignore_names_the_gitignore_entry`
  pins the `~ ` advisory mark on the not-ignored artifact-root warning.
- `crates/ripr/tests/chaos_interrupted_runs.rs::doctor_says_when_the_cache_cannot_be_written`
  pins the `~ ` advisory mark and successful exit for an unwritable cache.
- `crates/ripr/src/cli/commands/doctor_tests.rs::ripr_artifact_ignore_advice_covers_only_the_literal_root`
  feeds the actual advice to Git and distinguishes descendants from siblings
  (Unix-only literal-star filesystem fixture).
- `crates/ripr/src/analysis/pipeline/tests.rs::ripr_artifact_disclosure_escapes_gitignore_metacharacters`
  pins the second consumer's emitted literal rule.
- `crates/ripr/src/cli/commands/doctor_tests.rs::probe_creatable_dir_reports_a_directory_that_denies_creation`
  pins the directory-creation probe against a directory that denies it.
- `crates/ripr/src/cli/commands/doctor_tests.rs::cache_unwritable_reason_reports_existing_sharded_dir_denying_subdirectories`
  pins the probe on an existing sharded entry directory.
- `crates/ripr/src/cli/commands/doctor_tests.rs::cache_unwritable_reason_reports_key_dir_denying_subdirectories`
  pins the deepened probe inside an existing per-key directory.
  These three use a real filesystem deny. On Windows, a host where the
  `icacls (AD)` deny is not enforced for the test process (hosted runners
  so far) fails them with a named `NOT_ESTABLISHED` reason and the token's
  backup/restore privilege state, instead of passing (#9688).
- `crates/ripr/src/cli/commands/doctor_tests.rs::probe_creatable_dir_names_an_injected_creation_refusal`,
  `cache_unwritable_reason_routes_an_injected_sharded_dir_refusal` and
  `cache_unwritable_reason_routes_an_injected_key_dir_refusal` pin the same
  reason and routes with an injected `create_dir` refusal, so they run on
  every host, hosted Windows included, without an ACL.
- `crates/ripr/src/cli/commands/doctor_tests.rs::probe_removal_failure_is_reported_not_left_silent`
  pins probe-cleanup failures being reported rather than ignored.
- `crates/ripr/src/cli/commands/doctor_tests.rs::doctor_screen_skips_the_cache_probe_when_the_root_is_missing`
  pins that a missing workspace root is never cache-probed.
- `crates/ripr/src/analysis/seam_cache/generation_transition_tests.rs::production_entry_dirs_match_every_production_cache_constructor`
  pins doctor's probe list to the production cache constructors,
  including their subdirectory flags.

- `crates/ripr/tests/default_suppression_disclosure.rs` — real CLI explicit
  opt-in, unchanged full stdout, malformed-unused versus explicit refusal,
  analyzed-root/foreign-CWD/directory controls, and implicit-consumer note
  exclusion. Expected prose and finding paths are literal consumer values.

Current tests:

- `crates/ripr/tests/cli_smoke.rs::config_validate_does_not_consume_root_flag_as_a_path`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::rejects_duplicate_owner`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::rejects_duplicate_expiry`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::rejects_duplicate_header`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::valid_policy_preserves_fields`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::repeated_fields_in_distinct_entries_are_valid`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::every_supported_field_rejects_identical_duplicate`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::duplicate_error_names_both_lines_and_preserves_first_value`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::blank_value_cannot_be_repaired_by_duplicate`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::public_loaders_fail_closed_and_name_the_supplied_policy`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::duplicate_empty_optional_values_are_not_silently_replaced`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::supported_quoted_values_keep_delimiters_and_empty_metadata`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::unsupported_literal_values_and_quoted_keys_still_fail`
- `crates/ripr/src/output/suppressions_audit_controls_tests.rs::repeated_malformed_assignment_preserves_the_original_location`
- `crates/ripr/src/config.rs::tests::missing_config_uses_behavior_preserving_defaults`
- `crates/ripr/src/config.rs::tests::config_load_parse_error_strips_windows_verbatim_prefix`
- `crates/ripr/src/config.rs::tests::parse_error_hint_matches_discovery_after_the_broken_file_is_removed`
- `crates/ripr/src/config.rs::tests::unreadable_config_error_ends_with_a_recovery_line`
- `crates/ripr/tests/cli_smoke.rs::check_json_malformed_config_emits_redacted_refusal`
- `crates/ripr/tests/cli_smoke/candidate_config_recovery.rs::malformed_candidate_config_names_recovery_without_changing_json_refusal`
- `crates/ripr/tests/cli_smoke/candidate_config_recovery.rs::repaired_and_config_free_candidates_ignore_a_broken_worktree_config`
- `crates/ripr/tests/cli_smoke.rs::doctor_verbose_malformed_config_omits_the_loader_recovery_line`
- `crates/ripr/src/workspace_status/tests.rs::dangling_ripr_toml_symlink_is_present_not_built_in_defaults`
- `crates/ripr/src/app/python_repair_binding/tests.rs::dangling_ripr_toml_symlink_is_subject_config_not_defaults`
- `crates/ripr/src/app/python_repair_verification/python_repair_verification_semantics_tests.rs::dangling_ripr_toml_symlink_is_subject_config_not_defaults`
- `crates/ripr/src/output/first_pr/preflight/tests.rs::dangling_ripr_toml_symlink_is_present_not_built_in_defaults`
- `crates/ripr/src/output/first_pr/preflight/tests.rs::unreadable_regular_ripr_toml_is_present_not_ok`
- `crates/ripr/src/output/first_pr/preflight/tests.rs::fifo_ripr_toml_is_present_not_ok_and_does_not_block`
- `crates/ripr/src/cli/commands_agent_support/tests.rs::dangling_ripr_toml_symlink_is_present_not_built_in_defaults`
- `crates/ripr/src/cli/commands_agent_support/tests.rs::unreadable_ripr_toml_lookup_is_not_built_in_defaults`
- `crates/ripr/src/config.rs::tests::config_file_sets_core_operational_defaults`
- `crates/ripr/src/config.rs::tests::closer_config_is_skipped_when_the_analysis_root_is_the_workspace`
- `crates/ripr/src/config.rs::tests::closer_config_is_skipped_when_the_workspace_has_no_ripr_toml`
- `crates/ripr/src/config.rs::tests::closer_config_from_a_nested_source_dir_is_still_skipped`
- `crates/ripr/src/config.rs::tests::closer_config_is_skipped_when_the_files_have_identical_contents`
- `crates/ripr/src/config.rs::tests::closer_config_is_not_skipped_when_invocation_is_the_analysis_root`
- `crates/ripr/src/config.rs::tests::closer_config_is_not_skipped_when_only_the_workspace_has_ripr_toml`
- `crates/ripr/src/config.rs::tests::closer_config_is_not_skipped_when_the_member_file_is_a_symlink_to_the_workspace_file`
- `crates/ripr/src/config.rs::tests::closer_config_names_the_member_entry_when_it_is_a_symlink_to_a_different_file`
- `crates/ripr/src/config/tests.rs::config_link_leaving_the_repository_is_refused_before_it_is_read`
  pins the refusal for file, directory, named pipe, link chain and linked
  directory targets at root, ancestor and member entries (#14310, Unix).
- `crates/ripr/src/config/tests.rs::unresolvable_config_links_and_absent_entries_keep_their_contracts`
- `crates/ripr/src/config/tests.rs::config_link_inside_the_repository_still_loads`
- `crates/ripr/src/config/tests.rs::config_link_without_a_repository_marker_is_bounded_by_its_own_directory`
- `crates/ripr/tests/config_link_escape_refusal.rs::a_config_link_to_an_outside_file_is_refused_on_every_route`
- `crates/ripr/tests/config_link_escape_refusal.rs::a_config_link_inside_the_repository_still_loads_on_every_route`
- `crates/ripr/src/cli/commands/check_closer_config_warning_tests.rs::skipped_closer_config_warning_names_both_files_and_the_recovery_root`
- `crates/ripr/src/cli/commands/check_closer_config_warning_tests.rs::skipped_closer_config_warning_names_built_in_defaults_when_the_workspace_has_no_file`
- `crates/ripr/src/cli/commands/check_closer_config_warning_tests.rs::skipped_closer_config_warning_keeps_root_dot_when_the_invocation_path_has_an_apostrophe`
- `crates/ripr/src/cli/commands/check_closer_config_warning_tests.rs::skipped_closer_config_warning_stays_quiet_at_the_analysis_root`
- `crates/ripr/src/cli/commands/check_closer_config_warning_tests.rs::skipped_closer_config_warning_names_the_member_entry_when_it_is_a_symlink_to_a_different_file`
- `crates/ripr/tests/cli_smoke.rs::check_from_a_member_crate_warns_when_it_skips_the_closer_ripr_toml`
- `crates/ripr/src/config.rs::tests::explicit_cli_mode_wins_over_config_mode`
- `crates/ripr/src/config.rs::tests::config_mode_applies_when_cli_mode_is_not_explicit`
- `crates/ripr/src/config.rs::tests::malformed_or_unknown_config_is_actionable`
- `crates/ripr/tests/cli_smoke.rs::config_validate_hints_follow_the_parser_reason_not_source_text`
- `crates/ripr/src/config.rs::tests::config_rejects_unsafe_suppression_paths`
- `crates/ripr/src/config.rs::tests::relative_config_paths_reject_nul_before_filesystem_use`
- `crates/ripr/src/config.rs::tests::relative_config_paths_preserve_normalization_spaces_and_unicode`
- `crates/ripr/src/cli/commands/config_tests.rs::validate_rejects_a_nul_path_in_valid_toml`
- `crates/ripr/src/config/perl_executable_tests.rs::perl_executable_rejects_an_empty_path`
- `crates/ripr/src/config/perl_executable_tests.rs::perl_executable_rejects_nul_without_echoing_the_path`
- `crates/ripr/src/config/perl_executable_tests.rs::perl_executable_preserves_valid_paths_and_the_opt_in_boundary`
- `crates/ripr/src/cli/commands/config_tests.rs::validate_rejects_unusable_perl_executable_paths`
- `crates/ripr/src/config.rs::tests::oracle_policy_rewrites_configurable_oracle_strengths`
- `crates/ripr/src/lsp/config/tests.rs::repo_config_sets_defaults_when_initialization_options_are_missing`
- `crates/ripr/src/lsp/config/tests.rs::initialization_options_override_repo_config_defaults`
- `crates/ripr/src/lsp/config/tests.rs::pulled_settings_override_initialization_options_for_returned_keys`
- `crates/ripr/src/lsp/config/tests.rs::repository_reload_preserves_pulled_overrides`
- `crates/ripr/src/app/tests/rendering_contracts.rs::configured_finding_severity_applies_to_human_json_and_github`
- `crates/ripr/src/lsp/diagnostics/seam_diagnostic_tests.rs::configured_seam_severity_can_disable_a_class`
- `crates/ripr/tests/cli_smoke.rs::doctor_reports_missing_config_defaults`
- `crates/ripr/tests/cli_smoke.rs::doctor_exit_codes_distinguish_findings_usage_and_clean`
- `crates/ripr/src/cli/help_json/tests.rs::orchestrator_exit_contracts_match_the_implemented_mapping`
- `crates/ripr/src/cli/commands/doctor_tests.rs::doctor_human_projection_fails_for_missing_root`
- `crates/ripr/src/cli/commands/doctor_tests.rs::doctor_json_and_tool_failures_return_errors`
- `crates/ripr/tests/cli_smoke.rs::doctor_reports_loaded_config_path`
- `crates/ripr/tests/cli_smoke.rs::doctor_reports_malformed_config_error`
- `crates/ripr/src/output/doctor/tests.rs::old_workspace_compiler_is_advisory_for_analysis_and_fails_source_build`
- `crates/ripr/src/output/doctor/tests.rs::source_build_compiler_overrides_precede_path_without_shell_splitting`
- `crates/ripr/src/output/doctor/tests.rs::source_build_compiler_failure_never_borrows_a_healthy_fallback`
- `crates/ripr/src/output/doctor/tests.rs::source_build_compiler_empty_override_is_an_error_before_fallback`
- `crates/ripr/src/output/doctor/tests.rs::source_build_compiler_non_unicode_override_is_disclosed`
- `crates/ripr/tests/doctor_json_schema.rs::source_build_doctor_json_refuses_missing_explicit_compiler`
- `crates/ripr/src/output/doctor/tests.rs::rust_root_with_missing_cargo_discloses_verification_limitation`
- `crates/ripr/src/output/doctor/tests.rs::source_build_missing_toolchain_names_install_fix_and_keeps_other_failures`
- `crates/ripr/src/output/doctor/tests.rs::doctor_wait_failure_stays_off_the_source_build_install_route`
- `crates/ripr/src/output/doctor/tests.rs::nested_workspace_under_git_root_passes_cargo_toml`
- `crates/ripr/src/output/doctor/tests.rs::nested_package_under_git_root_passes_cargo_toml`
- `crates/ripr/src/output/doctor/tests.rs::cargo_toml_inside_target_does_not_pass`
- `crates/ripr/src/output/doctor/tests.rs::cargo_toml_inside_venv_does_not_pass`
- `crates/ripr/src/output/doctor/tests.rs::cargo_toml_inside_fixtures_does_not_pass`
- `crates/ripr/src/output/doctor/tests.rs::cargo_toml_inside_ripr_dir_does_not_pass`
- `crates/ripr/src/output/doctor/tests.rs::sibling_nested_workspaces_pass_naming_one`
- `crates/ripr/src/output/doctor/tests.rs::ancestor_workspace_from_member_src_passes_cargo_toml`
- `crates/ripr/src/output/doctor/tests.rs::ancestor_package_from_src_passes_cargo_toml`
- `crates/ripr/src/output/doctor/tests.rs::cargo_toml_walk_does_not_cross_the_git_top_level`
- `crates/ripr/src/output/doctor/tests.rs::nested_cargo_toml_walk_does_not_follow_directory_symlinks`
- `crates/ripr/src/output/doctor/tests.rs::nested_cargo_toml_walk_under_the_cap_is_name_ordered`
- `crates/ripr/tests/cli_smoke.rs::doctor_git_root_with_nested_workspace_passes_cargo_toml`
- `crates/ripr/src/output/doctor/tests.rs::polyglot_git_root_with_typescript_and_nested_workspace_keeps_cargo_toml_required`
- `crates/ripr/src/output/doctor/tests.rs::nested_workspace_does_not_override_rust_disabled_in_languages`
- `crates/ripr/src/cli/commands/doctor_tests.rs::detect_languages_stays_shallow_when_nested_rust_lives_under_typescript_root`
- `crates/ripr/tests/cli_smoke.rs::doctor_polyglot_git_root_with_typescript_passes_nested_cargo_toml`
- `crates/ripr/src/output/doctor/tests.rs::doctor_cargo_probe_uses_selected_root`
- `crates/ripr/src/output/doctor/tests.rs::a_missing_root_skips_root_bound_probes_instead_of_blaming_the_tools`
- `crates/ripr/src/output/doctor/tests.rs::a_file_root_is_not_reported_as_missing`
- `crates/ripr/src/output/doctor/tests.rs::a_directory_named_like_a_file_still_passes_root_directory`
- `crates/ripr/src/output/doctor/tests.rs::doctor_root_path_classify_follows_symlinks_and_splits_file_from_missing`
- `crates/ripr/src/output/doctor/tests.rs::an_unreadable_root_is_not_reported_as_missing`
- `crates/ripr/src/output/doctor/tests.rs::a_symlink_into_an_unreadable_directory_is_not_reported_as_a_file`
- `crates/ripr/src/output/doctor/tests.rs::doctor_root_path_recovery_guidance_does_not_borrow_sibling_wording`
- `crates/ripr/src/cli/commands/doctor_tests.rs::doctor_core_report_fails_closed_for_file_root`
- `crates/ripr/src/cli/commands/doctor_tests.rs::doctor_human_projection_fails_for_file_root`
- `crates/ripr/tests/cli_smoke.rs::doctor_file_root_is_not_reported_as_missing`
- `crates/ripr/src/cli/commands/doctor_tests.rs::source_build_profile_keeps_enabled_language_runtime_failure_advisory`
- `crates/ripr/src/cli/commands/doctor_tests.rs::required_runtime_failure_gets_a_fix_line`
- `crates/ripr/src/cli/commands/doctor_tests.rs::missing_primary_runtime_is_advisory_and_still_recommends_check`
- `crates/ripr/src/cli/commands/doctor_tests.rs::configured_primary_runtime_failure_stays_advisory`
- `crates/ripr/src/cli/commands/doctor_tests.rs::cargo_toml_failure_suppresses_check`
- `crates/ripr/src/cli/commands/doctor_tests.rs::compact_discloses_ignored_perl_executable`
- `crates/ripr/src/cli/commands/doctor_tests.rs::perl_path_exporter_refused_only_inside_root_without_opt_in`
  pins canonical-inside refusal, the opt-in boundary, and outside-root allowance (#5349).
- `crates/ripr/src/cli/commands/doctor_tests.rs::perl_path_exporter_refused_follows_symlink_into_root`
  pins symlink-into-root refusal by canonicalization (#5349, Unix).
- `crates/ripr/src/cli/commands/doctor_tests.rs::perl_exporter_lines_report_refused_hit_with_next_step`
  pins the refused report wording and next step (#5349).
- `crates/ripr/tests/cli_smoke.rs::doctor_refuses_repo_local_perl_exporter_on_relative_path`
  proves a checkout-local exporter on a relative PATH is not executed (no marker) (#5349).
- `crates/ripr/tests/cli_smoke.rs::doctor_runs_repo_local_perl_exporter_with_opt_in`
  proves the opt-in executes the same exporter as before (#5349).
- `crates/ripr/tests/cli_smoke.rs::doctor_runs_perl_exporter_outside_root_via_relative_path`
  proves a relative PATH entry outside the root still probes (#5349).
- `crates/ripr/tests/cli_smoke.rs::doctor_refuses_perl_exporter_symlinked_into_root`
  proves a PATH symlink into the root is refused and not executed (#5349, Unix).
- `crates/ripr/src/cli/commands/doctor_tests.rs::compact_screen_discloses_refused_perl_exporter`
  pins the refused exporter on the default (non-verbose) screen (#5349).
- `crates/ripr/src/cli/commands/doctor_tests.rs::perl_path_exporter_refused_unresolvable_symlink_ancestor_into_root`
  pins fail-closed ancestor resolution for an unresolvable candidate (#5349, Unix).
- `crates/ripr/tests/cli_smoke.rs::doctor_json_refuses_repo_local_perl_exporter`
  proves the `--json` refusal (state refused) and non-execution end to end (#5349).
- `crates/ripr/tests/cli_smoke.rs::doctor_refuses_repo_local_perl_exporter_on_default_screen`
  proves the default human screen surfaces the refusal without `--verbose` (#5349).
- `crates/ripr/tests/cli_smoke.rs::doctor_refused_perl_exporter_takes_precedence_over_incompatible`
  proves a refusal is not masked by an incompatible hit (#5349).
- `crates/ripr/src/cli/commands/doctor_tests.rs::compact_newline_root_stays_one_physical_line_per_entry`
- `crates/ripr/src/cli/commands/doctor_tests.rs::verbose_invalid_config_keeps_parser_reasons_without_source`
- `crates/ripr/src/config.rs::tests::config_error_display_keeps_misplaced_mode_hint_without_source`
- `crates/ripr/src/config.rs::tests::config_error_display_keeps_unclosed_table_reason`
- `crates/ripr/tests/cli_smoke.rs::doctor_newline_bearing_root_still_fits_one_screen`
- `crates/ripr/src/cli/commands/doctor_tests.rs::source_build_compact_reports_enabled_runtime_as_advisory`
- `crates/ripr/src/cli/commands/doctor_tests.rs::compact_hides_optional_non_primary_runtime`
- `crates/ripr/src/cli/commands/doctor_tests.rs::path_command_in_ignores_a_repo_local_prove_cmd`
- `crates/ripr/src/cli/commands/doctor_tests.rs::path_command_in_prefers_path_prove_over_repo_local_prove_cmd`
- `crates/ripr/src/cli/commands/doctor_tests.rs::path_command_in_windows_prefers_pathext_over_extensionless`
- `crates/ripr/src/cli/commands/doctor_tests.rs::is_cwd_path_entry_treats_empty_dot_and_backslash_dot_as_cwd`
- `crates/ripr/src/cli/commands/doctor_tests.rs::path_command_in_unix_prove_cmd_is_not_a_prove_binary`
- `crates/ripr/src/cli/commands/doctor_tests.rs::doctor_program_keeps_explicit_paths_and_skips_bare_names_off_path`
- `crates/ripr/tests/cli_smoke.rs::doctor_does_not_treat_a_repo_local_prove_cmd_as_path_prove`
- `crates/ripr/tests/cli_smoke.rs::doctor_reports_a_real_path_prove_despite_a_repo_local_prove_cmd`
- `crates/ripr/tests/cli_smoke.rs::doctor_discloses_missing_verification_tools_but_still_checks_manifest`
- `xtask/tests/ripr_public_guide_contract.rs::doctor_exit_code_guide_distinguishes_analysis_and_source_build`

Planned tests:

- fixture-backed config examples once SARIF and CI policy consume the config
  surface;
- extension smoke coverage for editor settings flowing through LSP session
  config.

## Implementation Mapping

Current implementation:

- `crates/ripr/src/analysis/diff/path.rs::artifact_root_gitignore_entry` owns
  literal Gitignore rule encoding. Its consumers are
  `crates/ripr/src/cli/commands/doctor.rs::ripr_artifact_ignore` for the doctor
  warning and
  `crates/ripr/src/analysis/pipeline.rs::ripr_artifact_disclosure` for the
  changed-scope disclosure. Neither consumer uses that encoder for Git argv
  or shell arguments.

- `crates/ripr/src/config.rs` owns config parsing, defaults, validation,
  presence (`config_entry_present` / `config_present_at_root`), skipped-closer
  detection after an implicit analysis-root rebind
  (`closer_config_skipped_by_analysis_root`), and precedence helpers.
  Workspace status and Python repair config-profile detection consume that
  presence rule instead of `Path::is_file`.
- `crates/ripr/src/cli/commands.rs` loads repo config for `check`, `explain`,
  and `context`, and reports config status through `doctor`.
- `crates/ripr/src/output/doctor.rs` projects missing cargo/rustc as analysis
  advisories or source-build failures with an install route. The `cargo_toml`
  check locates a selected-root, git-bounded ancestor, or nested Cargo.toml
  without rebinding doctor's `--root`. `rust_toolchain_scope` consults that
  locator so a polyglot git root with a TypeScript marker does not skip the
  check (#7506); `detect_languages` stays a shallow root scan.
- `crates/ripr/src/cli/commands/doctor.rs` prints start-here / first-command
  guidance for the analysis profile only.
- `crates/ripr/src/app.rs` provides config-aware orchestration for CLI and LSP
  adapters.
- `crates/ripr/src/lsp/config.rs` merges repo config with LSP initialization
  options.
- `crates/ripr/src/output/human.rs`, `crates/ripr/src/output/human/`,
  `crates/ripr/src/output/json/report.rs`, and
  `crates/ripr/src/output/github.rs` apply configured finding severity.
- `crates/ripr/src/output/suppressions.rs` owns suppression declaration parsing
  and both loaders: the configured path for badge reports and the explicit
  check policy. Declaration-line tracking is local to each pending entry;
  both loaders fail closed on parser violations, with explicit-path renaming.
- `ripr.toml.example` documents the supported v1 shape.

## Metrics

- `repository_config`
