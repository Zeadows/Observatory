import argparse
import csv
from pathlib import Path


def merge(output, inputs):
    header = None
    rows = []
    for path in inputs:
        with path.open(encoding="utf-8-sig", newline="") as stream:
            reader = csv.reader(stream)
            current = next(reader, None)
            if current is None or (header is not None and current != header):
                raise ValueError(f"Invalid or mismatched header in {path}")
            header = current
            rows.extend(reader)
    with output.open("w", encoding="utf-8", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(header)
        writer.writerows(rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    parser.add_argument("inputs", nargs="+", type=Path)
    args = parser.parse_args()
    try:
        merge(args.output, args.inputs)
    except (OSError, ValueError) as exc:
        parser.exit(1, f"{exc}\n")
