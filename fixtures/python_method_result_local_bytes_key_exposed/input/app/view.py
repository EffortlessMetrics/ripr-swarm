class View:
    def payload_for(self, status):
        out = {"code": 7}
        out[b"code"] = 30
        return out
