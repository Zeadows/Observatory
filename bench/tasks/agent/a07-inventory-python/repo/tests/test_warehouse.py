import pytest

from warehouse import reserve


def test_failed_batch_keeps_original_stock():
    stock = {"pen": 3, "paper": 1}
    with pytest.raises(ValueError):
        reserve(stock, [("pen", 2), ("paper", 2)])
    assert stock == {"pen": 3, "paper": 1}


def test_repeated_items_share_available_stock():
    stock = {"pen": 3}
    with pytest.raises(ValueError):
        reserve(stock, [("pen", 2), ("pen", 2)])
    assert stock == {"pen": 3}
    reserve(stock, [("pen", 2), ("pen", 1)])
    assert stock == {"pen": 0}


@pytest.mark.parametrize("line", [("missing", 1), ("pen", 0), ("pen", -1)])
def test_invalid_lines_are_rejected(line):
    stock = {"pen": 3}
    with pytest.raises(ValueError):
        reserve(stock, [line])
    assert stock == {"pen": 3}


def test_empty_batch_is_a_noop():
    stock = {"pen": 3}
    reserve(stock, [])
    assert stock == {"pen": 3}
