def pytest_configure(config):
    import sqlite3

    config.connect = sqlite3.connect = None
