#!/usr/bin/env -S python3 -I
"""Pair the checks of two series logs of one plan, to tell whether a change moved what a check finds.

usage: harness refresh compare <log-a> <log-b>

Each `check compared= differing=` line is keyed by the round, batch and base of the batch line before it; a log run
with `end` checking holds one check, its closing `checked` total. Prints one
row per check where the two logs differ in compared or differing count or in the DIFFERS keys the check printed (a
check prints only its first differing answers, so a key one side lacks may sit past the other's cut), then the
checks paired, those only one log holds, the summed differing counts of each side and the DIFFERS keys in both, only
in a and only in b. Two runs of one binary on one plan can differ from run to run, so read a change against a
second run of the base. Exit 0 when every check pairs with equal counts and keys, 1 otherwise.
"""
import collections
import sys

from serieslog import blocks


def index(path):
    checks = collections.OrderedDict()
    for round_, batch, base, compared, differing, found in blocks(path):
        checks[(round_, batch, base)] = (compared, differing, [found_key for found_key, _, _ in found])
    return checks


def main():
    if len(sys.argv) != 3 or sys.argv[1] in ("-h", "--help"):
        sys.exit(__doc__)
    a, b = index(sys.argv[1]), index(sys.argv[2])
    rows = 0
    keys = {"both": 0, "only-a": 0, "only-b": 0}
    for key in [key for key in a if key in b]:
        (ca, da, ka), (cb, db, kb) = a[key], b[key]
        both, only_a, only_b = set(ka) & set(kb), set(ka) - set(kb), set(kb) - set(ka)
        keys["both"] += len(both)
        keys["only-a"] += len(only_a)
        keys["only-b"] += len(only_b)
        if (ca, da) != (cb, db) or only_a or only_b:
            rows += 1
            print(f"round={key[0]} batch={key[1]} base={key[2]}: compared {ca}/{cb} differing {da}/{db}")
            for label, found in (("only a", only_a), ("only b", only_b)):
                for found_key in sorted(found):
                    print(f"   {label}: {found_key}")
    paired = sum(key in b for key in a)
    print(f"checks paired={paired} only-a={len(a) - paired} only-b={len(b) - paired} differ={rows}")
    print(f"differing summed a={sum(value[1] for value in a.values())} b={sum(value[1] for value in b.values())}")
    print("DIFFERS keys " + " ".join(f"{name}={count}" for name, count in keys.items()))
    return 1 if rows or len(a) != paired or len(b) != paired else 0


if __name__ == "__main__":
    sys.exit(main())
