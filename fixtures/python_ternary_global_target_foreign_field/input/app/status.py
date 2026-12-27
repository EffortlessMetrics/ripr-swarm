code = 0


def refresh(ok):
    global code
    code = 200 if ok else 503


class Response:
    def __init__(self, code):
        self.code = code
