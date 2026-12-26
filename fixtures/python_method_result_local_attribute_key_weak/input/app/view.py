class Payload(dict):
    """A dict that also carries attributes."""


class View:
    def payload_for(self, status):
        out = Payload()
        out["code"] = 7
        out.code = 30
        return out
