class View:
    def headers_for(self, status):
        headers = {"Content-Type": "text/plain"}
        if status >= 500:
            headers["Cache-Control"] = "no-store"
        else:
            headers["Cache-Control"] = "public"
        headers["Cache-Control"] = "private"
        return headers
