class Chain:
    @classmethod
    def run(cls):
        result = cls._a()
        return result

    @classmethod
    def _a(cls):
        return cls._b()

    @classmethod
    def _b(cls):
        return cls._c()

    @classmethod
    def _c(cls):
        return cls._d()

    @classmethod
    def _d(cls):
        return cls._e()

    @classmethod
    def _e(cls):
        return cls._f()

    @classmethod
    def _f(cls):
        return 6
