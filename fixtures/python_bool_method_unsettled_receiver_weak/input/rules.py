class Fake:
    def __init__(self, at):
        self.at = at

    def is_dir(self) -> bool:
        return self.at == "/"


class Swapped:
    def is_dir(self) -> bool:
        return True


Swapped.is_dir = lambda self: False


class Workspace:
    def is_dir(self) -> bool:
        return True


class Other:
    def is_dir(self) -> bool:
        return True


class Reborn:
    def is_dir(self) -> bool:
        return True


def _new(cls):
    return Other()


Reborn.__new__ = _new
