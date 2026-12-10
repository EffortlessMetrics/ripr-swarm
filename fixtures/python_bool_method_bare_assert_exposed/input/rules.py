class P:
    def __init__(self, at):
        self.at = at

    def is_dir(self) -> bool:
        return self.at.endswith("/")
