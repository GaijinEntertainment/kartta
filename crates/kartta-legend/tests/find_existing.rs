//! What `find_existing` answers for small trees, and that a refreshed engine answers as a fresh build does.

#![expect(
    clippy::unwrap_used,
    reason = "clippy's allow-unwrap-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build or edit is the assertion"
)]

use std::path::Path;
use std::sync::Arc;

use kartta::{BuildOptions, Engine, EngineOptions, FileReader};
use kartta_legend::{Documentation, Existing, find_existing};
use tempfile::TempDir;

struct Tree {
    root: TempDir,
    documentation: Arc<Documentation>,
    engine: Engine,
}

impl Tree {
    fn of(files: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        for (path, text) in files {
            write(root.path(), path, text);
        }
        let (documentation, engine) = built(root.path());
        Self {
            root,
            documentation,
            engine,
        }
    }

    fn asked(&self, phrasings: &[&str]) -> Existing<'_> {
        find_existing(&self.engine, &self.documentation, phrasings, 10).unwrap()
    }

    fn names(&self, phrasings: &[&str]) -> Vec<&str> {
        names(&self.asked(phrasings))
    }
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn built(root: &Path) -> (Arc<Documentation>, Engine) {
    let documentation = Arc::new(Documentation::new(&std::env::temp_dir()).unwrap());
    let mut index = BuildOptions::default();
    index.stamps = true;
    let mut options = EngineOptions::from(&index);
    options.reader = Some(Arc::clone(&documentation) as Arc<dyn FileReader>);
    let outcome = Engine::build(root, options, kartta_languages::all(), None).unwrap();
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    (documentation, outcome.engine)
}

fn names<'e>(existing: &Existing<'e>) -> Vec<&'e str> {
    let places = existing.places.iter();
    places
        .flat_map(|place| &place.definitions)
        .map(|documented| documented.definition.name)
        .collect()
}

fn paths<'e>(existing: &Existing<'e>) -> Vec<&'e str> {
    existing.places.iter().map(|place| place.path).collect()
}

const KETTLE: &str = "package kettle\n\n// Whistle tells the kitchen that the water boils.\n\
                      func Whistle(times int) {}\n";

#[test]
fn a_definition_is_found_by_what_documents_it() {
    let tree = Tree::of(&[
        ("kettle/kettle.go", KETTLE),
        ("lamp/lamp.go", "package lamp\n\nfunc Dim() {}\n"),
        (
            "oven.py",
            "@timed\ndef preheat(degrees):\n    \"\"\"Warm the baking chamber.\"\"\"\n",
        ),
    ]);

    let existing = tree.asked(&["water boils", "signal of boiling water"]);
    let found = &existing.places[0].definitions[0];
    assert_eq!(found.definition.name, "Whistle");
    assert_eq!(found.definition.signature, Some("func Whistle(times int)"));
    assert_eq!(
        found.summary.as_deref(),
        Some("Whistle tells the kitchen that the water boils.")
    );
    assert_eq!(tree.names(&["baking chamber"]), ["preheat"]);
}

#[test]
fn a_directory_answers_by_its_readme_and_by_its_package_comment() {
    let tree = Tree::of(&[
        ("pumps/README.md", "# Pumps\n\nMoves brine between tanks.\n"),
        ("pumps/a.ts", "export function start() {}\n"),
        (
            "c/c.go",
            "// Copyright Brine Ltd.\n\n// Package c grinds pepper.\npackage c\n",
        ),
        ("c/d.go", "package c\n\nfunc Do() {}\n"),
    ]);

    assert_eq!(tree.names(&["brine"]), ["start"]);
    assert_eq!(tree.names(&["pepper"]), ["Do"]);
}

#[test]
fn a_file_answers_by_the_summary_it_opens_with() {
    let tree = Tree::of(&[
        (
            "a.ts",
            "// Copyright Brine Ltd.\n// All rights reserved.\n\n/* Grinds pepper.\n *\n * Never salt. */\n\n\
             import { x } from './x';\n\nexport function start() {}\n",
        ),
        (
            "b.py",
            "#!/usr/bin/env python\n\"\"\"Peels ginger.\"\"\"\n\nimport os\n\ndef run():\n    pass\n",
        ),
        (
            "c.ts",
            "import { x } from './x';\n\n// Mashes garlic.\n\nexport function go() {}\n",
        ),
        (
            "d.cs",
            "\u{feff}// Slices radishes.\n\nusing System;\n\npublic class Plate {}\n",
        ),
        (
            "e.py",
            "\u{feff}\"\"\"Dices leeks.\"\"\"\n\nimport os\n\ndef fill():\n    pass\n",
        ),
    ]);

    assert_eq!(tree.names(&["pepper"]), ["start"]);
    assert_eq!(tree.names(&["ginger"]), ["run"]);
    assert_eq!(tree.names(&["radishes"]), ["Plate"]);
    assert_eq!(tree.names(&["leeks"]), ["fill"]);
    let unsaid = tree.asked(&["brine", "salt", "garlic"]);
    assert!(unsaid.places.is_empty());
}

#[test]
fn an_inner_comment_above_the_first_item_of_a_rust_file_documents_the_file() {
    let tree = Tree::of(&[(
        "mill.rs",
        "//! Grinds nutmeg.\npub fn start() {}\n\n/// Ends.\npub fn stop() {}\n",
    )]);

    let existing = tree.asked(&["nutmeg"]);
    let mut summaries: Vec<(&str, Option<&str>)> = (existing.places[0].definitions.iter())
        .map(|found| (found.definition.name, found.summary.as_deref()))
        .collect();
    summaries.sort_unstable();
    assert_eq!(summaries, [("start", None), ("stop", Some("Ends."))]);
}

#[test]
fn a_description_beside_a_license_is_kept_and_the_license_is_not() {
    const MIT: &str = "Permission is hereby granted, free of charge, to any person obtaining a copy\n * of this \
                       walnut software.\n *\n * The above copyright notice shall be included.\n";
    let boxed = "/******************************/\n/*  fry.h                     */\n/******************************/\n\
                 /*  This file is part of:     */\n/*        WALNUT ENGINE         */\n\
                 /******************************/\n/* Copyright (c) 2020 Walnut. */\n/*                            */\n\
                 /* THE WALNUTS ARE PROVIDED   */\n/* WITHOUT WARRANTY OF ANY    */\n/* KIND.                      */\n\
                 /******************************/\n\n#pragma once\n\n// Holds rambutans.\n\nint fry(void);\n";
    let apache = "# Copyright 2020 Foo\n#\n# Unless required by applicable walnut law, software\n# distributed under \
                  the License is distributed as it is.\n\n# Dries figs.\n\ndry() { :; }\n";
    let mit = format!("/*\n * {MIT} */\n\n#ifndef M\n\n/* Counts medlars. */\n\nint mill(void);\n");
    let tree = Tree::of(&[
        (
            "queue.h",
            "// SPDX-License-Identifier: GPL-2.0-only\n/*\n * Papaya queue helpers.\n *\n * Copyright (C) 2020 \
             Walnut Corp\n */\n\n#ifndef B\n#define B\n\nint queue(void);\n",
        ),
        (
            "parse.rs",
            "// SPDX-License-Identifier: MIT\n//! Guava parsing helpers.\n\npub fn parse() {}\n",
        ),
        (
            "press.rs",
            "// SPDX-License-Identifier: MIT\n/// Juices tangerines.\npub fn press() {}\n",
        ),
        (
            "slice.h",
            "/* Copyright (C) 2020 Walnut */\n/* Slices kiwis. */\nint slice(void);\n",
        ),
        (
            "cut.h",
            "/*\n * Copyright (C) 2020 Walnut\n *\n * Slices durians into pieces.\n */\nint cut(void);\n",
        ),
        (
            "store.h",
            "/*\n * src/store.h\n *\n * Stores quinces.\n * Copyright (C) 2020 Walnut\n */\n\n#ifndef S\n\nint \
             store(void);\n",
        ),
        (
            "boil.h",
            "// Walnut Engine 2\n// Copyright (C) 2020 Walnut\n#pragma once\n\n// Boils loquats.\n\nint boil(void);\n",
        ),
        ("fry.h", boxed),
        ("dry.sh", apache),
        ("mill.h", &mit),
        (
            "zest.py",
            "# Zests yuzus.\n\"\"\"Copyright 2020 Walnut.\"\"\"\n\nimport os\n\ndef zest():\n    pass\n",
        ),
    ]);

    for (fruit, path) in [
        ("papaya", "queue.h"),
        ("guava", "parse.rs"),
        ("tangerines", "press.rs"),
        ("kiwis", "slice.h"),
        ("durians", "cut.h"),
        ("quinces", "store.h"),
        ("loquats", "boil.h"),
        ("rambutans", "fry.h"),
        ("figs", "dry.sh"),
        ("medlars", "mill.h"),
        ("yuzus", "zest.py"),
    ] {
        assert_eq!(paths(&tree.asked(&[fruit])), [path], "{fruit}");
    }
    let summary = |fruit| {
        tree.asked(&[fruit]).places[0].definitions[0]
            .summary
            .clone()
    };
    assert_eq!(summary("tangerines").as_deref(), Some("Juices tangerines."));
    assert_eq!(summary("kiwis").as_deref(), Some("Slices kiwis."));
    assert_eq!(
        summary("durians").as_deref(),
        Some("Slices durians into pieces.")
    );
    assert!(tree.asked(&["walnut"]).places.is_empty());
}

#[test]
fn a_description_that_holds_a_mark_of_a_notice_inside_a_word_is_kept() {
    let tree = Tree::of(&[
        (
            "a.sh",
            "# Measures the reliability of figs.\n\na() { :; }\n",
        ),
        ("b.sh", "# Starts the RingPlayer for kiwis.\n\nb() { :; }\n"),
        ("c.sh", "# Replaces $identifier by limes.\n\nc() { :; }\n"),
        ("d.sh", "# Computes f(c) of plums.\n\nd() { :; }\n"),
    ]);

    for (fruit, path) in [
        ("figs", "a.sh"),
        ("kiwis", "b.sh"),
        ("limes", "c.sh"),
        ("plums", "d.sh"),
    ] {
        assert_eq!(paths(&tree.asked(&[fruit])), [path], "{fruit}");
    }
}

#[test]
fn a_docstring_answers_without_its_quotes_and_what_follows_them() {
    let tree = Tree::of(&[(
        "peel.py",
        "def one():\n    u'Peels longans.'\n\n\ndef two():\n    \"\"\"Peels lychees.\"\"\"  # noqa: D400\n\n\n\
         def three():\n    U\"\"\"\n    Peels \"salak\".\"\"\"  # noqa: D400\n",
    )]);

    for (fruit, summary) in [
        ("longans", "Peels longans."),
        ("lychees", "Peels lychees."),
        ("salak", "Peels \"salak\"."),
    ] {
        let existing = tree.asked(&[fruit]);
        let found = &existing.places[0].definitions[0];
        assert_eq!(found.summary.as_deref(), Some(summary));
    }
    assert!(tree.asked(&["noqa"]).places.is_empty());
}

#[test]
fn a_go_package_and_any_other_file_is_one_place() {
    let tree = Tree::of(&[
        ("spin/a.go", "package spin\n\nfunc SpinWheel() {}\n"),
        ("spin/b.go", "package spin\n\nfunc SpinDisk() {}\n"),
        ("spin/c.ts", "export function spinTop() {}\n"),
        ("spin/d.ts", "export function spinDrum() {}\n"),
    ]);

    let mut places = paths(&tree.asked(&["spin"]));
    places.sort_unstable();
    assert_eq!(places, ["spin", "spin/c.ts", "spin/d.ts"]);
}

#[test]
fn only_what_other_code_can_use_answers() {
    let tree = Tree::of(&[
        ("go.mod", "module example.com/m\n"),
        (
            "a/a.go",
            "package a\n\nfunc StirPaint() {}\n\nfunc stirGlue() {}\n",
        ),
        ("a/a_test.go", "package a\n\nfunc TestStirPaint() {}\n"),
        ("cmd/stir/main.go", "package main\n\nfunc StirAll() {}\n"),
        (
            "c/stir.h",
            "int stir_soup(void);\nstatic inline int stir_tea(void) { return 1; }\n",
        ),
        (
            "c/stir.c",
            "#include \"stir.h\"\n/* Stirs clockwise. */\nint stir_soup(void) { return 0; }\n\
             static int stir_once(void) { return 0; }\nint stir_alone(void) { return 0; }\n",
        ),
    ]);

    let existing = tree.asked(&["stir"]);
    let mut names = names(&existing);
    names.sort_unstable();
    assert_eq!(names, ["StirPaint", "stir_soup", "stir_tea"]);
    assert_eq!((existing.more_places, existing.more_definitions), (0, 0));
    let clockwise = tree.asked(&["clockwise"]);
    assert_eq!(paths(&clockwise), ["c/stir.h"]);
}

#[test]
fn what_a_function_holds_in_its_body_answers_nothing() {
    let tree = Tree::of(&[
        (
            "p/one.go",
            "package p\n\nfunc Boil() int { const Zucchini = 3; return Zucchini }\n",
        ),
        (
            "p/two.go",
            "package p\n\nfunc Fry() int {\n\tconst Zucchini = 3\n\treturn Zucchini\n}\n\nconst Marrow = 4\n",
        ),
        (
            "bowl.h",
            "inline int mix() {\n  struct Zucchini { int seeds; };\n  return 1;\n}\nint peel(); int slice();\n",
        ),
    ]);

    let existing = tree.asked(&["zucchini"]);
    assert!(existing.places.is_empty(), "{existing:?}");
    assert_eq!(tree.names(&["marrow"]), ["Marrow"]);
    assert_eq!(tree.names(&["slice"]), ["slice"]);
}

#[test]
fn a_c_source_answers_only_at_a_header_it_reaches() {
    let tree = Tree::of(&[
        ("c.h", "void read_blob(int a);\n"),
        (
            "d.c",
            "// Dragonfruit compression.\nvoid read_blob(double *buffer) {}\n",
        ),
        ("all.h", "#include \"f.h\"\n"),
        ("f.h", "void write_blob(void);\n"),
        (
            "f.c",
            "#include \"all.h\"\n\n// Gooseberry compression.\nvoid write_blob(void) {}\n",
        ),
        (
            "g.CPP",
            "#include \"all.h\"\n\n// Damson compression.\nvoid write_blob(void) {}\n",
        ),
    ]);

    assert!(tree.asked(&["dragonfruit"]).places.is_empty());
    assert_eq!(paths(&tree.asked(&["gooseberry"])), ["f.h"]);
    assert_eq!(paths(&tree.asked(&["damson"])), ["f.h"]);
}

#[test]
fn a_source_answers_at_the_overload_its_parameters_agree_with() {
    let tree = Tree::of(&[
        (
            "api.h",
            "void read_blob(int a);\nvoid read_blob(double *, int);\nvoid read_blob(double *);\n",
        ),
        (
            "api.cpp",
            "#include \"api.h\"\n\n// Dragonfruit compression.\nvoid read_blob(double *buffer) {}\n",
        ),
    ]);

    let existing = tree.asked(&["dragonfruit"]);
    assert_eq!(existing.places[0].definitions[0].definition.line, 3);
}

#[test]
fn a_declaration_without_documentation_shows_that_of_the_definition() {
    let tree = Tree::of(&[
        (
            "api.h",
            "void grab(double *b);\n\n// Peels a pomelo.\nvoid peel(double *b);\n",
        ),
        (
            "api.cpp",
            "#include \"api.h\"\n\n// Squeezes a tamarind.\nvoid grab(double *b) {}\n\n\
             // Cuts a pomelo open.\nvoid peel(double *b) {}\n",
        ),
    ]);

    for (need, line, signature, summary) in [
        (
            "tamarind",
            1,
            "void grab(double *b)",
            "Squeezes a tamarind.",
        ),
        ("grab", 1, "void grab(double *b)", "Squeezes a tamarind."),
        ("pomelo", 4, "void peel(double *b)", "Peels a pomelo."),
    ] {
        let existing = tree.asked(&[need]);
        assert_eq!(paths(&existing), ["api.h"], "{need}");
        let found = &existing.places[0].definitions[0];
        assert_eq!(found.definition.line, line, "{need}");
        assert_eq!(found.definition.signature, Some(signature), "{need}");
        assert_eq!(found.summary.as_deref(), Some(summary), "{need}");
    }
}

#[test]
fn a_definition_whose_file_changed_since_it_was_indexed_is_listed_without_documentation() {
    let mango = "/** Peels a mango. */\nexport function peel() {}\n";
    let tree = Tree::of(&[("peel.ts", mango)]);
    let nutmeg = "/** Grates a nutmeg. */\nexport function grate() {}\n\n";
    write(tree.root.path(), "peel.ts", &format!("{nutmeg}{mango}"));

    let existing = tree.asked(&["mango"]);
    let found = &existing.places[0].definitions[0];
    assert_eq!(found.definition.name, "peel");
    assert_eq!(found.summary, None);
}

#[test]
fn definitions_no_header_declares_take_no_room_from_the_others() {
    let many: Vec<String> = (0..1501)
        .map(|n| format!("void blueberry_{n}(void) {{}}"))
        .collect();
    let tree = Tree::of(&[
        ("many.c", &many.join("\n")),
        (
            "other.h",
            "// Saves blueberry items from another folder.\nvoid save(void);\n",
        ),
    ]);

    assert_eq!(tree.names(&["blueberry"]), ["save"]);
}

#[test]
fn vendored_code_goes_after_the_trees_own() {
    let tree = Tree::of(&[
        (
            "third_party/peel/peel.ts",
            "/** Peels fruit. */\nexport function peelFruit() {}\n",
        ),
        (
            "src/knife.ts",
            "/** Cuts and can peel. */\nexport function cut() {}\n",
        ),
    ]);

    let existing = tree.asked(&["peel fruit", "peelFruit"]);
    assert_eq!(
        paths(&existing),
        ["src/knife.ts", "third_party/peel/peel.ts"]
    );
    let vendored: Vec<bool> = existing.places.iter().map(|place| place.vendored).collect();
    assert_eq!(vendored, [false, true]);
}

#[test]
fn generated_code_is_in_no_answer_and_in_no_count() {
    let tree = Tree::of(&[
        (
            "gen/peel.go",
            "// Code generated by peelgen. DO NOT EDIT.\n\npackage gen\n\nfunc PeelFruit() {}\n",
        ),
        (
            "web/peel.gen.ts",
            "/** Peels fruit. */\nexport function peelFruit() {}\n",
        ),
        ("c/peel.gen.h", "int peel_fruit(void);\n"),
        (
            "c/peel.c",
            "#include \"peel.gen.h\"\n\n/* Peels fruit. */\nint peel_fruit(void) { return 0; }\n",
        ),
        (
            "src/knife.ts",
            "/** Cuts and can peel. */\nexport function cut() {}\n",
        ),
    ]);

    let existing = tree.asked(&["peel fruit"]);
    assert_eq!(paths(&existing), ["src/knife.ts"]);
    assert_eq!((existing.more_places, existing.more_definitions), (0, 0));
}

#[test]
fn a_generated_file_of_a_go_package_says_nothing_of_the_package() {
    let tree = Tree::of(&[
        ("bowl/bowl.go", "package bowl\n\nfunc Stir() {}\n"),
        (
            "bowl/eggs.go",
            "// Code generated by egggen. DO NOT EDIT.\n\n// Package bowl whisks eggs.\npackage bowl\n\n\
             func StirEggs() {}\n",
        ),
        (
            "bowl/milk.pb.go",
            "// Package bowl froths milk.\npackage bowl\n\nfunc StirMilk() {}\n",
        ),
    ]);

    assert_eq!(tree.names(&["stir"]), ["Stir"]);
    for need in ["whisk eggs", "froth milk"] {
        assert!(tree.asked(&[need]).places.is_empty(), "{need}");
    }
}

#[test]
fn what_a_unity_project_takes_from_others_goes_after_the_trees_own() {
    let zip = "/** Packs a zip archive. */\npublic class ZipArchive {}\n";
    let tree = Tree::of(&[
        ("game/Assets/Plugins/Zip/Zip.cs", zip),
        ("game/Packages/com.example.zip/Zip.cs", zip),
        (
            "game/Assets/Scripts/Bag.cs",
            "public class Bag { public void Zip() {} }\n",
        ),
        ("server/Packages/Zip.cs", "public class Zip {}\n"),
    ]);

    let existing = tree.asked(&["zip archive"]);
    let vendored: Vec<&str> = (existing.places.iter())
        .filter(|place| place.vendored)
        .map(|place| place.path)
        .collect();
    assert_eq!(
        vendored,
        [
            "game/Assets/Plugins/Zip/Zip.cs",
            "game/Packages/com.example.zip/Zip.cs"
        ]
    );
    assert_eq!(existing.places.len(), 4);
    assert!(existing.places[2..].iter().all(|place| place.vendored));
}

#[test]
fn a_source_of_the_tree_that_answers_at_a_vendored_header_goes_after_the_trees_own() {
    let tree = Tree::of(&[
        ("external/zest.h", "int zest_lemon(void);\n"),
        (
            "src/zest.c",
            "#include \"../external/zest.h\"\n\n/* Grates citrus peel. */\nint zest_lemon(void) { return 0; }\n",
        ),
        ("src/knife.h", "int cut_citrus(void);\n"),
    ]);

    let existing = tree.asked(&["grate citrus peel"]);
    assert_eq!(paths(&existing), ["src/knife.h", "external/zest.h"]);
    assert!(existing.places[1].vendored);
}

#[test]
fn an_answer_counts_what_its_limit_left_out() {
    let knit = "export function knit() {}\nexport function purl() {}\n";
    let wide = "export function a() {}\nexport function b() {}\nexport function c() {}\nexport function d() {}\n";
    let tree = Tree::of(&[
        ("scarf/a.ts", wide),
        ("scarf/b.ts", wide),
        ("scarf/c.ts", knit),
        ("scarf/d.ts", knit),
    ]);

    let existing = find_existing(&tree.engine, &tree.documentation, &["scarf"], 2).unwrap();
    assert_eq!(existing.places.len(), 2);
    assert_eq!(names(&existing).len(), 6);
    assert_eq!(existing.more_places, 2);
    assert_eq!(existing.more_definitions, 6);
}

#[test]
fn an_answer_counts_what_a_place_and_what_a_header_left_out() {
    let tree = Tree::of(&[
        (
            "wide.ts",
            "export function ropeA() {}\nexport function ropeB() {}\nexport function ropeC() {}\n\
             export function ropeD() {}\n",
        ),
        ("knot.h", "void tie(void);\n"),
        (
            "knot.c",
            "#include \"knot.h\"\n\n// Ties a rope to a post with a loop of another cord.\nvoid tie(void) {}\n",
        ),
    ]);
    let left_out = |limit| {
        let existing = find_existing(&tree.engine, &tree.documentation, &["rope"], limit).unwrap();
        (existing.more_places, existing.more_definitions)
    };

    assert_eq!(paths(&tree.asked(&["rope"])), ["wide.ts", "knot.h"]);
    assert_eq!(left_out(2), (0, 1));
    assert_eq!(left_out(1), (1, 2));
}

#[test]
fn a_word_counts_for_each_phrasing_that_holds_it() {
    let tree = Tree::of(&[
        ("a.ts", "export function velvet() {}\n"),
        ("b.ts", "export function curtain() {}\n"),
    ]);

    assert_eq!(
        tree.names(&["velvet", "curtain", "curtain rail"]),
        ["curtain", "velvet"]
    );
    assert_eq!(
        tree.names(&["velvet", "curtain", "velvet cloth"]),
        ["velvet", "curtain"]
    );
}

#[test]
fn a_rare_word_counts_more_than_a_common_one() {
    let tree = Tree::of(&[
        ("a.ts", "export function openValve() {}\n"),
        ("b.ts", "export function openDoor() {}\n"),
        ("c.ts", "export function openGate() {}\n"),
        ("d.ts", "export function siphon() {}\n"),
    ]);

    assert_eq!(tree.names(&["open siphon"])[0], "siphon");
}

#[test]
fn two_words_of_a_phrasing_meet_a_name_that_writes_them_as_one() {
    let tree = Tree::of(&[
        ("a.go", "package a\n\nfunc Teapot() {}\n"),
        ("b/b.go", "package b\n\nfunc Bowl() {}\n"),
    ]);

    assert_eq!(tree.names(&["a tea pot"]), ["Teapot"]);
}

#[test]
fn a_phrasing_that_is_a_name_puts_its_definition_first() {
    let tree = Tree::of(&[
        (
            "kettle.ts",
            "/** Boils water in a kettle. */\nexport function boilWater() {}\n",
        ),
        ("tea.ts", "export function pourTea() {}\n"),
        ("milk.ts", "export function pourMilk() {}\n"),
        ("size.ts", "export function cupSize() {}\n"),
        ("board.ts", "export function cupBoard() {}\n"),
        ("serve.ts", "export function pourCup() {}\n"),
        ("each.ts", "export function forEach() {}\n"),
        (
            "jug.rs",
            "pub struct Jug;\nimpl Jug {\n    pub fn pour(&self) {}\n}\n",
        ),
        (
            "ladle.rs",
            "/// Scoops boiling water.\npub struct Ladle;\nimpl Ladle {\n    /// Pours boiling water.\n    \
             pub fn pour(&self) {}\n}\n",
        ),
        (
            "Tray.cs",
            "namespace Kitchen;\npublic class Tray<TCup> {\n    public void Pour() {}\n}\n",
        ),
        ("TrayStand.cs", "public class TrayStand {}\n"),
    ]);

    for (phrasing, place, name) in [
        ("pourCup", "serve.ts", "pourCup"),
        ("forEach", "each.ts", "forEach"),
        ("Jug::pour", "jug.rs", "pour"),
        ("Jug.pour", "jug.rs", "pour"),
        ("Tray", "Tray.cs", "Tray`1"),
        ("Tray`1", "Tray.cs", "Tray`1"),
        ("Tray.Pour", "Tray.cs", "Pour"),
    ] {
        let existing = tree.asked(&["boil water", "kettle of boiling water", phrasing]);
        assert_eq!(paths(&existing)[..2], [place, "kettle.ts"], "{phrasing}");
        assert_eq!(names(&existing)[0], name, "{phrasing}");
    }
}

#[test]
fn names_put_the_same_definitions_first_in_any_order() {
    let tree = Tree::of(&[
        (
            "kettle.ts",
            "/** Boils water in a kettle. */\nexport function boilWater() {}\n",
        ),
        ("jug.ts", "export class Jug {\n  pour() {}\n}\n"),
        (
            "ladle.ts",
            "/** Scoops boiling water. */\nexport function pour() {}\n",
        ),
    ]);

    for order in [["pour", "Jug.pour"], ["Jug.pour", "pour"]] {
        let existing = tree.asked(&["boil water", "boiling water", order[0], order[1]]);
        assert_eq!(
            paths(&existing),
            ["ladle.ts", "jug.ts", "kettle.ts"],
            "{order:?}"
        );
    }
}

#[test]
fn a_name_many_definitions_share_puts_the_one_that_fits_the_need_first() {
    let tree = Tree::of(&[
        (
            "kettle.ts",
            "/** Boils water in a kettle. */\nexport function boilWater() {}\n",
        ),
        (
            "stove.ts",
            "/** Heats a kettle of water. */\nexport function heatKettle() {}\n",
        ),
        ("door.ts", "export function open() {}\n"),
        ("gate.ts", "export function open() {}\n"),
        (
            "lid.ts",
            "/** Lets water in. */\nexport function open() {}\n",
        ),
    ]);

    let existing = tree.asked(&["boil water in a kettle", "heat a kettle of water", "open"]);
    assert_eq!(
        paths(&existing),
        ["lid.ts", "kettle.ts", "stove.ts", "door.ts", "gate.ts"]
    );
}

#[test]
fn a_name_passes_over_a_definition_no_other_code_can_include() {
    let tree = Tree::of(&[
        (
            "hidden.c",
            "// Boils water in a kettle.\nvoid pour(void) {}\n",
        ),
        (
            "kettle.h",
            "// Boils water in a kettle.\nvoid boil(void);\n",
        ),
        ("cup.h", "void pour(void);\n"),
    ]);

    let existing = tree.asked(&["boil water", "kettle of boiling water", "pour"]);
    assert_eq!(paths(&existing), ["cup.h", "kettle.h"]);
}

#[test]
fn of_equals_the_one_more_files_name_goes_first() {
    let call = "import { brushTwice } from './z';\n\nfunction polish() {\n  brushTwice();\n}\n";
    let tree = Tree::of(&[
        ("a.ts", "export function brushOnce() {}\n"),
        ("z.ts", "export function brushTwice() {}\n"),
        ("u1.ts", call),
        ("u2.ts", call),
    ]);
    let twins = Tree::of(&[
        ("m/a.ts", "export function sweep() {}\n"),
        ("m/z.ts", "export function sweep() {}\n"),
    ]);

    assert_eq!(tree.names(&["brush"]), ["brushTwice", "brushOnce"]);
    assert_eq!(paths(&twins.asked(&["sweep"])), ["m/a.ts", "m/z.ts"]);
}

#[test]
fn a_name_that_many_files_define_for_themselves_goes_before_no_better_match() {
    let own_log = |name: &str| format!("log = open_log()\n\n\ndef {name}():\n    log.write()\n");
    let shelves: Vec<(String, String)> = (0..30)
        .map(|n| (format!("shelf_{n}.py"), own_log(&format!("dust_{n}"))))
        .collect();
    let mut files: Vec<(&str, &str)> = (shelves.iter())
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let bread = own_log("bake_bread");
    files.push(("bread.py", &bread));

    let tree = Tree::of(&files);
    assert_eq!(tree.names(&["bread"]), ["bake_bread", "log"]);
}

#[test]
fn equals_on_one_line_keep_the_order_of_their_file() {
    let overloads: Vec<String> = (0..200)
        .map(|n| format!("void fry(T{n} a, {} b);", ["int", "pan"][n % 2]))
        .collect();
    let tree = Tree::of(&[("stove.h", &overloads.join(" "))]);

    let existing = tree.asked(&["fry", "pan"]);
    let listed: Vec<Option<&str>> = (existing.places[0].definitions.iter())
        .map(|documented| documented.definition.signature)
        .collect();
    assert_eq!(
        listed,
        [
            Some("void fry(T1 a, pan b)"),
            Some("void fry(T3 a, pan b)"),
            Some("void fry(T5 a, pan b)")
        ]
    );
}

#[test]
fn a_need_no_word_of_the_tree_meets_answers_no_place() {
    let tree = Tree::of(&[("kettle/kettle.go", KETTLE)]);

    let existing = tree.asked(&["zebra", "the of and", "::"]);
    assert!(existing.places.is_empty());
    assert_eq!((existing.more_places, existing.more_definitions), (0, 0));
}

#[test]
fn a_refreshed_tree_answers_as_a_fresh_build_does() {
    let mut tree = Tree::of(&[
        ("kettle/kettle.go", KETTLE),
        ("kettle/README.md", "Boils water.\n"),
        (
            "tap/tap.go",
            "// Package tap runs water.\npackage tap\n\nfunc Open() {}\n",
        ),
        (
            "sink.ts",
            "/** Drains water. */\nexport function drain() {}\n",
        ),
        ("hose.h", "/* Carries water. */\nint hose(void);\n"),
    ]);
    let phrasings = ["water", "boil water in a kettle", "carry steam"];
    let agrees = |tree: &Tree, step: &str| {
        let (documentation, engine) = built(tree.root.path());
        let fresh = find_existing(&engine, &documentation, &phrasings, 10).unwrap();
        assert_eq!(
            format!("{:?}", tree.asked(&phrasings)),
            format!("{fresh:?}"),
            "{step}"
        );
    };
    agrees(&tree, "built");

    let steps: [(&str, &str, Option<&str>); 6] = [
        (
            "a file added",
            "pan.ts",
            Some("/** Steams water. */\nexport function steam() {}\n"),
        ),
        (
            "a file edited",
            "sink.ts",
            Some("\n\n/** Holds steam. */\nexport function plug() {}\n"),
        ),
        (
            "a README edited",
            "kettle/README.md",
            Some("Steams milk, for a change.\n"),
        ),
        (
            "a README added",
            "tap/README.md",
            Some("Water and steam for a kitchen.\n"),
        ),
        (
            "a package comment removed",
            "tap/tap.go",
            Some("package tap\n\nfunc Open() {}\n"),
        ),
        ("a file removed", "hose.h", None),
    ];
    for (step, path, text) in steps {
        match text {
            Some(text) => write(tree.root.path(), path, text),
            None => std::fs::remove_file(tree.root.path().join(path)).unwrap(),
        }
        tree.engine.refresh_paths([path], None).unwrap();
        agrees(&tree, step);
    }
    assert_eq!(tree.names(&["plug that holds steam"])[0], "plug");
}
