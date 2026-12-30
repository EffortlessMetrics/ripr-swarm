# ripr

This package installs the native **ripr** command from npm. `ripr` is a static
check for code changes: does your test suite notice if the behavior in a diff
were wrong? It analyzes Rust, with TypeScript/JavaScript and Python analysis in
preview. The analysis is in the native program; this package only starts it.
It is not the VS Code extension.

> **Release status: alpha, Linux x86-64 only.** The packages published on npm
> are alpha prereleases for Linux x86-64 with glibc. On macOS,
> Windows, ARM64 and musl/Alpine use the GitHub release archive or
> `cargo install ripr`.
>
> The launcher needs the native package for your platform at the same
> exact version. Check that `@effortlessmetrics/ripr-<platform>` exists on npm
> for the version you install; where it does not, the launcher fails closed and
> the GitHub release archive is the prebuilt route.

The intended installed command is:

```bash
npm install --save-dev --save-exact @effortlessmetrics/ripr
npm exec -- ripr check
```

`ripr check` picks the branch or commit to compare with and names it in its
output. Add `--base <ref>` to choose another one.

To inspect a TypeScript finding from a fresh POSIX shell in another directory,
set `project` to the absolute path of the project where the exact
`@effortlessmetrics/ripr` dependency is already installed. Start with
`npm exec --offline --prefix "$project" --`, then add a space and copy only
the complete `ripr explain` command printed by `ripr check`. Keep the quoted
arguments, root, diff selection, mode and finding ID as printed.
If the printed command includes `--diff -`, supply the same original diff on
stdin. For example, append `< "$saved_diff"`, where `saved_diff` is the path
to a saved copy of that diff.

The launcher selects one exact-version, platform-specific package and starts its
native executable. It does not run lifecycle installation scripts, download a
binary from GitHub, compile Rust, invoke a shell, or fall back to an unrelated
`ripr` on `PATH`.

When native package resolution fails, the launcher names the exact version,
retains the underlying reason, and advises reinstalling with optional dependencies
enabled. This also covers corrupt metadata, missing manifests, and broken exports
targets: a missing module alone does not establish that the package directory is
absent. Resolution errors go to stderr and exit with status 1.

If the matching native package resolves but its executable is missing or empty, the
launcher names that package, version, and executable path. Restore the
file from that native package's matching tarball, or reinstall the same exact
launcher version in its owning npm environment with optional dependencies enabled.
An unsupported platform or Linux libc still fails closed; reinstalling the same
version does not add a payload for an unsupported target.

On POSIX, a native file without executable permissions also names its package,
exact version, and executable path. Restore that file from the matching native
package tarball with executable permissions preserved, or reinstall the same
exact launcher version in its owning npm environment with optional dependencies
enabled. The launcher does not change the file's permissions itself.

If direct resolution of the packaged `lib/launcher.cjs` raises Node's
`MODULE_NOT_FOUND`, the command retains that reason and advises restoring the file
from the matching package tarball or reinstalling the same exact launcher version
in its owning npm environment. This advice names the canonical, usable exact
version from readable package metadata. When this recovery branch is reached
without usable metadata, the command tells you to use the exact version selected
for that installation.
It never guesses a newer version or uses the current directory's package.
Other resolution errors and errors inside an existing library retain their own
reason without this restoration hint.

Packages for Linux glibc ARM64, macOS x64/ARM64 and Windows x64 MSVC are built
and tested but not published yet. Public support begins only after the
corresponding native payload and installed-product qualification is accepted.

Report problems in
[GitHub issues](https://github.com/EffortlessMetrics/ripr-swarm/issues), where
ripr is developed. Released source is in
[`EffortlessMetrics/ripr`](https://github.com/EffortlessMetrics/ripr).

The product is licensed under MIT OR Apache-2.0.
