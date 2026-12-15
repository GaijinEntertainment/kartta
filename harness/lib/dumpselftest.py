#!/usr/bin/env python3
"""usage: harness dump selftest

Checks which families `dump families` reads as `SAME by source` over a throwaway workspace under a temporary directory:
commits and an edited checkout of crates that depend on one another as the shipped language crates can. It builds and
dumps nothing, reads no configured tree and needs no configuration.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

MANIFESTS = {
    "Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n\n[workspace.dependencies]\n'
                  'kartta-lang-cpp = { version = "0.1.0", path = "crates/kartta-lang-cpp" }\n',
    "crates/kartta-lang-cpp/Cargo.toml": "",
    "crates/kartta-lang-dshl/Cargo.toml": "[dependencies]\nkartta-lang-cpp.workspace = true\n",
    "crates/kartta-lang-go/Cargo.toml": '[dev-dependencies]\nkartta-lang-cpp = { path = "../kartta-lang-cpp" }\n',
    "crates/kartta-lang-python/Cargo.toml": "[target.'cfg(unix)'.build-dependencies]\n"
                                            'kartta-lang-go = { path = "../kartta-lang-go" }\n',
    "crates/kartta-graph/Cargo.toml": "",
    "crates/kartta-mcp/Cargo.toml": "",
}


class SameBySource(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory(prefix="families-selftest.")
        cls.addClassCleanup(held.cleanup)
        cls.root = Path(held.name)
        cls.repo = cls.root / "kartta"
        for rel, text in MANIFESTS.items():
            crate = Path(rel).parent.name
            cls.write(rel, f'[package]\nname = "{crate}"\nversion = "0.1.0"\n\n{text}' if crate else text)
            if crate:
                cls.write(f"{Path(rel).parent}/src/lib.rs", "pub fn open() {}\n")
        cls.git("init", "-q", "-b", "main")
        cls.base = cls.commit("the workspace")
        (cls.root / "config.toml").write_text(
            f'[kartta]\ncheckout = "{cls.repo}"\n[paths]\ncache = "{cls.root / "cache"}"\n')
        os.environ["HARNESS_CONFIG"] = str(cls.root / "config.toml")
        os.environ.setdefault("HARNESS", "harness")
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import families
        cls.families = families

    @classmethod
    def git(cls, *args):
        return subprocess.run(["git", "-C", str(cls.repo), "-c", "user.name=selftest", "-c", "user.email=selftest@x",
                               *args], check=True, capture_output=True, text=True).stdout.strip()

    @classmethod
    def write(cls, rel, text):
        path = cls.repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    @classmethod
    def commit(cls, message):
        cls.git("add", "-A")
        cls.git("commit", "-q", "--allow-empty", "-m", message)
        return cls.git("rev-parse", "HEAD")

    def setUp(self):
        self.git("checkout", "-q", "--detach", self.base)
        self.git("reset", "-q", "--hard")

    def change(self, *rels):
        for rel in rels:
            self.write(rel, (self.repo / rel).read_text() + "// changed\n")
        return self.commit("a change")

    def dumped(self, rev_a, rev_b):
        differing, unchanged = self.families.unchanged_by_source(rev_a, rev_b)
        return differing, set(self.families.FAMILIES) - unchanged

    def test_a_crate_another_family_builds_from_dumps_both(self):
        head = self.change("crates/kartta-lang-cpp/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-lang-cpp"}, {"cpp", "dshl"}))

    def test_a_family_crate_dumps_no_family_it_builds_from(self):
        head = self.change("crates/kartta-lang-dshl/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-lang-dshl"}, {"dshl"}))

    def test_a_target_build_dependency_reached_by_relative_path_counts(self):
        head = self.change("crates/kartta-lang-go/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-lang-go"}, {"go", "python"}))

    def test_a_dev_dependency_builds_no_source_the_dump_runs(self):
        head = self.change("crates/kartta-lang-cpp/src/lib.rs")
        self.assertNotIn("go", self.dumped(self.base, head)[1])

    def test_a_dependency_one_side_adds_reads_the_same_in_either_order(self):
        self.write("crates/kartta-lang-go/Cargo.toml",
                   (self.repo / "crates/kartta-lang-go/Cargo.toml").read_text()
                   + "\n[dependencies]\nkartta-lang-cpp.workspace = true\n")
        head = self.change("crates/kartta-lang-cpp/src/lib.rs")
        expected = {"kartta-lang-cpp", "kartta-lang-go"}, {"cpp", "dshl", "go", "python"}
        self.assertEqual(self.dumped(self.base, head), expected)
        self.assertEqual(self.dumped(head, self.base), expected)

    def test_a_checkout_reads_its_uncommitted_manifests(self):
        self.write("crates/kartta-lang-go/Cargo.toml",
                   (self.repo / "crates/kartta-lang-go/Cargo.toml").read_text()
                   + "\n[dependencies]\nkartta-lang-cpp.workspace = true\n")
        self.write("crates/kartta-lang-cpp/src/lib.rs", "pub fn changed() {}\n")
        self.assertEqual(self.dumped(self.base, str(self.repo)),
                         ({"kartta-lang-cpp", "kartta-lang-go"}, {"cpp", "dshl", "go", "python"}))

    def test_a_shared_crate_dumps_every_family(self):
        head = self.change("crates/kartta-graph/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-graph"}, set(self.families.FAMILIES)))

    def test_a_frontend_or_a_test_dumps_no_family(self):
        self.write("crates/kartta-lang-cpp/tests/open.rs", "#[test]\nfn open() {}\n")
        head = self.change("crates/kartta-mcp/src/lib.rs")
        self.assertEqual(self.dumped(self.base, head), ({"kartta-mcp"}, set()))


def main():
    if "--help" in sys.argv[1:] or "-h" in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
