import pytest
from mask import mask_phone


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("010-1234-5678", "010-****-5678"),
        ("01012345678", "010****5678"),
        ("011-123-4567", "011-***-4567"),
    ],
)
def test_masks_middle_group(text: str, expected: str) -> None:
    assert mask_phone(text) == expected


def test_masks_every_number_in_text() -> None:
    assert mask_phone("a 010-1234-5678, 01012345678") == "a 010-****-5678, 010****5678"


@pytest.mark.parametrize("prefix", ["010", "011", "016", "017", "018", "019"])
@pytest.mark.parametrize("separator", ["-", " ", ""])
def test_prefixes_and_separators(prefix: str, separator: str) -> None:
    text = separator.join([prefix, "1234", "5678"])
    expected = separator.join([prefix, "****", "5678"])
    assert mask_phone(text) == expected


@pytest.mark.parametrize(
    "text",
    [
        "901012345678",
        "010123456789",
        "012-1234-5678",
        "010.1234.5678",
        "010  1234  5678",
        "no phone number here",
        "",
    ],
)
def test_leaves_other_text_unchanged(text: str) -> None:
    assert mask_phone(text) == text


@pytest.mark.parametrize("value", [None, 1012345678, b"010-1234-5678", ["010-1234-5678"]])
def test_non_str_raises_type_error(value: object) -> None:
    with pytest.raises(TypeError):
        mask_phone(value)
