"""Gate-only input boundary for the independently built Go port policy probe."""
import json
import math
from pathlib import Path
import subprocess
import sys

LIMIT = 1 << 20
INVALID = b'{"error":"invalid_request"}\n'
RESERVED = {"operation", "input", "mode", "ports", "host", "guest"}


def members(pairs):
    result = {}
    for key, value in pairs:
        folded = key.replace("ſ", "s").replace("K", "k")
        if folded.isascii() and folded.lower() in RESERVED and key != folded.lower():
            raise ValueError("noncanonical member")
        if key in result:
            raise ValueError("duplicate member")
        result[key] = value
    return result


def number(text):
    if not math.isfinite(float(text)):
        raise ValueError("number out of range")
    return None  # Only the original bytes are forwarded.


def check_strings(value, depth=0):
    if isinstance(value, (dict, list)):
        if depth >= 127:
            raise ValueError("nesting limit")
        if isinstance(value, dict):
            for key in value:
                key.encode("utf-8")
            children = value.values()
        else:
            children = value
        for child in children:
            check_strings(child, depth + 1)
    elif isinstance(value, str):
        value.encode("utf-8")


def valid(line):
    try:
        value = json.loads(line.decode("utf-8"), object_pairs_hook=members,
                           parse_float=number, parse_int=number, parse_constant=number)
        check_strings(value)
    except (ValueError, RecursionError):
        return False
    return True


def main():
    oracle = Path(sys.argv[1]).resolve(strict=True)
    source = sys.stdin.buffer
    dest = sys.stdout.buffer
    while line := source.readline(LIMIT):
        if len(line) == LIMIT and not line.endswith(b"\n"):
            while line and not line.endswith(b"\n"):
                line = source.readline(LIMIT)
            dest.write(INVALID)
        elif not valid(line):
            dest.write(INVALID)
        else:
            # A refusal never reaches the pinned implementation. Its exit status
            # and streams for admitted inputs remain visible to the outer checker.
            reply = subprocess.run([oracle], input=line, stdout=subprocess.PIPE, check=True)
            dest.write(reply.stdout)
        dest.flush()


if __name__ == "__main__":
    main()
