def render(rows):
    return "\n".join(f"{name}: {quantity}" for name, quantity in rows)
