class Swapped:
    def is_dir(self) -> bool:
        return True


Swapped.is_dir = lambda self: False
