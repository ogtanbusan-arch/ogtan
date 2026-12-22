"""Practice task: mask the middle digit group of Korean mobile numbers."""

import re

_MOBILE = re.compile(
    r"(?<![0-9])"
    r"(?P<head>01[016789][- ]?)"
    r"(?P<middle>[0-9]{3,4})"
    r"(?P<tail>[- ]?[0-9]{4})"
    r"(?![0-9])"
)


def mask_phone(text: str) -> str:
    """Return text with the middle group of every mobile number replaced by `*`."""
    if not isinstance(text, str):
        raise TypeError(f"text must be str, not {type(text).__name__}")
    return _MOBILE.sub(lambda m: m["head"] + "*" * len(m["middle"]) + m["tail"], text)
