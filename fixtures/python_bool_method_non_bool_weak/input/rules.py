class P:
    def __init__(self, at):
        self.at = at

    def is_dir(self):
        return self.at and self.at.endswith("/")
