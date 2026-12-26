class View:
    def payload_for(self, status):
        payload = {"items": [1, 3], "status": status}
        return payload
