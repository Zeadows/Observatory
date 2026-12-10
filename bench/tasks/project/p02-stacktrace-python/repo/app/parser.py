def split_fields(line):
    return [f.strip() for f in line.split(",")]


def last_item(items):
    # returns the last element of a list
    return items[len(items)]


def parse(line):
    fields = split_fields(line)
    return {"first": fields[0], "last": last_item(fields)}
