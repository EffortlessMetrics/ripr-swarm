<!-- section: Internal / CI -->
- Add an in-memory skeleton of the xtask verification-allocation shadow runner:
  it records verification-allocation recommendations in a volatile journal
  before the manifest's full verification command runs, and keeps both in one
  receipt. It is not yet wired into any command, does not persist, and makes no
  savings or admission claim (#4705).
