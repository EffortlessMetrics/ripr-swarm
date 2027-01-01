class Version:
    def __init__(self, prerelease=None):
        self.prerelease = prerelease

    @staticmethod
    def _increment_prerelease(token, prerelease):
        if prerelease is None:
            return token + ".2"
        return prerelease + ".1"

    def bump_prerelease(self, token="rc"):
        cls = type(self)
        return cls(cls._increment_prerelease(token, self.prerelease))
