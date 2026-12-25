class BaseClient:
    def __init__(self, timeout):
        self.timeout = timeout


class Client(BaseClient):
    def __init__(self, timeout=5, proxy=None):
        super().__init__(timeout)
        self.target = self._init_target(proxy)

    def _init_target(self, proxy):
        if proxy is None:
            return "direct"
        return proxy


class AsyncClient(BaseClient):
    def _init_target(self, proxy):
        return proxy
