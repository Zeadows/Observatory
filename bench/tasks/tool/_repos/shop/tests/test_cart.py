from shop.cart import apply_discount


def test_discount():
    assert apply_discount(100, 10) == 90
