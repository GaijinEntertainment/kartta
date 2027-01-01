//! How a DSHL extraction resolves against the repository: the file each `include` names, by the build configurations
//! that search a directory above the including file, else by the nearest path that ends in its spelling, the file
//! beside the including file first for an HLSL `#include`, and an import where none does.

use kartta_lang::{Extraction, Language, MemoryRepository};
use kartta_lang_dshl::Dshl;

const TREE: [&str; 11] = [
    "game/shaders/shader_global.dshl",
    "game/shaders/water.dshl",
    "tool/shaders/shader_global.dshl",
    "tool/shaders/sky.dshl",
    "libs/render/shaders/gbuffer.dshl",
    "libs/render/shaders/decals/decal_inc.dshl",
    "libs/render/shaders/common.hlsl",
    "libs/render/shaders/decals/common.hlsl",
    "libs/render/shaders/fog.dshl",
    "other/a/shader_global.dshl",
    "shader_global.dshl",
];

fn resolve(source: &str, path: &str) -> Extraction {
    let dshl = Dshl::new();
    let tree = MemoryRepository::of_paths(TREE);
    let resolver = dshl.resolver(&tree);

    resolver.resolve(dshl.extract(source.as_bytes()), path, &tree)
}

fn includes(extraction: &Extraction) -> Vec<&str> {
    extraction
        .includes
        .iter()
        .map(|include| include.target.as_str())
        .collect()
}

fn imports(extraction: &Extraction) -> Vec<&str> {
    extraction
        .imports
        .iter()
        .map(|import| import.module.as_str())
        .collect()
}

#[test]
fn a_name_only_one_file_has_resolves_to_it() {
    let extraction = resolve("include \"gbuffer.dshl\"\n", "game/shaders/water.dshl");

    assert_eq!(includes(&extraction), ["libs/render/shaders/gbuffer.dshl"]);
}

#[test]
fn of_several_files_of_one_name_the_nearest_wins() {
    let in_game = resolve(
        "include \"shader_global.dshl\"\n",
        "game/shaders/water.dshl",
    );
    let in_tool = resolve("include \"shader_global.dshl\"\n", "tool/shaders/sky.dshl");

    assert_eq!(includes(&in_game), ["game/shaders/shader_global.dshl"]);
    assert_eq!(includes(&in_tool), ["tool/shaders/shader_global.dshl"]);
}

#[test]
fn the_file_at_the_spelled_path_wins_only_by_nearness() {
    let in_game = resolve(
        "include \"shader_global.dshl\"\n",
        "game/shaders/water.dshl",
    );
    let at_root = resolve("include \"shader_global.dshl\"\n", "main.dshl");

    assert_eq!(includes(&in_game), ["game/shaders/shader_global.dshl"]);
    assert_eq!(includes(&at_root), ["shader_global.dshl"]);
}

#[test]
fn files_equally_near_resolve_to_neither() {
    let extraction = resolve(
        "include \"shader_global.dshl\"\n",
        "libs/render/shaders/fog.dshl",
    );

    assert_eq!(includes(&extraction), Vec::<&str>::new());
    assert_eq!(imports(&extraction), ["shader_global.dshl"]);
}

#[test]
fn a_spelling_with_directories_matches_the_paths_that_end_in_it() {
    let extraction = resolve(
        "include \"decals/decal_inc.dshl\"\ninclude \"./gbuffer.dshl\"\n",
        "game/shaders/water.dshl",
    );

    assert_eq!(
        includes(&extraction),
        [
            "libs/render/shaders/decals/decal_inc.dshl",
            "libs/render/shaders/gbuffer.dshl"
        ]
    );
}

#[test]
fn a_spelling_that_climbs_is_relative_to_the_including_file() {
    let extraction = resolve(
        "include \"../fog.dshl\"\ninclude \"../../water.dshl\"\n",
        "libs/render/shaders/decals/decal_inc.dshl",
    );

    assert_eq!(includes(&extraction), ["libs/render/shaders/fog.dshl"]);
    assert_eq!(imports(&extraction), ["../../water.dshl"]);
}

#[test]
fn an_hlsl_include_takes_the_file_beside_its_includer_first() {
    let extraction = resolve(
        "shader s { hlsl(ps) {\n#include \"common.hlsl\"\n#include <missing.hlsl>\n} }\n",
        "libs/render/shaders/fog.dshl",
    );

    assert_eq!(includes(&extraction), ["libs/render/shaders/common.hlsl"]);
    assert_eq!(imports(&extraction), ["missing.hlsl"]);
    assert_eq!(extraction.imports[0].line, 3);
}

#[test]
fn an_hlsl_include_in_angle_brackets_takes_the_file_beside_its_includer_too() {
    let extraction = resolve(
        "shader s { hlsl(ps) {\n#include <common.hlsl>\n} }\n",
        "libs/render/shaders/fog.dshl",
    );

    assert_eq!(includes(&extraction), ["libs/render/shaders/common.hlsl"]);
}

#[test]
fn a_dshl_include_takes_no_file_for_sitting_beside_its_includer() {
    let extraction = resolve("include \"common.hlsl\"\n", "libs/render/shaders/fog.dshl");

    assert_eq!(includes(&extraction), Vec::<&str>::new());
    assert_eq!(imports(&extraction), ["common.hlsl"]);
}

#[test]
fn a_file_including_itself_adds_no_include() {
    let extraction = resolve("include \"water.dshl\"\n", "game/shaders/water.dshl");

    assert_eq!(includes(&extraction), Vec::<&str>::new());
    assert_eq!(imports(&extraction), Vec::<&str>::new());
}

const SAMPLES: [(&str, &str); 6] = [
    ("common/shaders/clouds.dshl", ""),
    ("common/shaders/fog.dshl", ""),
    ("samples/sky/shaders/source/clouds.dshl", ""),
    ("samples/sky/shaders/source/sun.dshl", ""),
    ("samples/gi/shaders/source/shadow.dshl", ""),
    ("samples/gi/shaders/source/deep/probe.dshl", ""),
];

fn taken_with(configurations: &[(&str, &str)], source: &str, path: &str) -> Option<String> {
    let dshl = Dshl::new();
    let tree = MemoryRepository::new(SAMPLES.iter().chain(configurations).copied());
    let extraction = (dshl.resolver(&tree)).resolve(dshl.extract(source.as_bytes()), path, &tree);

    (extraction.includes.first()).map(|include| include.target.clone())
}

const CLOUDS: &str = "include \"clouds.dshl\"\n";
const SHADOW: &str = "samples/gi/shaders/source/shadow.dshl";
const COMMON: Option<&str> = Some("common/shaders/clouds.dshl");
const SKY: Option<&str> = Some("samples/sky/shaders/source/clouds.dshl");

#[test]
fn the_directories_a_configuration_states_find_an_include_before_nearness() {
    let stated = "incDir:t=\"./source\"\nincDir:t=\"../../../common/shaders\"\n";
    for (name, content) in [
        ("include_dirs.blk", stated.to_owned()),
        ("quoted.blk", stated.replace("incDir", "\"incDir\"")),
        ("bare.blk", stated.replace('"', "")),
        ("windows.BLK", stated.replace('/', "\\")),
        (
            "source.blk",
            "source{\n  includePath:t=\"../../../common/shaders\"\n}\n".to_owned(),
        ),
        (
            "mounted.blk",
            "mountPoint:t=\"..\"\nincDir:t=\"../../common/shaders\"\n".to_owned(),
        ),
    ] {
        let path = format!("samples/gi/shaders/{name}");
        assert_eq!(
            taken_with(&[(&path, &content)], CLOUDS, SHADOW).as_deref(),
            COMMON,
            "{name}"
        );
    }
    assert_eq!(taken_with(&[], CLOUDS, SHADOW).as_deref(), SKY);

    let hlsl = "shader s { hlsl(ps) {\n#include \"clouds.dshl\"\n} }\n";
    assert_eq!(
        taken_with(&[("samples/gi/shaders/a.blk", stated)], hlsl, SHADOW).as_deref(),
        COMMON,
        "an HLSL include with no file beside its includer"
    );
    assert_eq!(taken_with(&[], hlsl, SHADOW).as_deref(), SKY);
}

#[test]
fn a_directory_no_configuration_states_where_the_compiler_reads_it_leaves_nearness() {
    for content in [
        "//incDir:t=\"../../../common/shaders\"\n",
        "/* incDir:t=\"../../../common/shaders\" */\n",
        "note:t=\"incDir:t=../../../common/shaders\"\n",
        "Compile{ incDir:t=\"../../../common/shaders\"; }\n",
        "source{ incDir:t=\"../../../common/shaders\"; }\n",
        "includePath:t=\"../../../common/shaders\"\n",
        "source{ source{ includePath:t=\"../../../common/shaders\"; } }\n",
        "source{ mountPoint:t=\"..\"; }\nincDir:t=\"../../common/shaders\"\n",
        "incDir:t=\"../../../missing\"\n",
        "include \"missing.blk\"\n",
        "include \"dirs.blk\"\n",
        "incDir:i=1\n",
    ] {
        assert_eq!(
            taken_with(&[("samples/gi/shaders/dirs.blk", content)], CLOUDS, SHADOW).as_deref(),
            SKY,
            "{content}"
        );
    }
}

#[test]
fn a_configuration_states_its_directories_from_its_own_place_through_the_files_it_includes() {
    let configurations = [
        (
            "samples/gi/shaders/shaders_dx11.blk",
            "include \"../../../common/build/dirs.blk\"\nsource{ include common_list.blk\n}\n",
        ),
        (
            "samples/gi/shaders/common_list.blk",
            "includePath:t=\"../../../common/shaders\"\n",
        ),
        (
            "common/build/dirs.blk",
            "incDir:t=\"../../sky/shaders/source\"\n",
        ),
    ];

    assert_eq!(taken_with(&configurations, CLOUDS, SHADOW).as_deref(), SKY);
    assert_eq!(
        taken_with(&configurations[..2], CLOUDS, SHADOW).as_deref(),
        COMMON
    );
}

#[test]
fn the_first_directory_that_holds_the_spelling_finds_the_include() {
    let common = "incDir:t=\"../../../common/shaders\"\n";
    let sky = "incDir:t=\"../../sky/shaders/source\"\n";
    for (content, taken) in [
        ([common, sky].concat(), COMMON),
        ([sky, common].concat(), SKY),
        (
            [
                "source{ includePath:t=\"../../../common/shaders\"; }\n",
                sky,
            ]
            .concat(),
            SKY,
        ),
    ] {
        assert_eq!(
            taken_with(&[("samples/gi/shaders/a.blk", &content)], CLOUDS, SHADOW).as_deref(),
            taken,
            "{content}"
        );
    }
}

#[test]
fn a_spelling_with_directories_is_looked_up_below_each_directory() {
    let found = taken_with(
        &[
            ("samples/gi/shaders/a.blk", "incDir:t=\"../../../common\"\n"),
            ("samples/shaders/clouds.dshl", ""),
        ],
        "include \"shaders/clouds.dshl\"\n",
        SHADOW,
    );

    assert_eq!(found.as_deref(), COMMON);
}

#[test]
fn configurations_that_find_different_copies_leave_an_include_to_the_nearest_copy_one_of_them_finds()
 {
    let own_first = "incDir:t=\"./source\"\nincDir:t=\"../../../common/shaders\"\n";
    let gi = ("samples/gi/shaders/a.blk", own_first);
    let gi_copy = ("samples/gi/shaders/source/clouds.dshl", "");
    let sky = ("samples/sky/shaders/a.blk", own_first);
    let library = ("common/shaders/a.blk", "incDir:t=\".\"\n");
    let shared = "common/shaders/fog.dshl";

    assert_eq!(
        taken_with(&[gi_copy, gi, sky, library], CLOUDS, shared).as_deref(),
        COMMON,
        "the library finds the nearest"
    );
    assert_eq!(
        taken_with(&[gi_copy, gi, sky], CLOUDS, shared),
        None,
        "each sample finds its own copy"
    );
    assert_eq!(
        taken_with(&[gi_copy, gi], CLOUDS, shared).as_deref(),
        Some(gi_copy.0),
        "one sample alone finds its own copy"
    );
}

#[test]
fn a_configuration_that_finds_no_file_has_no_say_in_an_include() {
    let configurations = [
        ("samples/gi/shaders/a.blk", "incDir:t=\"./source\"\n"),
        (
            "samples/gi/shaders/b.blk",
            "incDir:t=\"../../../common/shaders\"\n",
        ),
    ];

    assert_eq!(
        taken_with(&configurations, CLOUDS, SHADOW).as_deref(),
        COMMON
    );
}

#[test]
fn a_configuration_that_searches_no_directory_above_a_file_has_no_say_in_its_includes() {
    let common = "incDir:t=\"../../../common/shaders\"\n";

    assert_eq!(
        taken_with(&[("samples/sky/shaders/a.blk", common)], CLOUDS, SHADOW).as_deref(),
        SKY
    );
    assert_eq!(
        taken_with(&[("samples/gi/shaders/a.blk", common)], CLOUDS, SHADOW).as_deref(),
        COMMON
    );
}

const GAME_A: (&str, &str) = (
    "game_a/build.blk",
    "source{\n  includePath:t=\"../lib\"\n  file:t=\"../lib/shared.dshl\"\n}\n",
);
const GAME_A_COPY: (&str, &str) = ("game_a/clouds.dshl", "");
const SHARED: &str = "lib/shared.dshl";

fn game_b(source: &str) -> String {
    format!("source{{\n  includePath:t=\"../lib\"\n  file:t=\"{source}\"\n}}\n")
}

#[test]
fn a_configuration_that_does_not_compile_a_file_has_no_say_in_its_includes() {
    let (own, both) = (game_b("own.dshl"), game_b("../lib/shared.dshl"));
    let shared = (SHARED, CLOUDS);
    let files = [GAME_A, GAME_A_COPY, shared, ("game_b/own.dshl", "")];
    for copy in ["lib/clouds.dshl", "game_b/clouds.dshl"] {
        let with = |configuration| {
            let files = [
                &files[..],
                &[(copy, ""), ("game_b/build.blk", configuration)],
            ]
            .concat();
            taken_with(&files, CLOUDS, SHARED)
        };
        assert_eq!(with(&own).as_deref(), Some(GAME_A_COPY.0), "{copy}");
        assert_eq!(with("").as_deref(), Some(GAME_A_COPY.0), "{copy}");
    }

    let both = [
        &files[..],
        &[("game_b/clouds.dshl", ""), ("game_b/build.blk", &both)],
    ]
    .concat();
    assert_eq!(
        taken_with(&both, CLOUDS, SHARED),
        None,
        "each game compiles the file with its own copy"
    );
}

#[test]
fn a_configuration_compiles_the_sources_its_source_block_is_left_with() {
    let listed = "file:t=\"../lib/shared.dshl\"";
    let searched = "incDir:t=\"../lib\"\n";
    for (source, compiled) in [
        (format!("source{{\n  {listed}\n}}\n"), true),
        ("source{\n  include list.blk\n}\n".to_owned(), true),
        (
            format!("source{{\n  {listed}\n}}\n\"@delete:source\"{{}}\nsource{{}}\n"),
            false,
        ),
        (format!("{listed}\n"), false),
        (format!("Compile{{\n  {listed}\n}}\n"), false),
    ] {
        let files = [
            GAME_A,
            GAME_A_COPY,
            (SHARED, CLOUDS),
            ("game_b/build.blk", &[searched, &source].concat()),
            ("game_b/list.blk", listed),
            ("game_b/clouds.dshl", ""),
        ];
        assert_eq!(
            taken_with(&files, CLOUDS, SHARED).as_deref(),
            (!compiled).then_some(GAME_A_COPY.0),
            "{source}"
        );
    }
}

#[test]
fn an_override_adds_to_the_source_block_and_a_deletion_takes_all_of_it_out() {
    let other = "lib/other.dshl";
    let copy = "game_b/clouds.dshl";
    let taken_by = |including, source: &str| {
        let files = [
            GAME_A_COPY,
            (copy, ""),
            (SHARED, CLOUDS),
            (other, CLOUDS),
            ("game_b/build.blk", source),
        ];
        let with_game_a = [&files[..], &[GAME_A]].concat();
        [&files[..], &with_game_a].map(|files| taken_with(files, CLOUDS, including))
    };
    let listing = game_b("../lib/shared.dshl");

    let added = format!("{listing}\"@override:source\"{{ file:t=\"../lib/other.dshl\" }}\n");
    let found = Some(copy.to_owned());
    assert_eq!(taken_by(SHARED, &added), [found.clone(), None]);
    assert_eq!(taken_by(other, &added), [found.clone(), found.clone()]);

    let deleted = format!("{listing}\"@delete:source\"{{}}\nsource{{}}\n");
    let game_a = Some(GAME_A_COPY.0.to_owned());
    assert_eq!(taken_by(SHARED, &listing), [found, None]);
    assert_eq!(taken_by(SHARED, &deleted), [None, game_a]);
}

#[test]
fn a_configuration_compiles_what_its_sources_reach_through_its_own_search() {
    let own = game_b("own.dshl");
    for (included, compiled) in [
        ("include \"shared.dshl\"\n", true),
        ("include_optional \"shared.dshl\"\n", true),
        ("shader s { hlsl { #include \"shared.dshl\" } }\n", true),
        ("include \"between.dshl\"\n", true),
        ("//include \"shared.dshl\"\n", false),
        ("include \"missing.dshl\"\n", false),
        ("", false),
    ] {
        let files = [
            GAME_A,
            GAME_A_COPY,
            (SHARED, CLOUDS),
            ("game_b/build.blk", &own),
            ("game_b/own.dshl", included),
            ("game_b/clouds.dshl", ""),
            ("game_b/between.dshl", "#include <shared.dshl>\n"),
            ("other/between.dshl", ""),
        ];
        assert_eq!(
            taken_with(&files, CLOUDS, SHARED).as_deref(),
            (!compiled).then_some(GAME_A_COPY.0),
            "{included}"
        );
    }
}

#[test]
fn an_include_no_stated_directory_holds_takes_the_file_beside_its_includer() {
    let copies = [
        ("samples/gi/shaders/source/deep/noise.dshl", ""),
        ("samples/gi/shaders/source/deep/inner/noise.dshl", ""),
        ("samples/gi/shaders/a.blk", "incDir:t=\"./source\"\n"),
    ];
    let including = "samples/gi/shaders/source/deep/probe.dshl";

    assert_eq!(
        taken_with(&copies, "include \"noise.dshl\"\n", including).as_deref(),
        Some("samples/gi/shaders/source/deep/noise.dshl")
    );
    assert_eq!(
        taken_with(&copies[..2], "include \"noise.dshl\"\n", including),
        None,
        "without a configuration the two copies are equally near"
    );
}

#[test]
fn a_resolved_file_keeps_its_path_and_symbols() {
    let extraction = resolve("shader water {}\n", "game/shaders/water.dshl");

    assert_eq!(extraction.file, "game/shaders/water.dshl");
    assert_eq!(extraction.symbols[0].name, "water");
}
