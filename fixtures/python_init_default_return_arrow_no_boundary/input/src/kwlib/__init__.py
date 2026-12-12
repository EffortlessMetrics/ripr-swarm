class Lock:
    def __init__(self, *, fast: bool = True) -> None:
        self.yields = not fast
