class Response(dict):
    def __init__(self, status):
        super().__init__()
        self.status_code = status


class View:
    max_age = 30

    def patch_cache_headers(self, response):
        cacheable = response.status_code in (200,) and self.max_age
        if cacheable:
            response["Cache-Control"] = f"public, max-age={self.max_age}"
        else:
            response["Cache-Control"] = "no-store"
        return response
