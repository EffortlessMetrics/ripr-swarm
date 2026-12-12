<!-- section: Fixed -->
- The `ripr init --agents` instruction block, `docs/AGENT_QUICKSTART.md`
  and `ripr --help` no longer contradict each other about committing: the
  check loop reads the source change uncommitted, and only the optional
  `ripr repair` needs it committed first (#17339).
