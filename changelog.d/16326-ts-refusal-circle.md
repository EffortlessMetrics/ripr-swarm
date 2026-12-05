<!-- section: Fixed -->
- TypeScript preview findings with no ready repair packet no longer send `ripr check` and `ripr agent repair` in a circle: check names the packet state instead of "no gap ID", and agent repair explains a `probe:` finding id and no longer points at a gap, test node or verify command check never prints (#16326).
