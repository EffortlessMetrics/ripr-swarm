class Parameter:
    def __init__(self, decls):
        self.name = self._parse_decls(decls)

    def _parse_decls(self, decls):
        raise NotImplementedError


class Option(Parameter):
    def __init__(self, decls, prompt=None):
        super().__init__(decls)
        self.prompt = prompt

    def _parse_decls(self, decls):
        return decls[0].lstrip("-")
