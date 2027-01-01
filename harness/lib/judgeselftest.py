#!/usr/bin/env python3
"""usage: harness edges judge-selftest

Runs `edges judge` per language over a small tree and two dumps that hold a right, a wrong and an unsettled row of each
side, as `calls` and `sites` write them, and checks the table, the reasons and the wrong rows it draws. Then it checks
what each language's probe names for the constructs of the language. TypeScript and C# are skipped, with a line that
says why, where `harness setup compilers` has not fetched what runs them; Python needs no configuration.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import judge
import setup

ROUTER = Path(__file__).resolve().parent.parent / "harness"


class Judged(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix="judge-selftest.")
        self.addCleanup(held.cleanup)
        self.root = Path(held.name).resolve()

    def write(self, files):
        for name, text in files.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")

    def judge(self, language, base, head, *args):
        self.write({"base.tsv": "".join(base), "head.tsv": "".join(head)})
        return subprocess.run([sys.executable, str(ROUTER), "edges", "judge", language, str(self.root / "tree"),
                               str(self.root / "base.tsv"), str(self.root / "head.tsv"), *args], capture_output=True,
                              encoding="utf-8")

    def check_each_verdict(self, language, row, settled, unsettled, meant, other, reason):
        """Judges a dump of each side where the lines `settled` and `unsettled` write one name, and `row` writes the
        row that binds a line to a definition: `meant`, which the language names at the settled lines, or `other`."""
        bound = {"added": (None, meant), "removed": (other, None), "moved": (other, meant)}
        wrong = {"added": (None, other), "removed": (meant, None), "moved": (meant, other)}
        base, head, places = [], [], iter(settled)
        for side, line in zip(judge.SIDES, unsettled):
            for at, pair in ((next(places), bound[side]), (next(places), wrong[side]), (line, bound[side])):
                for dump, definition in zip((base, head), pair):
                    if definition:
                        dump.append(row(at, *definition))
        done = self.judge(language, base, head)
        self.assertEqual(done.returncode, 0, done.stderr)
        lines = done.stdout.splitlines()
        self.assertEqual(lines[:4], ["            rows   right   wrong  unsettled   share"] + [
            f"{side:<8}       3       1       1          1   50.0%" for side in judge.SIDES])
        self.assertEqual(lines[4:7], [f"unsettled {side}: 1 {reason}" for side in judge.SIDES])
        return lines[7:]

    def check_names(self, language, file, expected):
        """Checks the definitions and the reason the probe gives for each name of a line. A definition is its file, its
        first line and the line of its name, or its file and the one line that holds both."""
        said = judge.answers(language, self.root / "tree", {(file, line, name) for line, name in expected})
        found = {place[1:]: ({tuple(each) for each in named if not each[0].startswith("..")}, reason)
                 for place, (named, reason) in said.items()}
        self.assertEqual(found, {place: ({(at, lines[0], lines[-1]) for at, *lines in names}, reason)
                                 for place, (names, reason) in expected.items()})


def skip_unless_fetched(language, *names):
    try:
        for name in names:
            setup.compiler(name)
    except SystemExit as stopped:
        print(f"SKIP {language}: {stopped}")
        raise unittest.SkipTest(str(stopped)) from None


class TypeScript(Judged):
    @classmethod
    def setUpClass(cls):
        skip_unless_fetched("typescript", "node", "typescript-npm")

    def test_a_row_of_each_side_gets_each_verdict(self):
        self.write({
            "tree/shape.ts": "export interface Shape {\n  sides: number;\n}\n"
                             "export interface Other {\n  sides: number;\n}\n",
            "tree/app.ts": "import type { Shape } from './shape';\nexport function use(shape: Shape, loose: any) {\n"
                           + "  shape.sides;\n" * 6 + "  loose.sides;\n" * 3 + "}\n",
        })
        drawn = self.check_each_verdict(
            "typescript",
            lambda line, name, at: f"app.ts\tuse\t2\tshape.ts\t{name}\t{at}\t85\t{line}\tread\tfield\n",
            range(3, 9), range(9, 12), ("Shape.sides", 2), ("Other.sides", 5), "the type of its value is any")
        self.assertEqual(drawn[:3], [
            "wrong added: 1 of 1, seed 203",
            "app.ts:4 sides -> Other.sides @ shape.ts:5; the language names shape.ts:2",
            "    | shape.sides;",
        ])

    def test_the_checker_names_members_types_values_and_constructors(self):
        self.write({
            "tree/tsconfig.json": '{"compilerOptions": {"strict": true}}',
            "tree/lib.ts": "export interface Shape {\n  sides: number;\n}\nexport function make(): Shape;\n"
                           "export function make(size?: number): Shape {\n  return { sides: 4 };\n}\n"
                           "export interface Shape {\n  name?: string;\n}\nexport const LIMIT = 4;\n",
            "tree/app.ts": "import { lost } from 'not-installed';\nimport { make as build, LIMIT } from './lib';\n"
                           "import type { Shape } from './lib';\nclass Box {\n  constructor(size: number) {}\n}\n"
                           "const shape: Shape = build();\nnew Box(LIMIT);\nconst { sides } = shape;\n"
                           "const other: Shape = { sides };\nlost.sides;\nbuild().sides;\nshape.gone;\n"
                           "const pad = (text: string) => text;\nclass Deep {\n  @mark\n  depth = 1;\n}\n"
                           "new Deep().depth;\n",
        })
        self.check_names("typescript", "app.ts", {
            (7, "Shape"): ([("lib.ts", 1), ("lib.ts", 8)], None),
            (7, "make"): ([("app.ts", 7), ("lib.ts", 1), ("lib.ts", 4), ("lib.ts", 5), ("lib.ts", 8)], None),
            (8, "Box"): ([("app.ts", 4), ("app.ts", 5)], None),
            (8, "LIMIT"): ([("lib.ts", 11)], None),
            (9, "sides"): ([("app.ts", 9), ("lib.ts", 2)], None),
            (10, "sides"): ([("app.ts", 9), ("app.ts", 10), ("lib.ts", 2)], None),
            (11, "sides"): ([], "the type of its value is not found, as where a package is not installed"),
            (12, "sides"): ([("lib.ts", 2)], None),
            (13, "gone"): ([], "the type of its value has no such member"),
            (14, "text"): ([], None),
            (19, "depth"): ([("app.ts", 16, 17)], None),
        })

    def test_a_string_literal_names_a_property(self):
        self.write({"tree/app.ts": "interface Box {\n  value: number;\n  other: number;\n}\n"
                                   "function use(box: Box, value: string) {\n  box['value'];\n"
                                   "  const made: Box = { 'value': 1 };\n  box[value];\n}\n"})
        row = "app.ts\tuse\t5\tapp.ts\tBox.{}\t{}\t85\t{}\tread\tfield\n".format
        for name, at, added in (("value", 2, "added          3       2       1          0   66.7%"),
                                ("other", 3, "added          3       0       3          0    0.0%")):
            lines = self.judge("typescript", [], [row(name, at, line) for line in (6, 7, 8)]).stdout.splitlines()
            self.assertEqual(lines[1], added)
            self.assertIn("app.ts:8 value" if name == "value" else "app.ts:6 other", " ".join(lines[5:]))


class CSharp(Judged):
    @classmethod
    def setUpClass(cls):
        skip_unless_fetched("csharp", "dotnet")

    def test_a_row_of_each_side_gets_each_verdict(self):
        self.write({
            "tree/Box.cs": "public class Box\n{\n    public Box(int size) { }\n    public Box(string name) { }\n}\n",
            "tree/Use.cs": "public class Use\n{\n    void Run()\n    {\n" + "        new Box(1);\n" * 6
                           + "        new Box(Lost.Size);\n" * 3 + "    }\n}\n",
        })
        drawn = self.check_each_verdict(
            "csharp",
            lambda line, name, at: f"Use.cs\tUse.Run\t3\t{line}\tBox\t<none>\ttrue\tBox.cs\t{name}\t{at}\t85\n",
            range(5, 11), range(11, 14), ("Box.Box", 3), ("Box.Box", 4), "no one symbol: OverloadResolutionFailure")
        self.assertEqual(drawn[:3], [
            "wrong added: 1 of 1, seed 203",
            "Use.cs:6 Box -> Box.Box @ Box.cs:4; the language names Box.cs:3, Box.cs:1",
            "    | new Box(1);",
        ])

    def test_roslyn_names_calls_constructions_and_uses(self):
        self.write({
            "tree/Shop.cs": "namespace Shop;\npublic partial class Shelf\n{\n    public int Size { get; set; }\n"
                            "    public void Put(int item) { }\n    public void Put(string item) { }\n}\n"
                            "public static class Extensions\n{\n    public static void Fill(this Shelf shelf) { }\n}\n"
                            "public class Low(int level);\npublic class High\n{\n    public High(int level) { }\n}\n",
            "tree/Part.cs": "namespace Shop;\npublic partial class Shelf\n{\n    [Obsolete]\n    private int\n"
                            "        held;\n    int Read() => held;\n}\n",
            "tree/Use.cs": "using Shop;\npublic class Use : Low\n{\n    Use() : base(1) { }\n    void Run()\n    {\n"
                           "        Shelf shelf = new();\n        shelf.Put(\"a\");\n        shelf.Fill();\n"
                           "        shelf.Size = 1;\n        shelf.Gone();\n        new List<Shelf>();\n#if LEFT_OUT\n"
                           "        shelf.Put(1);\n#endif\n    }\n}\n[Mark]\n"
                           "public class Top(int level) : High(level);\n"
                           "public class MarkAttribute : System.Attribute { }\n",
        })
        self.check_names("csharp", "Use.cs", {
            (2, "Low"): ([("Shop.cs", 12)], None),
            (4, "Low"): ([("Shop.cs", 12)], None),
            (7, "Shelf"): ([("Shop.cs", 2), ("Part.cs", 2)], None),
            (8, "Put"): ([("Shop.cs", 6)], None),
            (9, "Fill"): ([("Shop.cs", 10)], None),
            (10, "Size"): ([("Shop.cs", 4)], None),
            (11, "Gone"): ([], "its symbol is not found, as where a package is not installed"),
            (12, "List"): ([], None),
            (14, "Put"): ([], "the line writes no name, as under an #if that the build leaves out"),
            (18, "MarkAttribute"): ([("Use.cs", 20)], None),
            (19, "High"): ([("Shop.cs", 13), ("Shop.cs", 15)], None),
        })
        self.check_names("csharp", "Part.cs", {(7, "held"): ([("Part.cs", 4, 6)], None)})


class Python(Judged):
    def test_a_row_of_each_side_gets_each_verdict(self):
        self.write({
            "tree/shape.py": "class Shape:\n    def area(self):\n        pass\n\n\ndef area():\n    pass\n\n\n"
                             "open(__file__ + '.ran', 'w').close()\n",
            "tree/app.py": "from shape import Shape\n\n\nclass Square(Shape):\n    def run(self, other):\n"
                           + "        self.area()\n" * 6 + "        other.area()\n" * 3,
        })
        drawn = self.check_each_verdict(
            "python", lambda line, name, at: f"app.py\tapp.Square.run\t5\t{line}\tarea\tself\tfalse\t"
                                             f"shape.py\t{name}\t{at}\t85\n",
            range(6, 12), range(12, 15), ("shape.Shape.area", 2), ("shape.area", 6),
            "only the type of its value tells")
        self.assertEqual(drawn[:3], [
            "wrong added: 1 of 1, seed 203",
            "app.py:7 area -> shape.area @ shape.py:6; the language names shape.py:2",
            "    | self.area()",
        ])
        self.assertFalse((self.root / "tree/shape.py.ran").exists())

    def test_a_global_statement_of_a_module_changes_no_name(self):
        row = "app.py\tapp\t1\tbridge.py\tbridge.Child\t1\t85\t{}\tread\tclass\n".format
        for line, statement in ((2, ""), (3, "global Child\n")):
            self.write({"tree/bridge.py": "class Child:\n    pass\n",
                        "tree/app.py": f"{statement}from bridge import Child\nChild()\n"})
            lines = self.judge("python", [], [row(line)]).stdout.splitlines()
            self.assertEqual(lines[1], "added          1       1       0          0  100.0%")

    def test_a_name_that_holds_super_leads_to_the_next_class(self):
        self.write({"tree/app.py": "class Base:\n    def area(self):\n        pass\n\n\nclass Kid(Base):\n"
                                   "    def area(self):\n        above = super()\n        above.area()\n"})
        self.check_names("python", "app.py", {(9, "above"): ({("app.py", 8)}, None),
                                              (9, "area"): ({("app.py", 2)}, None)})

    def test_imports_and_the_method_resolution_order_name_definitions(self):
        self.write({
            "tree/pkg/__init__.py": "from .core import Base as Root, make\nfrom .stars import *\nfrom . import core\n",
            "tree/pkg/core.py": "import json\n\n\nclass Base:\n    def __init__(self):\n        self.width = 2\n\n"
                                "    def area(self):\n        pass\n\n    @property\n    def side(self):\n"
                                "        pass\n\n    @side.setter\n    def side(self, value):\n        pass\n\n\n"
                                "class Mixin(Base):\n    def area(self):\n        pass\n\n\ndef make():\n    pass\n"
                                "\n\ndef make(size):\n    return json.dumps(size)\n\n\ndef area():\n    pass\n\n\n"
                                "class Plain(Base):\n    def area(self):\n        super().area()\n        area()\n",
            "tree/pkg/stars.py": "def star():\n    pass\n\n\ndef left():\n    pass\n\n\n__all__ = ['star']\n",
            "tree/pkg/app.py": "import pkg.core\nfrom missing import Lost\nfrom . import Root, make as build, star\n"
                               "from .core import Mixin\n\n\nclass Kid(Mixin, Root):\n    def run(self, other):\n"
                               "        self.area()\n        super().side\n        self.width\n        build()\n"
                               "        pkg.core.make(1)\n        star()\n        Lost()\n"
                               "        return Kid.area(other)\n\n\nclass Gone(Lost):\n    def run(self):\n"
                               "        self.run()\n        self.area()\n        self.run().area()\n        len([])\n"
                               "\n\nRoom = Kid\nRoom.area(Room)\npkg.left()\n",
        })
        self.check_names("python", "pkg/app.py", {
            (0, "file"): ([("pkg/__init__.py", 0, 1), ("pkg/core.py", 0, 1)], None),
            (3, "star"): ([("pkg/stars.py", 1)], None),
            (9, "area"): ([("pkg/core.py", 21)], None),
            (10, "side"): ([("pkg/core.py", 11, 12), ("pkg/core.py", 15, 16)], None),
            (11, "width"): ([("pkg/core.py", 6)], None),
            (12, "make"): ([("pkg/core.py", 29)], None),
            (13, "make"): ([("pkg/core.py", 29)], None),
            (14, "star"): ([("pkg/stars.py", 1)], None),
            (15, "Lost"): ([], None),
            (16, "area"): ([("pkg/core.py", 21)], None),
            (21, "run"): ([("pkg/app.py", 20)], None),
            (22, "area"): ([], "a base class is not found, as where a package is not installed"),
            (23, "area"): ([], "only the type of its value tells"),
            (24, "len"): ([], None),
            (28, "Room"): ([("pkg/app.py", 7), ("pkg/app.py", 27)], None),
            (28, "area"): ([("pkg/core.py", 21)], None),
            (29, "left"): ([], "its module writes no such name"),
        })
        self.check_names("python", "pkg/core.py", {
            (39, "area"): ([("pkg/core.py", 8)], None),
            (40, "area"): ([("pkg/core.py", 33)], None),
        })


class Report(Judged):
    def test_a_side_with_most_rows_unsettled_says_so_and_a_change_of_tier_moves_no_row(self):
        self.write({"tree/app.py": "def area(other):\n    other.area()\n    area(1)\n"})
        row = "app.py\tapp.area\t1\tapp.py\tapp.area\t1\t{}\t{}\tread\tfunc\n".format
        done = self.judge("python", [row(70, 3)], [row(95, 3), row(95, 2), row(95, 2)])
        self.assertEqual(done.stdout.splitlines(), [
            "            rows   right   wrong  unsettled   share",
            "added          2       0       0          2       -  more than half unsettled",
            "removed        0       0       0          0       -",
            "moved          0       0       0          0       -",
            "unsettled added: 2 only the type of its value tells",
        ])

    def test_a_sites_row_is_read_by_each_name_of_its_line(self):
        self.write({"tree/app.py": "from shape import area as measure\n\n\narea = [measure]\n",
                    "tree/shape.py": "def area():\n    pass\n"})
        lines = self.judge("python", [], ["app.py\tapp\t1\tshape.py\tshape.area\t1\t85\t4\tread\tfunc\n"])
        self.assertEqual(lines.stdout.splitlines()[1], "added          1       1       0          0  100.0%")

    def test_an_includes_row_is_judged_by_the_files_that_the_imports_lead_to(self):
        self.write({"tree/app.py": "from shape import area\n", "tree/shape.py": "area = 1\n", "tree/side.py": ""})
        row = "app.py\tincludes\t0\t{}\tfile\t0\t0\t0\n".format
        lines = self.judge("python", [], [row("shape.py"), row("side.py")]).stdout.splitlines()
        self.assertEqual(lines[1], "added          2       1       1          0   50.0%")
        self.assertEqual(lines[5:], ["app.py:0 file -> file @ side.py:0; the language names shape.py:1"])

    def test_the_wrong_rows_are_drawn_by_the_seed(self):
        self.write({"tree/app.py": "def area():\n    pass\n\n\ndef side():\n" + "    area()\n" * 20})
        rows = [f"app.py\tapp.side\t5\tapp.py\tapp.side\t5\t85\t{line}\tread\tfunc\n" for line in range(6, 26)]
        first, again, other = (self.judge("python", [], rows, "--sample", "3", "--seed", seed).stdout.splitlines()
                               for seed in ("1", "1", "2"))
        self.assertEqual(first[4], "wrong added: 3 of 20, seed 1")
        self.assertEqual(len(first), 11)
        self.assertEqual(first, again)
        self.assertNotEqual(first[5:], other[5:])

    def test_an_edges_dump_is_refused(self):
        self.write({"tree/app.py": "def area():\n    area()\n"})
        edges = "app.py\tapp.area\t1\tapp.py\tapp.area\t1\t85\t2\tfunc\n"
        for base, head in (([edges], []), ([], [edges])):
            done = self.judge("python", base, head)
            self.assertEqual((done.returncode, done.stdout), (1, ""))
            self.assertRegex(done.stderr, r"^\S+: a row of 9 cells; pass two dumps of `--bin calls` or `sites`.*\n$")


if __name__ == "__main__":
    unittest.main()
