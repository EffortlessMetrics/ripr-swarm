import sqlite3


def pytest_configure(config):
    real_connect = sqlite3.connect

    def logging_connect(*args, **kwargs):
        return real_connect(*args, **kwargs)

    sqlite3.connect = logging_connect
