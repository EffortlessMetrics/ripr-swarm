class Version:
    def __init__(self, patch, pre=None):
        self.patch = patch
        self.pre = pre

    def __eq__(self, other):
        return (self.patch, self.pre) == (other.patch, other.pre)

    def bump_pre(self, token):
        return Version(self.patch, "2")


class Legacy:
    def __init__(self, inner):
        self.inner = inner

    def bump_pre(self, token):
        return Version(9, "1")
