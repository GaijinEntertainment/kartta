"""Compare code size per function of two binaries: usage symsize.py <bin-a> <bin-b> [regex]. Hash suffixes are dropped."""
import collections
import re
import subprocess
import sys


def sizes(path, keep):
    out = subprocess.run(["nm", "-n", path], capture_output=True, text=True, check=True).stdout
    rows = [line.split(None, 2) for line in out.splitlines()]
    rows = [(int(r[0], 16), r[1], r[2]) for r in rows if len(r) == 3]
    total = collections.Counter()
    for (at, kind, name), (next_at, _, _) in zip(rows, rows[1:]):
        if kind.lower() != "t":
            continue
        bare = re.sub(r"17h[0-9a-f]{16}E$", "", name)
        bare = re.sub(r"\.llvm\.\d+$", "", bare)
        bare = re.sub(r"C[sf][0-9A-Za-z]*_", "C_", bare)
        if keep.search(bare):
            total[bare] += next_at - at
    return total


keep = re.compile(sys.argv[3] if len(sys.argv) > 3 else ".")
a, b = sizes(sys.argv[1], keep), sizes(sys.argv[2], keep)
same = sum(1 for k in a if a[k] == b.get(k))
diff = sorted(((b[k] - a[k], k) for k in a if k in b and a[k] != b[k]), key=lambda x: -abs(x[0]))
print(f"symbols {len(a)} {len(b)} same-size {same} resized {len(diff)} only-a {len(a.keys() - b.keys())} only-b {len(b.keys() - a.keys())}")
print(f"text bytes {sum(a.values())} {sum(b.values())} delta {sum(b.values()) - sum(a.values())}")
for delta, name in diff[:25]:
    print(delta, name[:110])
