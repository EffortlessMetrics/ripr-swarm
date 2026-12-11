class StatusView:
    def __init__(self, healthy):
        self.healthy = healthy

    def get(self, request):
        status_code = 200 if self.healthy else 503
        return {"status": status_code}
