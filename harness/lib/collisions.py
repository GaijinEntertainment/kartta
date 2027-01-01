#!/usr/bin/env -S python3 -I
"""The names of a tree that are both a Bash variable and a command made at file scope.

usage: harness symbols collisions <extract-bin> <root>

One name per line on stdout, with the file count of each side on stderr. An `edges` dump lists no file-scope call, so
these are the names whose find_callers answer a change to what a command binds can move without an `edges` row.
"""

import collections
import re
import subprocess
import sys

SYMBOL = re.compile(r'Symbol \{\s*name: "((?:[^"\\]|\\.)*)",.*?kind: (\w+),', re.S)
FILE_SCOPE_CALL = re.compile(r'CallRef \{\s*site_of: SymbolId\(\s*4294967295,?\s*\),\s*callee: "((?:[^"\\]|\\.)*)"')


def main():
    binary, root = sys.argv[1:3]
    out = subprocess.run(
        ["rg", "--files", "-0", "-g", "*.sh", "-g", "*.bash", root], capture_output=True, text=True, check=True
    ).stdout
    listed = [path for path in out.split("\0") if path]
    variables, commands = collections.Counter(), collections.Counter()
    for start in range(0, len(listed), 50):
        text = subprocess.run([binary, *listed[start : start + 50]], capture_output=True, text=True, check=True).stdout
        for name, kind in SYMBOL.findall(text):
            if kind == "Variable":
                variables[name] += 1
        for name in FILE_SCOPE_CALL.findall(text):
            commands[name] += 1
    both = sorted(set(variables) & set(commands))
    print(f"files={len(listed)} variables={len(variables)} commands={len(commands)} both={len(both)}", file=sys.stderr)
    for name in both:
        print(name)


if __name__ == "__main__":
    main()
