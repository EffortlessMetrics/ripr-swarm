<!-- section: Fixed -->
- Editor: under the default actionable profile, a file whose only changed
  behavior is a withheld `*_unknown` finding now carries the passive
  "not shown under the actionable profile" hint, so it no longer reads clean
  while `ripr check` leads with that finding. The finding itself stays
  unpublished (#17414).
