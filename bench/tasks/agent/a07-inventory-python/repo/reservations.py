def reserve_one(stock, sku, quantity):
    if stock.get(sku, 0) < quantity:
        raise ValueError(f"not enough {sku}")
    stock[sku] -= quantity
