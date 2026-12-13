import argparse
import csv
from decimal import Decimal, InvalidOperation
from pathlib import Path


def total(path, category=None):
    amount_due = Decimal("0")
    with open(path, encoding="utf-8-sig", newline="") as stream:
        for row in csv.DictReader(stream):
            amount = Decimal(row["amount"])
            if not amount.is_finite():
                raise ValueError(f"Invalid amount: {row['amount']}")
            if category is None or row["category"] == category:
                amount_due += amount
    return amount_due


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("receipts", type=Path)
    parser.add_argument("--category")
    args = parser.parse_args()
    try:
        print(f"{total(args.receipts, args.category):.2f}")
    except (OSError, KeyError, ValueError, InvalidOperation) as exc:
        parser.exit(1, f"{exc}\n")


if __name__ == "__main__":
    main()
