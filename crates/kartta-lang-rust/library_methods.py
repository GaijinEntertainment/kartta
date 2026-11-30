#!/usr/bin/env python3
"""Writes `LIBRARY_METHODS` in src/runtime.rs: the names of the methods that the public API of the pinned toolchain's
`core`, `alloc` and `std` declares with a `self` receiver, in ascending byte order. A method counts when it is a
`pub fn` of an inherent impl, or any `fn` of a `pub trait` or of an impl of one.

Run it from anywhere, with the pinned toolchain's rust-src installed (`rustup component add rust-src`), after a change
to rust-toolchain.toml. CI runs it and fails when the list it writes differs from the committed one. A library directory
given as the one argument is read in place of the toolchain's. See design-docs/adr/3.228-rust-library-method-calls.md.
"""

import re
import subprocess
import sys
from pathlib import Path

CRATE = Path(__file__).resolve().parent
RUNTIME = CRATE / "src" / "runtime.rs"
OPENING = "pub(crate) const LIBRARY_METHODS: &[&str] = &[\n"
CLOSING = "];\n"
CRATES = ("core", "alloc", "std")

RECEIVER = r"\s*(?:<[^(]*>)?\s*\(\s*(?:&\s*(?:'[a-z_]+\s+)?(?:mut\s+)?)?(?:mut\s+)?self\b"
FN = re.compile(
    r"\b(pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?(?:async\s+)?(?:extern\s+\"[^\"]+\"\s+)?fn\s+"
    r"([A-Za-z_][A-Za-z0-9_]*)(?=" + RECEIVER + ")"
)
OPENER = re.compile(r"\b(pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?(?:auto\s+)?(trait|impl)\b([^{;]*)\{")
PUB_TRAIT = re.compile(r"\bpub\s+(?:const\s+)?(?:unsafe\s+)?(?:auto\s+)?trait\s+([A-Za-z_][A-Za-z0-9_]*)")
STRIP = re.compile(r"//[^\n]*|/\*.*?\*/|\"(?:\\.|[^\"\\])*\"|'(?:\\.|[^'\\])'", re.S)
BRACE = re.compile(r"[{}]")
FOR = re.compile(r"\bfor\b")
IDENTIFIER = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def blank(match):
    """A comment or a literal blanked, so that no brace or `fn` inside it counts, with its line breaks kept."""
    text = match.group(0)
    return "\n" * text.count("\n") if "\n" in text else " " * len(text)


def is_public(visibility):
    return visibility is not None and "(" not in visibility


def implemented_trait(head):
    """The trait an `impl` head names before its `for`: the last name outside angle brackets."""
    depth, plain = 0, []
    for char in FOR.split(head)[0]:
        depth += char == "<"
        if depth == 0:
            plain.append(char)
        depth -= char == ">" and depth > 0
    names = IDENTIFIER.findall("".join(plain).replace("!", " "))
    return names[-1] if names else None


def block_kind(opener, public_traits):
    """What a brace opens: a public trait, an impl of a public trait or of another, an inherent impl, or None."""
    if opener is None:
        return None
    if opener.group(2) == "trait":
        return "trait" if is_public(opener.group(1)) else None
    if FOR.search(opener.group(3)):
        return "trait-impl" if implemented_trait(opener.group(3)) in public_traits else "private"
    return "impl"


def methods_of(text, public_traits):
    text = STRIP.sub(blank, text)
    openers = {match.end() - 1: match for match in OPENER.finditer(text)}
    fns = {match.start(): match for match in FN.finditer(text)}
    stack, found = [], set()
    for at in sorted([*fns, *(match.start() for match in BRACE.finditer(text))]):
        if text[at] == "{":
            stack.append(block_kind(openers.get(at), public_traits))
        elif text[at] == "}":
            if stack:
                stack.pop()
        else:
            enclosing = next((kind for kind in reversed(stack) if kind is not None), None)
            if enclosing in ("trait", "trait-impl") or (enclosing == "impl" and is_public(fns[at].group(1))):
                found.add(fns[at].group(2))
    return found


def library_dir():
    if len(sys.argv) > 1:
        return Path(sys.argv[1])
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], cwd=CRATE, check=True, capture_output=True, text=True)
    return Path(sysroot.stdout.strip()) / "lib/rustlib/src/rust/library"


def library_texts(library):
    texts = []
    for crate in CRATES:
        source = library / crate / "src"
        if not source.is_dir():
            sys.exit(f"{source} does not exist: install the toolchain's source with `rustup component add rust-src`")
        for path in source.rglob("*.rs"):
            if "tests" not in path.relative_to(source).parts[:-1] and path.name not in ("tests.rs", "benches.rs"):
                texts.append(path.read_text(encoding="utf-8", errors="replace"))
    return texts


def main():
    texts = library_texts(library_dir())
    public_traits = {name for text in texts for name in PUB_TRAIT.findall(text)}
    names = set().union(*(methods_of(text, public_traits) for text in texts))
    runtime = RUNTIME.read_text(encoding="utf-8")
    start = runtime.index(OPENING) + len(OPENING)
    end = runtime.index(CLOSING, start)
    listed = "".join(f'    "{name}",\n' for name in sorted(names))
    RUNTIME.write_text(runtime[:start] + listed + runtime[end:], encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
