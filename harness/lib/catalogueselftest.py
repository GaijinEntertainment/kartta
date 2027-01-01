#!/usr/bin/env python3
"""usage: harness probe selftest

Checks the paths `probe build` writes into a probe's manifest for a checkout whose own path holds backslashes. Then it
builds throwaway probes on a throwaway crate of a checkout: one that commits no Cargo.lock builds on the checkout's, and
one whose own no longer matches stops with the command that renews it. It builds with the toolchain rust-toolchain.toml
pins, and needs no configuration.
"""
import contextlib
import io
import shutil
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path, PureWindowsPath
from unittest import mock

import catalogue
import harnesscfg

PROBE = """[package]
name = "{name}"
version = "0.0.0"
edition = "2024"

[workspace]

[dependencies]
held = {{ path = "../../../crates/held" }}
"""
LOCK = 'version = 4\n\n[[package]]\nname = "{name}"\nversion = "0.0.0"\n'


class Build(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="probe-selftest.", ignore_cleanup_errors=True)
        self.addCleanup(held.cleanup)
        self.root = Path(held.name).resolve()
        self.write("kartta/crates/held/Cargo.toml", '[package]\nname = "held"\nversion = "0.0.0"\nedition = "2024"\n')
        self.write("kartta/crates/held/src/lib.rs", "")
        self.write("kartta/Cargo.lock", LOCK.format(name="held"))
        shutil.copy(harnesscfg.ROOT.parent / "rust-toolchain.toml", self.root / "kartta")
        for name in ("unlocked", "stale"):
            self.write(f"probes/{name}/Cargo.toml", PROBE.format(name=name))
            self.write(f"probes/{name}/src/main.rs", "fn main() {}\n")
        self.write("probes/stale/Cargo.lock", LOCK.format(name="stale"))
        for args in (("init", "-q"), ("add", "probes")):
            subprocess.run(["git", "-C", str(self.root), *args], check=True, capture_output=True)
        config = {"kartta": {"checkout": str(self.root / "kartta")}, "paths": {"cache": str(self.root / "cache")}}
        for patch in (mock.patch.object(harnesscfg, "_loaded", config),
                      mock.patch.object(catalogue, "PROBES", self.root / "probes"),
                      mock.patch.object(catalogue, "CATALOGUE", dict.fromkeys(("unlocked", "stale"), ("crate", "")))):
            patch.start()
            self.addCleanup(patch.stop)

    def write(self, rel, text):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def test_a_manifest_points_into_a_checkout_whose_path_holds_backslashes(self):
        manifest = catalogue.pointed_at(PROBE.format(name="any"), PureWindowsPath(r"D:\github.com\kartta\crates"))
        self.assertEqual(tomllib.loads(manifest)["dependencies"]["held"]["path"], "D:/github.com/kartta/crates/held")

    def test_a_probe_without_a_lock_builds_on_the_checkout_s(self):
        with contextlib.redirect_stdout(io.StringIO()) as printed:
            catalogue.build("unlocked")
        self.assertTrue(list(Path(printed.getvalue().strip()).glob("unlocked*")))

    def test_a_lock_that_no_longer_matches_stops_the_build_with_its_renewal(self):
        with self.assertRaises(SystemExit) as stopped:
            catalogue.build("stale")
        manifest = (self.root / "probes/stale/Cargo.toml").as_posix()
        self.assertIn(f"`cargo update --workspace --manifest-path {manifest}`", str(stopped.exception))


if __name__ == "__main__":
    unittest.main()
