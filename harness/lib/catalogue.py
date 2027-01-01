"""Example probes: what each one is, and a build of the probe crates into the cache.

usage: harness probe list
       harness probe build <name>

A crate probe is copied to <cache>/probes/<name> with its paths into `../../../crates` pointed at the configured
checkout, and built there into its own target with the checkout's toolchain pin unless the probe pins its own; the last
line printed is the release directory. Each build holds to a committed Cargo.lock: the probe's own, or a copy of the
checkout's for a probe that commits none, as one that builds from kartta's crates does, since each of their bumps would
leave a lock of its own behind. The build stops on a lock that no longer matches, and on a registry package that the
checkout's does not pin. A probe of kind `scratch` is a source file to place in a scratch worktree of kartta, as its
line says; a `script` probe runs as it is.
"""
import os
import shutil
import subprocess
import sys
import tomllib

import harnesscfg

PROBES = harnesscfg.ROOT / "probes"
# name: (kind, what it shows and how it runs)
CATALOGUE = {
    "tstree": ("crate", "parse tree of a file under a kartta language's grammar, at the checkout's lock, one node per "
               "line: tstree <language> <file> [word,...]; census beside it counts a tree's syntax shapes: census "
               "<root> <language> [--kind K] [--parent P] [--query S-EXPR] [--sample N] [--threads N]"),
    "jsclassexpr": ("crate", "JS/TS class expressions of a tree, by shape: rg --files <root> | classexpr <root> "
                    "[--list SHAPE]"),
    "argbench": ("crate", "ns per MCP argument read, serde_json against serde_path_to_error: argbench [iterations]"),
    "resolveheap": ("crate", "heap per resolve under a counting allocator: resolveheap <root> <language> <runs>"),
    "filetimes": ("crate", "per-file extraction time of a real build: filetimes <root> <out.tsv> <threads> "
                  "[languages]; onefile and langcomments beside it; gen.py and series.sh drive onefile"),
    "wireprobe": ("crate", "builds and asks through the C ABI wire: rg --files <root> | wireprobe <root> <langs> "
                  "<threads> <cap>; at.sh builds it against another checkout; wirepair.py and flagged.py read its "
                  "output"),
    "rangecensus": ("go", "go/types census of range statements of a Go tree: go run . <tree> (GOPROXY=off)"),
    "kotlin": ("script", "the pinned Kotlin compiler on the pinned JDK, once setup compilers jdk kotlinc fetched them: "
               "run.sh kotlinc <file.kt> -d <dir>, then run.sh kotlin -cp <dir> <class>"),
    "phpfieldcensus": ("script", "PHP field census: apply census-*.sub in a scratch worktree, run census.py, join.py"),
    "through": ("scratch", "callers a walk adds through a parent method: through.rs as crates/kartta-ffi/examples/; "
                "runall.sh runs it per configured tree, sample.py draws rows"),
    "filescope": ("scratch", "file-scope listings: apply census.sub, place filescope.rs in "
                  "crates/kartta-ffi/examples/, draw.py samples"),
    "outside": ("scratch", "find_implementations of parents outside the graph: apply census.sub and example.sub, cargo "
                "build --release --locked --example outside -p kartta-ffi, then outside <root> <out.tsv> "
                "[language,...]; draw.py samples, alias_census.py"),
    "refreshprobe": ("scratch", "Engine::refresh_paths behind no wire check: refreshprobe.rs in "
                     "crates/kartta-languages/examples/"),
    "cpprepair": ("scratch", "each C++ repair pass's copy of a file and the parse errors it leaves: apply passes.sub "
                  "and example.sub, cargo build --release --locked --example cpprepair -p kartta-lang-cpp, then "
                  "cpprepair [--copy] <file>..., or cpprepair --tally < <list> for a row per file"),
    "cppmarks": ("scratch", "the node that marks each C or C++ file as C++: apply marks.sub and example.sub, cargo "
                 "build --release --locked --example cppmarks -p kartta-lang-cpp, then cppmarks <file>... or "
                 "cppmarks < <list>"),
    "rust": ("script", "Rust impl census and sites over a tree, and crate manifests: implcensus.py, implsites.py, "
             "manifests.py"),
    "typescript": ("script", "what edges judge asks of the TypeScript checker: probe.mjs"),
    "csharp": ("script", "what edges judge asks of Roslyn: probe.cs"),
    "python": ("script", "what edges judge asks of Python's imports and method resolution order: probe.py"),
    "release": ("script", "release audits, kept as examples that RELEASING.md does not run: packaging (packagejob.py, "
                "check.py), link, musl and glibc-floor probes, and the Windows link images under windows/"),
    "abi": ("script", "C ABI audit, kept as an example: musl-build.sh and musl-probe.sh, the engine probe crate "
            "engineprobe/, the link probes under link/, and wirediff.py"),
}


def registry_packages(lock):
    return {(package["name"], package["version"]) for package in tomllib.loads(lock.read_text())["package"]
            if package.get("source", "").startswith("registry+")}


def pointed_at(manifest, crates):
    """The text of a probe's manifest with each path into `../../../crates` under the directory `crates`."""
    return manifest.replace('path = "../../../crates', f'path = "{crates.as_posix()}')


def build(name):
    kind, _ = CATALOGUE.get(name, (None, None))
    if kind not in ("crate", "go"):
        sys.exit(f"harness probe build: {name!r} is not a crate or Go probe; harness probe list says how to run it")
    work = harnesscfg.cache("probes", name)
    shutil.rmtree(work, ignore_errors=True)
    shutil.copytree(PROBES / name, work, ignore=shutil.ignore_patterns("target", "Cargo.lock"))
    if kind == "go":
        subprocess.run(["go", "build", "-o", str(work / name), "."], cwd=work, check=True,
                       env=dict(os.environ, GOPROXY="off"))
        print(work / name)
        return
    if not (work / "rust-toolchain.toml").exists():
        shutil.copy(harnesscfg.kartta() / "rust-toolchain.toml", work)
    manifest = work / "Cargo.toml"
    manifest.write_text(pointed_at(manifest.read_text(), harnesscfg.kartta() / "crates"))
    target = work / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    env.setdefault("CARGO_BUILD_JOBS", "4")
    fetch = ["cargo", "fetch", "--manifest-path", str(manifest)]
    lock = work / "Cargo.lock"
    committed = subprocess.run(["git", "ls-files", "--error-unmatch", "Cargo.lock"], cwd=PROBES / name,
                               capture_output=True).returncode == 0
    if committed:
        shutil.copy(PROBES / name / "Cargo.lock", lock)
        if subprocess.run([*fetch, "--locked"], cwd=work, env=env).returncode:
            sys.exit(f"harness probe build: cargo's error is above; where it cannot update the lock file, {name}'s "
                     "Cargo.lock no longer matches its Cargo.toml: renew it with `cargo update --workspace "
                     f"--manifest-path {(PROBES / name / 'Cargo.toml').as_posix()}` and commit it")
    else:
        checkout_lock = harnesscfg.kartta() / "Cargo.lock"
        shutil.copy(checkout_lock, lock)
        subprocess.run(fetch, cwd=work, env=env, check=True)
        stray = sorted(registry_packages(lock) - registry_packages(checkout_lock))
        if stray:
            names = ", ".join(f"{package} {version}" for package, version in stray)
            sys.exit(f"harness probe build: {name} resolves {names}, which the checkout's Cargo.lock does not pin; "
                     "write its requirement at the lock's version, or commit a Cargo.lock for the probe")
    subprocess.run(["cargo", "build", "--release", "--locked", "--manifest-path", str(manifest)], cwd=work, env=env,
                   check=True)
    print(target / "release")


def main(argv):
    if argv == ["list"]:
        width = max(map(len, CATALOGUE))
        for name, (kind, text) in CATALOGUE.items():
            print(f"{name:<{width}}  {kind:<7}  probes/{name}: {text}")
        return 0
    if len(argv) == 2 and argv[0] == "build":
        build(argv[1])
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
