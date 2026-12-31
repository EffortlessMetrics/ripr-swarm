<!-- section: Changed -->
- `ripr check` on a large Python project is faster: steps that read the same files now share one parse of each file instead of parsing it again on another core. A check keeps at most 32 MB of source parsed this way. No finding changes (#20592).
