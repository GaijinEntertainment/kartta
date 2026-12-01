#!/usr/bin/env python3 -I
"""Rows of a listdead file that another lacks: onlyin.py <has.tsv> <lacks.tsv> <out.tsv>."""
import sys

has, lacks, out = sys.argv[1:4]
lacked = set(open(lacks).read().split("\n"))
rows = [row for row in open(has).read().split("\n") if row and not row.startswith("#") and row not in lacked]
with open(out, "w") as sink:
    sink.write("".join(row + "\n" for row in rows))
print(len(rows))
