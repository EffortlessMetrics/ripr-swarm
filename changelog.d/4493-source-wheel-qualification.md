<!-- section: Internal / CI -->
- The public PyPI and npm prerelease checks share a read-only Linux wheel
  producer at the caller's commit. Both verify the installed CLI's full
  source identity and keep the private swarm checks separate (#4493).
