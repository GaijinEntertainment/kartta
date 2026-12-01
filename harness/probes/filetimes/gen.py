#!/usr/bin/env -S python3 -I
"""Writes one generated JS or TS fixture of a neutral shape.

usage: gen.py <shape> <n> <out-file>
shapes: see SHAPES. n is the count of the shape's repeated element.
"""
import sys


def var_list(n):
    return "var " + ",".join(f"a{i}={i}" for i in range(n)) + ";\n"


def var_bare(n):
    return "var " + ",".join(f"a{i}" for i in range(n)) + ";\n"


def statements(n):
    return "".join(f"f{i}();\n" for i in range(n))


def expressions(n):
    return "".join(f"{i};\n" for i in range(n))


def lets(n):
    return "".join(f"let a{i}={i};\n" for i in range(n))


def numbers(n):
    return "const t=[" + ",".join(str(i) for i in range(n)) + "];\n"


def names(n):
    return "const t=[" + ",".join(f"a{i}" for i in range(n)) + "];\n"


def strings(n):
    return "const t=[" + ",".join(f'"s{i}"' for i in range(n)) + "];\n"


def keys(n):
    return "const t={" + ",".join(f"k{i}:{i}" for i in range(n)) + "};\n"


def arguments(n):
    return "f(" + ",".join(str(i) for i in range(n)) + ");\n"


def comments(n):
    return "".join(f"// c{i}\n" for i in range(n))


def sum_chain(n):
    return "const t=" + "+".join(f"a{i}" for i in range(n)) + ";\n"


def call_chain(n):
    return "const t=a" + "".join(f".m{i}()" for i in range(n)) + ";\n"


def cases(n):
    return "switch(x){" + "".join(f"case {i}:f();break;" for i in range(n)) + "}\n"


def slashes(n):
    return "////\n" * n + "f();\n"


def fn_slashes(n):
    return "function g() {\n" + "////\n" * n + "}\n"


def block_slashes(n):
    return "{\n" + "////\n" * n + "}\n"


def runs_100(n):
    return "".join("////\n" * 100 + "f();\n" for _ in range(n // 100)) + "////\n" * (n % 100)


def statements_short(n):
    return "f();\n" * n


SHAPES = {
    "slashes": slashes,
    "fn-slashes": fn_slashes,
    "block-slashes": block_slashes,
    "runs-100": runs_100,
    "statements-short": statements_short,
    "var-list": var_list,
    "var-bare": var_bare,
    "statements": statements,
    "expressions": expressions,
    "lets": lets,
    "numbers": numbers,
    "names": names,
    "strings": strings,
    "keys": keys,
    "arguments": arguments,
    "comments": comments,
    "sum-chain": sum_chain,
    "call-chain": call_chain,
    "cases": cases,
}

if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in SHAPES:
        sys.exit(f"usage: gen.py <{'|'.join(SHAPES)}> <n> <out-file>")
    with open(sys.argv[3], "w") as out:
        out.write(SHAPES[sys.argv[1]](int(sys.argv[2])))
