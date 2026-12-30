class Addr:
    def __init__(self, host, port=None):
        self.host = host
        self.port = port

    def authority(self):
        out = self.host
        if self.port is not None and self.port != 80:
            out += ":" + str(self.port)
        return out
