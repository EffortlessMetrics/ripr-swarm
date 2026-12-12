class Other:
    def is_dir(self) -> bool:
        return True


class Reborn:
    def is_dir(self) -> bool:
        return True


def _new(cls):
    return Other()


Reborn.__new__ = _new
