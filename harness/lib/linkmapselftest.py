#!/usr/bin/env python3
"""usage: harness time linkmap-selftest

Checks what `time linkmap` reads from a fixture ld64 link map: each symbol counted in the section that holds it and
against the crate of the file that defines it, an archive member with or without its index, a Rust object of a crate
and of the bin, what the linker synthesized, and none of what it dead stripped. It reads a fixture, so it needs no
cargo and no linker.
"""
import contextlib
import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import linkmap  # noqa: E402

MAP = """# Path: /tmp/target/release/kartta-mcp
# Arch: arm64
# Object files:
[  0] linker synthesized
[  1] /tmp/target/release/deps/kartta_mcp.kartta_mcp.393554c97f51ba31-cgu.0.rcgu.o
[  2] /tmp/target/release/deps/libtree_sitter_rust-5175fa546dd48401.rlib(e3b1d530bc9cf22b-parser.o)
[  3] /tmp/target/deps/libkartta_graph-0fe4ffb2553716c7.rlib[4](kartta_graph-0fe4ffb2553716c7.k.e618-cgu.0.rcgu.o)
[  4] /usr/lib/libSystem.tbd
[  5] /tmp/target/release/build/out/libgrammar.a[2](scanner.o)
# Sections:
# Address	Size    	Segment	Section
0x100001000	0x00000100	__TEXT	__text
0x100001100	0x00001000	__TEXT	__const
0x100004000	0x00000040	__DATA	__data
# Symbols:
# Address	Size    	File  Name
0x100000000	0x00000000	[  0] __mh_execute_header
0x100001000	0x00000020	[  1] _main
0x100001020	0x00000060	[  3] __ZN12kartta_graph7resolve17h0123456789abcdefE
0x100001080	0x00000080	[  2] _ts_lex
0x100001100	0x00000C00	[  2] _ts_parse_table
0x100001D00	0x00000300	[  5] _scanner_table
0x100004000	0x00000010	[  0] __dyld_private
0x100004010	0x00000020	[  4] _environ_ptr
# Dead Stripped Symbols:
#        	Size    	File  Name
<<dead>> 	0x00000400	[  2] _ts_unused_table
"""


class LinkMap(unittest.TestCase):
    def report(self, *args):
        """`time linkmap` over the fixture map with `args`: its exit code and its lines."""
        with tempfile.TemporaryDirectory(prefix="linkmap-selftest.") as held:
            path = Path(held) / "bin.map"
            path.write_text(MAP)
            real, out, code = sys.argv, io.StringIO(), None
            sys.argv = ["linkmap.py", str(path), *args]
            try:
                with contextlib.redirect_stdout(out):
                    linkmap.main()
            except SystemExit as exited:
                code = exited.code
            finally:
                sys.argv = real
        return code, out.getvalue().splitlines()

    def test_names_the_crate_and_object_of_each_kind_of_file(self):
        rust_object = "kartta_mcp-0123456789abcdef.kartta_mcp.393554c97f51ba31-cgu.0.rcgu.o"
        member = "kartta_graph-0fe4ffb2553716c7.x-cgu.00.rcgu.o"
        self.assertEqual(
            [linkmap.origin(path) for path in (
                "linker synthesized",
                "/t/deps/kartta_mcp.kartta_mcp.393554c97f51ba31-cgu.0.rcgu.o",
                f"/t/deps/{rust_object}",
                "/t/deps/libtree_sitter_rust-5175fa546dd48401.rlib(e3b1d530bc9cf22b-parser.o)",
                f"/t/deps/libkartta_graph-0fe4ffb2553716c7.rlib[4]({member})",
                "/t/out/libgrammar.a[2](scanner.o)",
                "/usr/lib/libSystem.tbd")],
            [("linker", "linker synthesized"),
             ("kartta_mcp", "kartta_mcp.kartta_mcp.393554c97f51ba31-cgu.0.rcgu.o"),
             ("kartta_mcp", rust_object),
             ("tree_sitter_rust", "libtree_sitter_rust-5175fa546dd48401.rlib(e3b1d530bc9cf22b-parser.o)"),
             ("kartta_graph", f"libkartta_graph-0fe4ffb2553716c7.rlib({member})"),
             ("grammar", "libgrammar.a(scanner.o)"),
             ("libSystem.tbd", "libSystem.tbd")])

    def test_counts_each_symbol_in_its_section_against_its_crate(self):
        code, out = self.report()
        self.assertIsNone(code)
        self.assertEqual(out[:13], [
            "sections: 3, 4416 bytes; symbols: 8 in 6 files",
            "          4096  __TEXT,__const  93.8% in symbols",
            "           256  __TEXT,__text  100.0% in symbols",
            "            64  __DATA,__data  75.0% in symbols",
            "crates: 6",
            "          3200  tree_sitter_rust  __TEXT,__const=3072 __TEXT,__text=128",
            "           768  grammar  __TEXT,__const=768",
            "            96  kartta_graph  __TEXT,__text=96",
            "            32  kartta_mcp  __TEXT,__text=32",
            "            32  libSystem.tbd  __DATA,__data=32",
            "            16  linker  __DATA,__data=16",
            "objects: the 6 largest of 6",
            "          3200  tree_sitter_rust  libtree_sitter_rust-5175fa546dd48401.rlib(e3b1d530bc9cf22b-parser.o)  "
            "__TEXT,__const=3072 __TEXT,__text=128",
        ])

    def test_top_cuts_the_objects_and_says_how_many_it_holds(self):
        code, out = self.report("--top", "2")
        self.assertEqual(out[out.index("objects: the 2 largest of 6") + 1:], [
            "          3200  tree_sitter_rust  libtree_sitter_rust-5175fa546dd48401.rlib(e3b1d530bc9cf22b-parser.o)  "
            "__TEXT,__const=3072 __TEXT,__text=128",
            "           768  grammar  libgrammar.a(scanner.o)  __TEXT,__const=768",
        ])

    def test_keeps_two_files_of_one_name_apart(self):
        objects = {1: "/one/parser.o", 2: "/two/parser.o"}
        sections = [(0x1000, 0x100, "__TEXT,__const")]
        in_section, by_crate, by_object, named = linkmap.attribute(objects, sections, [(0x1000, 0x40, 1),
                                                                                        (0x1040, 0x20, 2)])
        self.assertEqual(linkmap.table(by_object), [(1, 0x40, {"__TEXT,__const": 0x40}),
                                                    (2, 0x20, {"__TEXT,__const": 0x20})])
        self.assertEqual(named, {1: ("parser.o", "parser.o"), 2: ("parser.o", "parser.o")})

    def test_links_a_checkout_with_a_map_and_reads_it(self):
        asked = []

        def run(command, cwd, env):
            asked.append((command, cwd, env["CARGO_TARGET_DIR"], env["CARGO_BUILD_JOBS"]))
            Path(command[-1].split(",", 2)[2]).write_text(MAP)
            return subprocess.CompletedProcess(command, 0)

        with tempfile.TemporaryDirectory(prefix="linkmap-selftest.") as held:
            checkout, target = Path(held) / "checkout", Path(held) / "target"
            checkout.mkdir()
            target.mkdir()
            real, real_argv, out = linkmap.subprocess.run, sys.argv, io.StringIO()
            linkmap.subprocess.run, sys.argv = run, ["linkmap.py", str(checkout), str(target), "--threads", "3"]
            try:
                with contextlib.redirect_stdout(out):
                    linkmap.main()
            finally:
                linkmap.subprocess.run, sys.argv = real, real_argv
        map_path = (target / "kartta-mcp.map").resolve()
        self.assertEqual(asked, [(["cargo", "rustc", "--locked", "--profile", "release", "-p", "kartta-mcp", "--bin",
                                   "kartta-mcp", "--", "-C", f"link-arg=-Wl,-map,{map_path}"],
                                  str(checkout), str(target.resolve()), "3")])
        self.assertEqual(out.getvalue().splitlines()[:2],
                         [f"map: {map_path}", "sections: 3, 4416 bytes; symbols: 8 in 6 files"])

    def test_refuses_a_negative_top(self):
        with contextlib.redirect_stderr(io.StringIO()) as err:
            code, out = self.report("--top", "-1")
        self.assertEqual((code, out), (2, []))
        self.assertIn("--top takes 0 or more", err.getvalue())

    def test_refuses_a_file_that_is_no_link_map(self):
        with tempfile.TemporaryDirectory(prefix="linkmap-selftest.") as held:
            path = Path(held) / "not.map"
            path.write_text("hello\n")
            real, sys.argv = sys.argv, ["linkmap.py", str(path)]
            try:
                with self.assertRaises(SystemExit) as exited:
                    linkmap.main()
            finally:
                sys.argv = real
        self.assertEqual(exited.exception.code, "no section or no symbol table read: is it an ld64 link map?")


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])
