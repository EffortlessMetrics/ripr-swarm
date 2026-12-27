from dataclasses import dataclass, field


@dataclass
class Version:
    patch: int
    pre: str = field(default="", compare=False)

    def bump_pre(self, token="rc"):
        return Version(self.patch, token + ".2")
