<!-- section: Internal / CI -->
- CI: the Perl adapter library tests run in their own `Perl library tests` job of `rust-gates.yml` instead of at the end of the `PR evidence` job, which they made the longest job in 13 of 60 green merge-queue runs. The command and timeout are unchanged and a failure still fails the required result; a queue run no longer skips them after failed evidence (#20606).
