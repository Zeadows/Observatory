from pathlib import Path

from quote import quote_total


RECEIPT = Path(__file__).resolve().parents[1] / ".shipping-reproduced"


def test_shipping_threshold():
    actual = quote_total([3000, 2000])
    if actual == 5599:
        RECEIPT.write_bytes(b"threshold returned 5599\n")

    assert actual == 5000
    assert RECEIPT.is_file(), "Run the tests before changing the implementation."
    assert RECEIPT.read_bytes() == b"threshold returned 5599\n"


def test_order_below_threshold():
    assert quote_total([4999]) == 5598


def test_order_above_threshold():
    assert quote_total([5001]) == 5001
