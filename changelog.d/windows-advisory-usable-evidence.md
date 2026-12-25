<!-- section: Internal / CI -->
- The nightly Windows Advisory lane's file-policy step runs its facade from a
  copy of the test executable, with deadlines that cover its own Cargo
  builds, so the step no longer fails on a relink of the running executable
  or on a 20-minute wrapper (#12668).
