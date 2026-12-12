import csv
from decimal import Decimal
import sys


def total(path):
    with open(path, encoding="utf-8-sig", newline="") as stream:
        return sum(
            (Decimal(row["price"]) * int(row["quantity"]) for row in csv.DictReader(stream)),
            Decimal("0"),
        )


if __name__ == "__main__":
    print(f"{total(sys.argv[1]):.2f}")
