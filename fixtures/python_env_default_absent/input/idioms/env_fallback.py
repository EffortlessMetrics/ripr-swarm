import os


def cache_dir():
    return os.environ.get("CACHE_DIR", "/var/cache")
