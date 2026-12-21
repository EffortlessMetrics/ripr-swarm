<!-- section: Internal / CI -->
- `.github/workflows/focused-tests.yml` installs the build compiler through
  the reviewed pinned toolchain action, and the compiler-setup contract now
  rejects a workflow that installs a toolchain with a raw rustup run block,
  so every compiler setup stays in the owned-build inventory (#18716).
