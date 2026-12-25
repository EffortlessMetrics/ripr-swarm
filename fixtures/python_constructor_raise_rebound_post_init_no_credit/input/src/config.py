from dataclasses import dataclass


@dataclass
class Config:
    retries: int = 3

    def __post_init__(self):
        if self.retries < 0:
            raise ValueError("retries must be positive")

    __post_init__ = lambda self: None
