import sys


def main(count=None):
    count = len(sys.argv) if count is None else count
    return count * 3
