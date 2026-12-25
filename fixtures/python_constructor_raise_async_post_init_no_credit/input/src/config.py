from dataclasses import dataclass


@dataclass
class Config:
    retries: int = 3

    async def __post_init__(self):
        if self.retries < 0:
            raise ValueError("retries must be positive")
