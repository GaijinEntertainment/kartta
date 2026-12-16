"""The harness configuration, read once from `harness/config.toml` (or the file `HARNESS_CONFIG` names). A harness in a
linked worktree that holds no `config.toml` reads the main checkout's, since git ignores the file and so no worktree
holds one of its own. The main checkout is the first worktree `git worktree list` names, and its file sits in the
directory at its top named as this harness's own. A bare repository has none, and git records no path for a checkout
whose git directory lives apart, so their worktrees read their own.

`config.example.toml` beside the router documents every key. A missing file or key stops the command with a message
that names the key and points at the example; nothing falls back to a path of one machine.
"""
import os
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXAMPLE = ROOT / "config.example.toml"
TREE_KEYS = {"name", "url", "rev", "path", "languages", "private", "repo", "public_name", "public_prefixes",
             "third_party", "closed_dirs", "closed_vendor", "subroots", "public_copy"}
USAGE = "usage: harness config check | get <dotted.key> | tree <name|preset> [field]"
_loaded = None


def config_path():
    named = os.environ.get("HARNESS_CONFIG")
    if named:
        return Path(named)
    own = ROOT / "config.toml"
    if own.is_file():
        return own
    listed = subprocess.run(["git", "-C", str(ROOT), "worktree", "list", "--porcelain", "-z"],
                            capture_output=True, text=True)
    first = listed.stdout.split("\0\0")[0].split("\0")
    if listed.returncode or "bare" in first:
        return own
    main = Path(first[0].removeprefix("worktree ")) / ROOT.name / own.name
    return main if main.is_file() else own


def fail(message):
    sys.exit(f"harness: {message}")


def load():
    global _loaded
    if _loaded is None:
        path = config_path()
        if not path.is_file():
            fail(f"no configuration at {path}: copy {EXAMPLE} there and set each key it documents")
        try:
            with path.open("rb") as handle:
                _loaded = tomllib.load(handle)
        except tomllib.TOMLDecodeError as error:
            fail(f"{path} does not parse: {error}")
    return _loaded


def get(key, default=None, required=True):
    """The value at a dotted key, as `kartta.checkout`."""
    node = load()
    for part in key.split("."):
        if not isinstance(node, dict) or part not in node:
            if not required:
                return default
            fail(f"{config_path()} has no key `{key}`: {EXAMPLE} documents it")
        node = node[part]
    return node


def expand(value):
    return Path(os.path.expandvars(os.path.expanduser(str(value))))


def path(key):
    return expand(get(key))


def kartta():
    """The checkout of the tool under test."""
    return path("kartta.checkout")


def cache(*parts):
    """A path under the cache directory: dumps, targets, runs, scratch, trees and compiler references."""
    return path("paths.cache").joinpath(*parts)


def trees():
    """Every configured tree, each with `path` resolved: a public tree without one lives under `<cache>/trees`."""
    out = []
    for index, tree in enumerate(get("trees", default=[], required=False)):
        for key in ("name", "languages", "private"):
            if key not in tree:
                fail(f"{config_path()}: trees[{index}] has no key `{key}`: {EXAMPLE} documents it")
        unknown = sorted(tree.keys() - TREE_KEYS)
        if unknown:
            fail(f"{config_path()}: tree `{tree['name']}` has unknown keys {', '.join(unknown)}: "
                 f"{EXAMPLE} documents each key")
        tree = dict(tree)
        if "path" in tree:
            tree["path"] = expand(tree["path"])
        elif tree["private"]:
            fail(f"{config_path()}: private tree `{tree['name']}` has no key `path`")
        else:
            tree["path"] = cache("trees", tree["name"])
        out.append(tree)
    return out


def tree(name):
    configured = trees()
    for each in configured:
        if each["name"] == name:
            return each
    fail(f"{config_path()} names no tree `{name}`: the trees are {', '.join(t['name'] for t in configured) or 'none'}")


def presets():
    """Each preset by name, as the names of its trees: configured trees, at least one and each once, under no tree's
    name."""
    named = get("presets", default={}, required=False)
    if not isinstance(named, dict):
        fail(f"{config_path()}: `presets` is not a table: {EXAMPLE} documents it")
    configured = [each["name"] for each in trees()]
    for preset, members in named.items():
        if preset in configured:
            fail(f"{config_path()}: preset `{preset}` has the name of a tree")
        if not isinstance(members, list) or not members or not all(isinstance(each, str) for each in members):
            fail(f"{config_path()}: preset `{preset}` is not a list of tree names: {EXAMPLE} documents it")
        repeated = sorted({each for each in members if members.count(each) > 1})
        if repeated:
            fail(f"{config_path()}: preset `{preset}` names {', '.join(repeated)} more than once")
        unknown = [each for each in members if each not in configured]
        if unknown:
            fail(f"{config_path()}: preset `{preset}` names no tree {', '.join(unknown)}: "
                 f"the trees are {', '.join(configured) or 'none'}")
    return named


def main(argv):
    """`harness config get KEY` prints one value; `harness config check` validates the file and prints the trees and
    presets; `harness config tree NAME` prints a tree's field, or each field of a preset's trees, one per line."""
    if "-h" in argv or "--help" in argv:
        print(USAGE)
    elif argv[:1] == ["get"] and len(argv) == 2:
        value = get(argv[1])
        print(expand(value) if isinstance(value, str) else " ".join(map(str, value)) if isinstance(value, list) else value)
    elif argv[:1] == ["tree"] and len(argv) in (2, 3):
        field = argv[2] if len(argv) == 3 else "path"
        for name in presets().get(argv[1]) or [argv[1]]:
            value = tree(name).get(field, "")
            print(",".join(value) if isinstance(value, list) else expand(value) if field == "repo" and value else value)
    elif argv == ["check"]:
        print(f"config: {config_path()}")
        for key in ("kartta.checkout", "kartta.github", "paths.cache", "paths.work"):
            print(f"{key} = {get(key)}")
        for each in trees():
            state = "present" if each["path"].exists() else "missing"
            kind = "private" if each["private"] else f"public {each.get('rev', '?')[:12]}"
            print(f"tree {each['name']}: {each['path']} ({kind}, {','.join(each['languages'])}, {state})")
        for preset, members in presets().items():
            print(f"preset {preset}: {','.join(members)}")
    else:
        print(USAGE, file=sys.stderr)
        return 2
    return 0
