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
