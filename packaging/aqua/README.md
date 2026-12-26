# Local Aqua rehearsal for ripr v0.10.0

This rehearsal installs `EffortlessMetrics/ripr@v0.10.0` on Linux x86-64 with glibc.
It uses a private temporary directory and Aqua's local registry. The fixture exercises
the predicate analyzer in the released CLI. Aqua channel publication, Go support and
native execution on the other four archive targets remain open under #5557.

The [published assets](https://github.com/EffortlessMetrics/ripr/releases/expanded_assets/v0.10.0)
use the prefix `ripr-server-v0.10.0-`. The table gives the remainder of each archive
name, its literal executable member and the SHA-256 of the downloaded archive.
Each archive also contains the two licenses and `README-server.txt`.

| Archive suffix | Member | Archive SHA-256 |
| --- | --- | --- |
| `aarch64-apple-darwin.tar.gz` | `./ripr` | `9169efb390b45066be4971602d0721df7a00813a238ec90b3cc3f09da0d08b1d` |
| `aarch64-unknown-linux-gnu.tar.gz` | `./ripr` | `149f2108adb3394e70f9279560e17c9f0c3a83231dcb16fd612d3aac734585aa` |
| `x86_64-apple-darwin.tar.gz` | `./ripr` | `4752babc76c5c4e973a173cb66e5c84b9299e51462a28f7bf4d55169eb570cdf` |
| `x86_64-pc-windows-msvc.zip` | `ripr.exe` | `50c46aaa0f5246a3f222f4634d2f5f2ef7c2431b27bbf0686879dde3f29e1b24` |
| `x86_64-unknown-linux-gnu.tar.gz` | `./ripr` | `3a75096539009bbfca879de4b66aaf036004287a32348b7e224f90741255a742` |

Release `339699640` reports `immutable: false`. The literal digest below pins
the reviewed bytes. The cold install requires the source's raw `.sha256` sidecar,
matches it to the pinned digest and checks the exact Aqua lock entry before installation.
A missing sidecar, target or digest mismatch stops the rehearsal.

Run the block with Bash, Aqua 2.66.1, curl, jq and GNU coreutils. It removes its
temporary root on exit. The post-install check runs from a separate directory and
needs neither the product checkout nor a language toolchain.

```bash
(
set -eu
[ "$(uname -sm)" = 'Linux x86_64' ]
case "$(getconf GNU_LIBC_VERSION)" in 'glibc '*) ;; *) exit 1 ;; esac
[ "$(aqua --version)" = 'aqua version 2.66.1' ]
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
export AQUA_ROOT_DIR="$work/root" AQUA_CONFIG="$work/aqua.yaml"
export AQUA_POLICY_CONFIG="$work/policy.yaml"
cat > registry.yaml <<'YAML'
packages:
  - type: github_release
    repo_owner: EffortlessMetrics
    repo_name: ripr
    version_constraint: 'Version == "v0.10.0"'
    supported_envs: [linux/amd64]
    asset: ripr-server-{{.Version}}-x86_64-unknown-linux-gnu.tar.gz
    files:
      - name: ripr
        src: ripr
    checksum:
      enabled: true
      type: github_release
      asset: '{{.Asset}}.sha256'
      file_format: raw
      algorithm: sha256
YAML
cat > aqua.yaml <<'YAML'
registries:
  - name: rehearsal
    type: local
    path: registry.yaml
packages:
  - name: EffortlessMetrics/ripr@v0.10.0
    registry: rehearsal
checksum:
  enabled: true
  require_checksum: true
  supported_envs: [linux/amd64]
YAML
cat > policy.yaml <<'YAML'
registries:
  - name: rehearsal
    type: local
    path: registry.yaml
packages:
  - name: EffortlessMetrics/ripr
    registry: rehearsal
    version: 'Version == "v0.10.0"'
YAML
asset=ripr-server-v0.10.0-x86_64-unknown-linux-gnu.tar.gz
release=https://github.com/EffortlessMetrics/ripr/releases/download/v0.10.0
digest=$(curl -fsSL "$release/$asset.sha256")
[ "$digest" = 3a75096539009bbfca879de4b66aaf036004287a32348b7e224f90741255a742 ]
aqua update-checksum
id="github_release/github.com/EffortlessMetrics/ripr/v0.10.0/$asset"
jq -e --arg id "$id" --arg digest "$digest" '
  .checksums == [{id: $id, algorithm: "sha256", checksum: ($digest | ascii_upcase)}]
' aqua-checksums.json >/dev/null
aqua i ripr

payload=$(aqua which ripr)
case "$payload" in "$AQUA_ROOT_DIR"/*) ;; *) exit 1 ;; esac
printf '%s  %s\n' 9553dd1608a0c9486f38d6b156250b0c7847bb5f6df8d99633877e01d9d9fcc0 "$payload" | sha256sum -c -
[ "$(aqua exec -- ripr --version)" = 'ripr 0.10.0' ]
mkdir -p fixture/src foreign
printf '[package]\nname = "limits"\nversion = "0.1.0"\nedition = "2021"\n' >fixture/Cargo.toml
printf 'pub fn accepts(n: i32) -> bool { n >= 3 }\n' >fixture/src/lib.rs
(cd foreign && sh -ec 'aqua exec -- ripr check --root ../fixture --format repo-seams-json >seams.json')
jq -e 'any(.seams[]; .owner == "src/lib.rs::accepts" and .kind == "predicate_boundary" and .expression == "n >= 3")' foreign/seams.json
)
```
