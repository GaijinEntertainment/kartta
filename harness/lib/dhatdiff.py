#!/usr/bin/env -S python3 -I
"""Compare two dhat profiles by the bytes live at the global peak, grouped by the first kartta frame of each site.

usage: harness time dhat <base.json> <head.json> [rows=15]

The profiles come from the `dhat` bin with DHAT_OUT set (see dumpcache.py --bin dhat --print-bin).
"""

import json
import re
import sys
from collections import Counter


def by_frame(path):
    with open(path, encoding="utf-8") as handle:
        data = json.load(handle)
    frames = data["ftbl"]
    totals = Counter()
    for point in data["pps"]:
        label = "?"
        for index in point["fs"]:
            frame = frames[index]
            if "kartta" in frame and "alloc" not in frame.split(":")[1 if ":" in frame else 0]:
                label = re.sub(r"^(\[\d+\]: )?0x[0-9a-f]+: ", "", frame)
                label = re.sub(r" \(.*/crates/", " (", label)
                label = re.sub(r":\d+:\d+\)$", ")", label)
                break
        totals[label] += point["gb"]
    return totals


def main():
    if len(sys.argv) < 3 or sys.argv[1] in ("-h", "--help"):
        raise SystemExit(__doc__)
    base, head = by_frame(sys.argv[1]), by_frame(sys.argv[2])
    rows = int(sys.argv[3]) if len(sys.argv) > 3 else 15
    print("base bytes at the peak", sum(base.values()), "head", sum(head.values()))
    delta = Counter({key: head[key] - base[key] for key in set(base) | set(head)})
    for key, change in sorted(delta.items(), key=lambda item: -abs(item[1]))[:rows]:
        print(f"{change:+12d}  base={base[key]:>11d}  {key[:150]}")


if __name__ == "__main__":
    main()
