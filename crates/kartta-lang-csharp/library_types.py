#!/usr/bin/env python3
"""Writes `LIBRARY_TYPES` in src/library.rs: the public types of the .NET reference assemblies listed in `SOURCES`, at
dotnet/runtime's tag `TAG`, each with the types whose methods it inherits, the other types a value of it converts to,
and the methods a call written on its value or on the type itself finds, static ones included: each overload's name
with the fewest and the most arguments it takes, once for the overloads that take the same counts.

Run it with a checkout of dotnet/runtime at `COMMIT`, the commit `TAG` names, as its one argument, a sparse one of the
`SOURCES` files enough, as the `library-types` job of .github/workflows/ci.yml does. See
design-docs/adr/3.247-csharp-library-types.md.
"""

import re
import sys
from pathlib import Path

CRATE = Path(__file__).resolve().parent
LIBRARY = CRATE / "src" / "library.rs"
OPENING = "pub(crate) const LIBRARY_TYPES: &[LibraryType] = &[\n"
CLOSING = "];\n"
TAG = "v10.0.1"
COMMIT = "138d5fe8f32e954a3a834be6360a834688130d4f"
SOURCES = (
    "src/libraries/System.Runtime/ref/System.Runtime.cs",
    "src/libraries/System.Collections/ref/System.Collections.cs",
    "src/libraries/System.Collections.Concurrent/ref/System.Collections.Concurrent.cs",
    "src/libraries/System.Linq/ref/System.Linq.cs",
)
TOP = "Object"
# C# standard `conversions.md` 10.2.8 converts a single-dimensional array to `IList<T>`, `IReadOnlyList<T>` and their
# base interfaces, and 10.2.24 an array to `Span<T>` and `ReadOnlySpan<T>`, a `Span<T>` to `ReadOnlySpan<T>` and a
# `string` to `ReadOnlySpan<char>`; a receiver names an array's type `Array`. A target, as every type here, is named by
# its name and count of type parameters, as ADR 3.240 names an extended type, so a conversion holds whatever type
# arguments either side writes: a `string` also reaches an extension of `ReadOnlySpan<int>`.
CONVERSIONS = {
    "Array": ("IList`1", "IReadOnlyList`1", "Span`1", "ReadOnlySpan`1"),
    "Span`1": ("ReadOnlySpan`1",),
    "String": ("ReadOnlySpan`1",),
}
KINDS = ("class", "struct", "interface", "enum", "record")
HIDDEN = ("private", "protected", "internal")
IDENTIFIER = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
MODIFIERS = ("this", "scoped", "readonly", "ref", "out", "in", "params")


def closing(text, at, opening, close):
    """The index past the bracket that closes the one at `at`."""
    depth = 0
    for index in range(at, len(text)):
        if text[index] == opening:
            depth += 1
        elif text[index] == close:
            depth -= 1
            if depth == 0:
                return index + 1
    return len(text)


def top_level(text, separator=","):
    """`text` split at each `separator` outside brackets."""
    parts, depth, start = [], 0, 0
    for index, char in enumerate(text):
        if char in "<([{":
            depth += 1
        elif char in ">)]}":
            depth -= 1
        elif char == separator and depth == 0:
            parts.append(text[start:index])
            start = index + 1
    parts.append(text[start:])
    return [part.strip() for part in parts if part.strip()]


def named(written):
    """The name a receiver names the type `written` by: its last name, with its count of type arguments."""
    written = written.strip().rstrip("?")
    head = written.split("<", 1)[0].strip()
    name = head.rsplit(".", 1)[-1]
    if "<" not in written:
        return name
    inner = written[written.index("<") + 1 : closing(written, written.index("<"), "<", ">") - 1]
    return f"{name}`{len(top_level(inner))}"


def header(line):
    """The kind, the name and the base types a type declaration's line declares, or None."""
    words = re.split(r"[(<{=:;]", line, maxsplit=1)[0].split()
    kind = next((at for at, word in enumerate(words) if word in KINDS), None)
    if kind is None or "public" not in words[:kind] or kind + 1 >= len(words):
        return None
    rest = line[line.index(" " + words[kind] + " ") + len(words[kind]) + 2 :].lstrip()
    if words[kind] == "record" and rest.split()[0] in ("struct", "class"):
        rest = rest.split(None, 1)[1]
    name = IDENTIFIER.match(rest).group(0)
    rest = rest[len(name) :]
    arity = 0
    if rest.startswith("<"):
        end = closing(rest, 0, "<", ">")
        arity = len(top_level(rest[1 : end - 1]))
        rest = rest[end:]
    rest = re.split(r"\bwhere\b", rest, maxsplit=1)[0].strip()
    bases = [named(base) for base in top_level(rest[1:])] if rest.startswith(":") else []
    return words[kind], f"{name}`{arity}" if arity else name, bases


def body_cut(line):
    """`line` before the body or the `;` that ends a member's declaration, outside its brackets."""
    depth = 0
    for index, char in enumerate(line):
        if char in "([<":
            depth += 1
        elif char in ")]>":
            depth -= 1
        elif char in "{;" and depth == 0:
            return line[:index].rstrip()
    return line.rstrip()


def taken(written):
    """How a parameter takes its argument: `params` for a parameter array, `=` for one with a default value, else
    nothing."""
    while written.startswith("["):
        written = written[closing(written, 0, "[", "]") :].lstrip()
    if len(top_level(written, "=")) > 1:
        return "="
    modifiers = []
    for word in written.split():
        if word not in MODIFIERS:
            break
        modifiers.append(word)
    return "params" if "params" in modifiers else ""


def method(line, owner, interface):
    """The name of the method a member's line declares and the fewest and the most arguments it takes, or None."""
    words = line.split()
    if not words or words[0] in HIDDEN or (not interface and words[0] != "public"):
        return None
    if any(word in ("operator", "delegate", "event", "implicit", "explicit") for word in words):
        return None
    text = body_cut(line)
    groups, at = [], 0
    while at < len(text):
        if text[at] == "(":
            end = closing(text, at, "(", ")")
            groups.append((at, end))
            at = end
        elif text[at] in "<[":
            at = closing(text, at, text[at], ">" if text[at] == "<" else "]")
        else:
            at += 1
    for start, end in reversed(groups):
        before = text[:start].rstrip()
        if before.endswith(">"):
            depth = 0
            for index in range(len(before) - 1, -1, -1):
                depth += before[index] == ">"
                depth -= before[index] == "<"
                if depth == 0:
                    before = before[:index].rstrip()
                    break
        name = re.search(r"([A-Za-z_][A-Za-z0-9_.]*)$", before)
        if name is None or name.group(1) in ("new", "this", "base"):
            continue
        name = name.group(1)
        if "." in name or name == owner.split("`")[0] or not before[: -len(name)].strip():
            return None
        listed = top_level(text[start + 1 : end - 1])
        if "__arglist" in listed:
            return None
        kinds = [taken(written) for written in listed]
        fewest = sum(1 for kind in kinds if not kind)
        most = 255 if "params" in kinds else len(kinds)
        return name, fewest, most
    return None


def read(text, types):
    stack, pending = [], None
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith(("#", "//", "[")):
            continue
        if line == "{":
            stack.append(pending)
            pending = None
            continue
        if line == "}":
            if stack:
                stack.pop()
            continue
        declared = header(line)
        if declared is not None:
            pending = declared
            kind, name, bases = declared
            types.setdefault(name, {"kinds": set(), "bases": set(), "methods": set()})
            types[name]["kinds"].add(kind)
            types[name]["bases"].update(bases)
            continue
        if line.startswith("namespace "):
            pending = None
            continue
        owner = stack[-1] if stack else None
        if owner is None:
            continue
        found = method(line, owner[1], owner[0] == "interface")
        if found is None:
            continue
        types[owner[1]]["methods"].add(found)


def names(listed):
    """`listed` as a slice of string literals, one per line where they pass the line's width."""
    one = "&[" + ", ".join(f'"{each}"' for each in listed) + "]"
    if len(one) + 22 <= 120:
        return one
    return "&[\n" + "".join(f'            "{each}",\n' for each in listed) + "        ]"


def main():
    if len(sys.argv) != 2:
        sys.exit(f"usage: {sys.argv[0]} <dotnet/runtime checkout at {TAG}>")
    runtime = Path(sys.argv[1])
    types = {}
    for source in SOURCES:
        read((runtime / source).read_text(encoding="utf-8-sig"), types)
    interfaces = {name for name, held in types.items() if held["kinds"] == {"interface"}}
    listed = []
    for name in sorted(types):
        held = types[name]
        kinds = held["kinds"]
        bases = sorted(held["bases"])
        if kinds == {"interface"}:
            inherits = list(bases)
            converts = []
        else:
            classes = [
                base for base in bases if base not in interfaces and (base in types or not re.match(r"I[A-Z]", base))
            ]
            if name == TOP:
                inherits = []
            elif "struct" in kinds:
                inherits = classes or ["ValueType"]
            elif "enum" in kinds:
                inherits = ["Enum"]
            else:
                inherits = classes or [TOP]
            converts = [base for base in bases if base not in classes]
        converts = sorted(set(converts) | set(CONVERSIONS.get(name, ())))
        methods = sorted(held["methods"])
        listed.append(
            "    LibraryType::new(\n"
            f'        "{name}",\n'
            f"        {names(inherits)},\n"
            f"        {names(converts)},\n"
            + (
                "        &[\n"
                + "".join(f'            ("{each}", {fewest}, {most}),\n' for each, fewest, most in methods)
                + "        ],\n"
                if methods
                else "        &[],\n"
            )
            + "    ),\n"
        )
    library = LIBRARY.read_text(encoding="utf-8")
    start = library.index(OPENING) + len(OPENING)
    end = library.index(CLOSING, start)
    LIBRARY.write_text(library[:start] + "".join(listed) + library[end:], encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
