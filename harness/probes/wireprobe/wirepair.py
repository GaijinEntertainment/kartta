#!/usr/bin/env -S python3 -I
"""Ask one wire method over many params of two wirelines builds and print the params whose answers differ.

usage: wirepair.py <wirelines-a> <wirelines-b> <root> <build-json> <method> <params.jsonl> [--params-b FILE]
                   [--show N] [--width N]

Each side builds <root> once with <build-json> and answers one call of <method> per line of <params.jsonl>, as
wirelines does (at.sh builds wirelines per checkout). --params-b gives side b its own params, line for line, for a
change that renames or requires a param (b asks with a bound a only takes as a default). Prints the lines asked, how
many answers are equal and how many differ, how many each side refused (an "err" answer), then the first --show
(default 10) differing lines: the line number, the params and each side's answer cut to --width characters (default
300). Exit 0 when every answer is equal, 1 otherwise, 64 on bad usage.
"""
import argparse
import json
import subprocess
import sys


def answers(wirelines, root, build, method, params):
    with open(params, "rb") as lines:
        out = subprocess.run([wirelines, root, build, method], stdin=lines, capture_output=True, check=True).stdout
    return out.decode(errors="replace").splitlines()


def main():
    parser = argparse.ArgumentParser(usage=__doc__.split("\n\n")[1].removeprefix("usage: "))
    for name in ("wirelines_a", "wirelines_b", "root", "build", "method", "params"):
        parser.add_argument(name)
    parser.add_argument("--params-b")
    parser.add_argument("--show", type=int, default=10)
    parser.add_argument("--width", type=int, default=300)
    args = parser.parse_args()
    asked = open(args.params, encoding="utf-8").read().splitlines()
    a = answers(args.wirelines_a, args.root, args.build, args.method, args.params)
    b = answers(args.wirelines_b, args.root, args.build, args.method, args.params_b or args.params)
    if not len(a) == len(b) == len(asked):
        print(f"answers a={len(a)} b={len(b)} for {len(asked)} params: a side stopped early", file=sys.stderr)
        return 1
    differ = [number for number, (x, y) in enumerate(zip(a, b), 1) if x != y]
    refused = [sum(line.startswith('{"err"') for line in side) for side in (a, b)]
    print(f"asked={len(asked)} equal={len(asked) - len(differ)} differ={len(differ)} "
          f"refused a={refused[0]} b={refused[1]}")
    for number in differ[:args.show]:
        print(f"-- line {number}: {asked[number - 1][:args.width]}")
        print(f"   a: {a[number - 1][:args.width]}")
        print(f"   b: {b[number - 1][:args.width]}")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
