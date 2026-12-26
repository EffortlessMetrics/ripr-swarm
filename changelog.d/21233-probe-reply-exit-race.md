<!-- section: Internal / CI -->
- The setup-probe test for a peer that replies and exits at once accepts
  either order of reply and exit; it had required the reply first and failed
  one merge group on 2026-12-25. A new Unix test with a peer that stays up pins
  the "handshake complete" note and that the peer is really terminated
  (#21576, #21233).
