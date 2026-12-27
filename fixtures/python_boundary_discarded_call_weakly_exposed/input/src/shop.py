class Cache:
    def __init__(self, maxsize):
        self.maxsize = maxsize

    def expire(self, now, deadline):
        if now <= deadline:
            return []
        return ["expired"]
