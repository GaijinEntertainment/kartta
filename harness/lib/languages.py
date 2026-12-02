#!/usr/bin/env python3
"""usage: harness config languages

The language families kartta ships, each with its languages and the files each language claims, for the harness tools
that ask per family: `parity answers` lists a family's files by them, and `dump families` dumps each family with its
languages. A file entry is an extension with its dot, `.rs`, or a whole file name, `jamfile`.

Run as an action, it checks the table against the `kartta-languages` crate of the repository the harness lives in: its
`LANGUAGES`, and the table in its crate documentation of each language's files. It prints each language the two hold
differently and exits 1 when there is one.
The family each language sits under is not checked: it is copied by hand from each language crate's `family`.
"""
import re
import sys
from pathlib import Path

FAMILIES = {
    "go": {"go": [".go"]},
    "cpp": {
        "cpp": [".c", ".cc", ".cpp", ".cxx", ".h", ".hh", ".hpp", ".hxx", ".inl", ".inc"],
        "objc": [".m", ".mm"],
    },
    "jsts": {
        "typescript": [".ts", ".mts", ".cts"],
        "tsx": [".tsx"],
        "javascript": [".js", ".jsx", ".mjs", ".cjs"],
        "vue": [".vue"],
    },
    "daslang": {"daslang": [".das"]},
    "quirrel": {"quirrel": [".nut"]},
    "blk": {"blk": [".blk"]},
    "rust": {"rust": [".rs"]},
    "python": {"python": [".py", ".pyi"]},
    "bash": {"bash": [".sh", ".bash"]},
    "php": {"php": [".php", ".phtml"]},
    "ruby": {"ruby": [".rb"]},
    "lua": {"lua": [".lua"]},
    "puppet": {"puppet": [".pp"]},
    "dshl": {"dshl": [".dshl"], "hlsl": [".hlsl", ".hlsli", ".glsl"]},
    "jvm": {"java": [".java"], "kotlin": [".kt", ".kts"]},
    "csharp": {"csharp": [".cs"]},
    "jam": {"jam": ["jamfile", ".jam"]},
    "proto": {"proto": [".proto"]},
}
CRATE = Path(__file__).resolve().parents[2] / "crates" / "kartta-languages" / "src" / "lib.rs"


def globs(family):
    """The glob_files patterns that list a family's files in any case: `*.ext` per extension, and per file name a
    pattern that matches the name at any depth."""
    return [("*" if entry.startswith(".") else "**/")
            + "".join(f"[{c.upper()}{c}]" if c.isalpha() else c for c in entry)
            for entries in FAMILIES[family].values() for entry in entries]


def claimed(path, family):
    """Whether a path, in lower case, is a file of the family."""
    name = path.rpartition("/")[2].lower()
    return any(name.endswith(entry) if entry.startswith(".") else name == entry
               for entries in FAMILIES[family].values() for entry in entries)


def shipped():
    """Each language the crate ships, with the files its documentation table gives it, and the names `LANGUAGES`
    holds."""
    text = CRATE.read_text()
    documented = {name: re.findall(r"`([^`]+)`", claims)
                  for name, claims in re.findall(r"^//! \| `(\w+)` +\| `[\w-]+` +\| (.+?) +\|$", text, re.M)}
    return documented, re.findall(r'^ {4}\("(\w+)", \|\|', text, re.M)


def main():
    if sys.argv[1:]:
        print(__doc__)
        return 0 if sys.argv[1:] in (["-h"], ["--help"]) else 2
    documented, names = shipped()
    held = {language: sorted(entries) for languages in FAMILIES.values() for language, entries in languages.items()}
    problems = [f"{name}: in LANGUAGES, not in the crate's documentation table"
                for name in names if name not in documented]
    problems += [f"{name}: in the crate's documentation table, not in LANGUAGES"
                 for name in documented if name not in names]
    for name in sorted(set(documented) | set(held)):
        if name not in held:
            problems.append(f"{name}: shipped, claiming {', '.join(documented[name])}, and in no family here")
        elif name not in documented:
            family = next(family for family, languages in FAMILIES.items() if name in languages)
            problems.append(f"{name}: in family {family} here, not shipped")
        elif held[name] != sorted(documented[name]):
            problems.append(f"{name}: claims {', '.join(documented[name])}, here {', '.join(held[name])}")
    for problem in problems:
        print(problem)
    print(f"{len(held)} languages in {len(FAMILIES)} families here, {len(names)} shipped: "
          f"{'MISMATCH' if problems else 'the same'}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
