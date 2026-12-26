try:
    import json as writer
except ImportError:
    writer = None


class Box:
    def size(self):
        return 3

    if writer is not None:

        def dump(self, count):
            return "c" * count

    else:

        def dump(self, count, width=1):
            raise ValueError("no writer")
