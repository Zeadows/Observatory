import argparse
from datetime import datetime
from pathlib import Path
import struct


def exif_date(path):
    data = path.read_bytes()
    if not data.startswith(b"\xff\xd8"):
        return None
    offset = 2
    while data[offset:offset + 1] == b"\xff":
        marker = data[offset + 1]
        if marker in (0xDA, 0xD9):
            break
        size = int.from_bytes(data[offset + 2:offset + 4], "big")
        if size < 2:
            break
        segment = data[offset + 4:offset + 2 + size]
        offset += 2 + size
        if marker != 0xE1 or not segment.startswith(b"Exif\0\0"):
            continue
        tiff = segment[6:]
        byte_order = {b"II": "<", b"MM": ">"}.get(tiff[:2])
        if byte_order is None:
            continue

        def read(fmt, start):
            return struct.unpack_from(byte_order + fmt, tiff, start)

        def entries(start):
            count, = read("H", start)
            for i in range(count):
                yield read("HHII", start + 2 + 12 * i)

        try:
            magic, first = read("HI", 2)
            if magic != 42:
                continue
            exif = next(value for tag, _, _, value in entries(first) if tag == 0x8769)
            raw = next(tiff[value:value + count] for tag, kind, count, value in entries(exif)
                       if tag == 0x9003 and kind == 2 and count > 4)
            return datetime.strptime(raw.rstrip(b"\0").decode("ascii"), "%Y:%m:%d %H:%M:%S")
        except (struct.error, StopIteration, ValueError):
            continue
    return None


def rename_photos(folder):
    for path in sorted(folder.iterdir()):
        if not path.is_file() or path.suffix.lower() not in {".jpg", ".jpeg"}:
            continue
        taken = exif_date(path) or datetime.fromtimestamp(path.stat().st_mtime)
        stem = taken.strftime("%Y-%m-%d_%H-%M-%S")
        target = path.with_name(stem + path.suffix)
        suffix = 2
        while target != path and target.exists():
            target = path.with_name(f"{stem}_{suffix}{path.suffix}")
            suffix += 1
        if target != path:
            path.rename(target)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    rename_photos(parser.parse_args().folder)
