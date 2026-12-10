from reservations import reserve_one


def reserve(stock, lines):
    for sku, quantity in lines:
        reserve_one(stock, sku, quantity)
