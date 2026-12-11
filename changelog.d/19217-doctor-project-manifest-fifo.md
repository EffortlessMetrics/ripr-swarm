<!-- section: Fixed -->
- `ripr doctor` no longer hangs when the repository root has a FIFO at `pyproject.toml` or `package.json`. The two project manifests it reads to explain an ignored ripr setting are now read only when they are regular files, so a planted FIFO reads as an unreadable manifest and the doctor finishes (#19217).
