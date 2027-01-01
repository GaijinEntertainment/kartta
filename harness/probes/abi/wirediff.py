#!/usr/bin/env python3 -I
"""Compare the wire's Rust views and params with the Go and TypeScript types and the golden files.

usage: wirediff.py <checkout>

Prints, per Rust struct: the JSON keys the Go type or the TS type lacks, the keys they hold that Rust does not, and
every Rust key no golden file holds anywhere. The struct map is by name, with the renames in RENAMES.
"""
import json
import re
import sys
from pathlib import Path

root = Path(sys.argv[1])

# Rust struct name -> (Go type, TS type); None means the binding has no such type.
RENAMES = {
    "DefinitionDef": ("Definition", "Definition"),
    "CandidateDef": ("Candidate", "Candidate"),
    "ReachedDef": ("Reached", "Reached"),
    "WalkDef": ("Walk", "Walk"),
    "SelfCallDef": ("SelfCall", "SelfCall"),
    "FileScopeDef": ("FileScope", "FileScope"),
    "CallPathDef": ("CallPath", "CallPath"),
    "ReferencesDef": ("References", "References"),
    "ReferenceDef": ("Site", "Site"),
    "SiteCountsDef": ("SiteCounts", "SiteCounts"),
    "FoundView": ("Found", "Found"),
    "SourceDef": ("Source", "Source"),
    "CutLineDef": ("CutLine", "CutLine"),
    "SearchDef": ("Search", "Search"),
    "HitDef": ("Hit", "Hit"),
    "ImplementationsDef": ("Implementations", "Implementations"),
    "ImplementorDef": ("Implementor", "Implementor"),
    "DependentsDef": ("Dependents", "Dependents"),
    "DependentDef": ("Dependent", "Dependent"),
    "SegmentDef": ("Segment", "Segment"),
    "SegmentSymbolDef": ("SegmentSymbol", "SegmentSymbol"),
    "DirectCallsDef": ("DirectCalls", "DirectCalls"),
    "BlastDef": ("Blast", "Blast"),
    "ChangeDef": ("Change", "Change"),
    "HotspotDef": ("Hotspot", "Hotspot"),
    "SeedDef": ("Seed", "Seed"),
    "DirCountDef": ("DirCount", "DirCount"),
    "DeadCodeDef": (None, "DeadCode"),
    "DeadDef": (None, "Dead"),
    "ExcludedDef": (None, "Excluded"),
    "ResolutionDef": (None, "Resolution"),
    "MissesDef": (None, "Misses"),
    "UnboundDef": (None, "Unbound"),
    "LanguageFilesDef": ("LanguageFiles", "LanguageFiles"),
    "StatsDef": ("GraphStats", "GraphStats"),
    "UnmatchedDef": ("Unmatched", "Unmatched"),
    "StatsAnswer": ("Stats", "Stats"),
    "WatchView": ("Watch", "Watch"),
    "ContentIndexView": ("ContentIndexStats", "ContentIndexStats"),
    "StoredError": ("BuildFailure", "BuildFailure"),
    "RefreshAnswer": ("Refresh", "Refresh"),
    "WidenedView": ("Widened", "Widened"),
    "ListView": ("Listing", "Listing"),
    "ListedView": ("Listed", "Listed"),
    "GlobView": ("Glob", "Glob"),
    "FuzzyView": ("Fuzzy", "Fuzzy"),
    "FuzzyMatchView": ("FuzzyMatch", "FuzzyMatch"),
    "GrepView": ("Grep", "Grep"),
    "GrepFileView": ("GrepFile", "GrepFile"),
    "GrepLineView": ("GrepLine", "GrepLine"),
    "CutView": ("Cut", "Cut"),
    "GrepFailureView": ("GrepFailure", "GrepFailure"),
    "CancelAnswer": ("CancelAnswer", "CancelAnswer"),
    "About": ("Version", "Version"),
    "BuildParams": ("BuildOptions", "BuildParams"),
    "CancelParams": ("CancelParams", "CancelParams"),
    "RefreshParams": ("RefreshParams", "RefreshParams"),
    "WalkParams": ("WalkParams", "WalkParams"),
    "CallPathParams": ("CallPathParams", "CallPathParams"),
    "ReferencesParams": ("ReferencesParams", "ReferencesParams"),
    "ImplementationsParams": ("ImplementationsParams", "ImplementationsParams"),
    "DefinitionsParams": ("DefinitionsParams", "DefinitionsParams"),
    "SourcesParams": ("SourcesParams", "SourcesParams"),
    "SearchParams": ("SearchParams", "SearchParams"),
    "OutlineParams": ("OutlineParams", "OutlineParams"),
    "DependentsParams": ("DependentsParams", "DependentsParams"),
    "SegmentParams": ("SegmentParams", "SegmentParams"),
    "ChangeParams": ("ChangeParams", "ChangeParams"),
    "RegionParams": ("Region", "Region"),
    "DeadCodeParams": (None, "DeadCodeParams"),
    "ResolutionParams": (None, "ResolutionParams"),
    "ListParams": ("ListParams", "ListParams"),
    "GlobParams": ("GlobParams", "GlobParams"),
    "FuzzyParams": ("FuzzyParams", "FuzzyParams"),
    "GrepParams": ("GrepParams", "GrepParams"),
}

# The keys FileView puts beside the answer it flattens in.
FILE_VIEW = {"file", "graph", "held", "missing", "directory", "special", "symlink", "declined"}
# Keys a view flattens in, which its Rust struct does not spell.
FLATTENED = {
    "WalkDef": {"graph", "band"},
    "CallPathDef": {"graph"},
    "ReferencesDef": {"graph", "type_uses_unrecorded", "data_uses_unrecorded", "some_uses_unrecorded"},
    "SearchDef": {"graph"},
    "ImplementationsDef": {"graph"},
    "DependentsDef": FILE_VIEW,
    "SegmentDef": FILE_VIEW | {"start_line", "end_line"},
    "StatsDef": {"name"},
}


def rust_structs() -> dict[str, list[str]]:
    structs: dict[str, list[str]] = {}
    files = [
        *sorted((root / "crates/kartta-ffi/src/wire").glob("*.rs")),
        root / "crates/kartta-ffi/src/handle.rs",
    ]
    pattern = re.compile(r"struct (\w+)(?:<[^>]*>)? \{\n(.*?)\n\s*\}\n", re.S)
    for file in files:
        text = file.read_text()
        text = text.split("#[cfg(test)]")[0]
        for name, body in pattern.findall(text):
            fields, flattened = [], False
            for line in body.split("\n"):
                stripped = line.strip()
                if stripped.startswith("#[serde(") and "flatten" in stripped:
                    flattened = True
                    continue
                # a field line at the struct's own indentation; a flattened field's own name is no key on the wire
                match = re.match(r"\s*(?:pub(?:\(crate\))? )?(\w+): ", line)
                if match and not stripped.startswith(("//", "#")):
                    if not flattened:
                        fields.append(match.group(1))
                    flattened = False
            structs[name] = fields
    return structs


def go_types() -> dict[str, list[str]]:
    types: dict[str, list[str]] = {}
    for file in sorted((root / "bindings/go/wire").glob("*.go")):
        text = file.read_text()
        for name, body in re.findall(r"type (\w+)(?:\[[^\]]*\])? struct \{\n(.*?)\n\}\n", text, re.S):
            types[name] = re.findall(r'`json:"([a-z_0-9]+)', body)
    return types


def ts_types() -> dict[str, list[str]]:
    types: dict[str, list[str]] = {}
    text = (root / "bindings/node/src/wire.ts").read_text()
    bases: dict[str, list[str]] = {}
    for name, prefix, body in re.findall(r"export type (\w+)(?:<[^>]*>)? = ([^{\n]*)\{\n(.*?)\n\};\n", text, re.S):
        body = re.sub(r"/\*\*.*?\*/", "", body, flags=re.S)
        types[name] = re.findall(r"^\t([a-z_0-9]+)\??:", body, re.M)
        bases[name] = re.findall(r"(\w+)\s*&", prefix)
    # `Segment = FileState & {..}` holds FileState's keys as well as its own
    for name, parents in bases.items():
        types[name] += [key for parent in parents for key in types.get(parent, [])]
    return types


def golden_keys() -> set[str]:
    keys: set[str] = set()

    def walk(value: object) -> None:
        if isinstance(value, dict):
            for key, item in value.items():
                keys.add(key)
                walk(item)
        elif isinstance(value, list):
            for item in value:
                walk(item)

    for file in sorted((root / "crates/kartta-ffi/tests/golden").glob("*.json")):
        walk(json.loads(file.read_text()))
    return keys


def main() -> None:
    rust = rust_structs()
    go = go_types()
    ts = ts_types()
    golden = golden_keys()
    unmapped = sorted(name for name in rust if name not in RENAMES)
    print("rust structs not mapped:", ", ".join(unmapped))
    never_golden: dict[str, list[str]] = {}
    for name, (go_name, ts_name) in RENAMES.items():
        fields = rust.get(name)
        if fields is None:
            print(f"!! {name}: no such Rust struct")
            continue
        keys = set(fields) | FLATTENED.get(name, set())
        for label, binding, types in (("go", go_name, go), ("ts", ts_name, ts)):
            if binding is None:
                print(f"{name}: {label} has no type")
                continue
            if binding not in types:
                print(f"!! {name}: {label} lacks type {binding}")
                continue
            held = set(types[binding])
            missing = sorted(keys - held)
            extra = sorted(held - keys)
            if missing:
                print(f"{name} -> {label} {binding}: missing {missing}")
            if extra:
                print(f"{name} -> {label} {binding}: extra {extra}")
        absent = sorted(key for key in keys if key not in golden)
        if absent:
            never_golden[name] = absent
    print()
    print("keys no golden file holds anywhere:")
    for name, keys in never_golden.items():
        print(f"  {name}: {keys}")


main()
