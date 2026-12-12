from pkg import matrix


class Fake:
    def delta(self, a, b):
        return 3


def spread(matrix, a, b):
    return matrix.delta(a, b)
