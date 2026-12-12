<!-- section: Fixed -->
- Python: a changed `if` condition that adds no new name (`if pos >= len(doc):` -> `if pos >= len(doc) and doc:`) no longer reads `exposed` because a test asserts a field or local named like one of the owner's parameters (`e.doc` for `self.doc = doc`). Those names are inputs, not evidence of which branch ran (#17434).
