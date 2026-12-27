<!-- section: Fixed -->
- Python: a conftest or test module that writes through a dotted import (`import p.m` then `p.m.Account.__init__ = _init`) now counts as code that may replace the owner, as `import p` then `p.x = ...` already did, so a test it reaches is no longer credited from the replaced code (#21435).
