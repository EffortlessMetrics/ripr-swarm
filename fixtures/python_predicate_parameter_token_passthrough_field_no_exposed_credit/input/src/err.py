class DecodeError(ValueError):
    def __init__(self, msg, doc, pos):
        if pos >= len(doc) and doc:
            where = "end of document"
        else:
            where = f"column {pos + 1}"
        ValueError.__init__(self, f"{msg} (at {where})")
        self.doc = doc
        self.pos = pos
