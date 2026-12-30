try:
    import json as writer
except ImportError:
    writer = None


class Box:
    def size(self):
        return 3

    if writer is not None:

        def dump(self, count):
            return "a" * count

    else:

        def dump(self, count, width=2):
            raise ValueError("no writer")
