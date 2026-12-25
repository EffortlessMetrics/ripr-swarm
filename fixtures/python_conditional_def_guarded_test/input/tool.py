import sys

if sys.platform == "win32":

    def drive(path):
        return path[:1]
