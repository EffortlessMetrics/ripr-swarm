class Response:
    def __init__(self, status_code):
        self.status_code = status_code

    @property
    def is_redirect(self):
        return self.status_code in (301, 302, 303, 307, 308)
