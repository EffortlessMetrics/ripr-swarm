class Version:
    def __init__(self, patch, pre=None):
        self.patch = patch
        self.pre = pre

    def __eq__(self, other):
        return (self.patch, self.pre) == (other.patch, other.pre)

    def bump_pre(self, token):
        if token == "":
            pre = "0"
        else:
            pre = token + ".1"
        return Version(self.patch, pre)
