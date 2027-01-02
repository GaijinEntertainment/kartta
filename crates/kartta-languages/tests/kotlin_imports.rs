//! What a Kotlin import brings into its file: the definitions of the name it writes, in whatever file they stand.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Miss, SiteQuery};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["java", "kotlin"]).expect("the languages are known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

/// What the function `caller` calls: the file, the name and the confidence of each definition.
fn callees(engine: &Engine, caller: &str) -> Vec<(String, String, u8)> {
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let walk = graph
        .callees(caller, Limits::new(1))
        .expect("the name is defined");
    (walk.reached.iter())
        .map(|reached| {
            (
                reached.symbol.file.to_owned(),
                reached.symbol.qualified_name.to_owned(),
                reached.confidence,
            )
        })
        .collect()
}

/// The files that import the file at `path` themselves.
fn importers(engine: &Engine, path: &str) -> Vec<String> {
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let dependents = graph
        .dependents(path, 1, 0)
        .expect("the graph holds the file");
    (dependents.found.iter())
        .map(|dependent| dependent.file.to_owned())
        .collect()
}

/// The lines of the file at `path` that reference the definition named `name`.
fn references(engine: &Engine, name: &str, path: &str) -> Vec<u32> {
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let references = graph
        .references(name, SiteQuery::new(usize::MAX))
        .expect("the name is defined");
    (references.sites.iter())
        .filter(|site| site.site_of.file == path)
        .map(|site| site.line)
        .collect()
}

/// Why each call of the function `caller` that binds nothing does not, the calls of names outside the tree left out.
fn missed(engine: &Engine, caller: &str) -> Vec<Miss> {
    let (_, graph) = engine.graphs().next().expect("the files build one graph");
    let walk = graph
        .callees(caller, Limits::new(1).with_unbound(usize::MAX))
        .expect("the name is defined");
    (walk.unbound.iter())
        .map(|call| call.miss)
        .filter(|&miss| miss != Miss::Undefined)
        .collect()
}

fn one(file: &str, name: &str, confidence: u8) -> Vec<(String, String, u8)> {
    vec![(file.to_owned(), name.to_owned(), confidence)]
}

const THING: &str = r"package o

class Thing {
  fun sit() {}
}

fun make() {}

fun Thing.walk() {}
";

const NEAR: &str = r"package s

fun other() {}

fun near() {}
";

const UNIMPORTED: &str = r"package p

import o.Thing
import s.other

fun make() = 1

fun bareUnimported() = near()

fun valueUnimported(thing: Thing) = thing.walk()

fun constructs() = Thing()

fun onMember(thing: Thing) = thing.sit()

fun onUnseen() = lib.thing().sit()

fun imported() = other()
";

const NAMED: &str = r"package q

import o.Thing
import o.make
import o.walk
import s.near

fun bareNamed() = make()

fun nearNamed() = near()

fun valueNamed(thing: Thing) = thing.walk()
";

const STARRED: &str = r"package r

import o.*
import s.*

fun bareStarred() = make()

fun nearStarred() = near()

fun valueStarred(thing: Thing) = thing.walk()
";

#[test]
fn a_call_binds_of_an_included_file_the_functions_its_own_file_imports_alone() {
    let (_tree, engine) = build(&[
        ("o/Thing.kt", THING),
        ("s/s.kt", NEAR),
        ("p/a.kt", UNIMPORTED),
        (
            "t/a.kt",
            "package t\n\nimport o.Thing\n\nfun bare() = make()\n",
        ),
        ("q/a.kt", NAMED),
        ("r/a.kt", STARRED),
    ]);

    for caller in ["bare", "bareUnimported", "valueUnimported"] {
        assert_eq!(callees(&engine, caller), [], "{caller}");
    }
    for (caller, file, name) in [
        ("constructs", "o/Thing.kt", "o.Thing"),
        ("onUnseen", "o/Thing.kt", "o.Thing.sit"),
        ("imported", "s/s.kt", "s.other"),
        ("bareNamed", "o/Thing.kt", "o.make"),
        ("nearNamed", "s/s.kt", "s.near"),
        ("valueNamed", "o/Thing.kt", "o.walk"),
        ("bareStarred", "o/Thing.kt", "o.make"),
        ("nearStarred", "s/s.kt", "s.near"),
        ("valueStarred", "o/Thing.kt", "o.walk"),
    ] {
        assert_eq!(callees(&engine, caller), one(file, name, 70), "{caller}");
    }
    assert_eq!(
        callees(&engine, "onMember"),
        one("o/Thing.kt", "o.Thing.sit", 85)
    );
}

#[test]
fn a_class_and_a_function_of_the_name_an_import_writes_compete_and_test_code_offers_none_outside_it()
 {
    const BUILD: &str = "aaa/src/main/kotlin/tools/Build.kt";
    const LINK: &str = "aaa/src/main/kotlin/tools/Link.kt";
    const FACTORIES: &str = "aaa/src/main/kotlin/tools/Factories.kt";
    let calling = |name: &str| {
        format!(
            "package user\n\nimport tools.Build\nimport tools.mock\n\nfun {name}() = Build(1)\n\n\
             fun {name}Mock() = mock()\n"
        )
    };
    let (_tree, engine) = build(&[
        (BUILD, "package tools\n\nclass Build(val n: Int)\n"),
        (
            LINK,
            "package tools\n\nclass Link(val host: String, val port: Int) {\n    \
             constructor(host: String, port: Int, path: String) : this(host + path, port)\n}\n",
        ),
        (
            "aaa/src/main/kotlin/tools/Alias.kt",
            "package tools\n\nclass Target\n\ntypealias Alias = Target\n",
        ),
        (
            FACTORIES,
            "package tools\n\nfun Link(url: String) = Link(url, 1)\n\nfun Alias(n: Int) = Target()\n",
        ),
        (
            "aaa/src/main/kotlin/user/Links.kt",
            "package user\n\nimport tools.Alias\nimport tools.Link\n\nfun parsed() = Link(\"a\")\n\n\
             fun made() = Link(\"a\", 1)\n\nfun madeApart() = Link(\"a\", 1, \"b\")\n\nfun aliased() = Alias(1)\n",
        ),
        (
            "aaa/src/test/kotlin/tools/BuildSpec.kt",
            "package tools\n\nfun Build(n: Int) = n\n\nfun mock() = 1\n",
        ),
        ("aaa/src/main/kotlin/user/Use.kt", &calling("prod")),
        ("bbb/src/test/kotlin/user/UseSpec.kt", &calling("spec")),
    ]);

    assert_eq!(callees(&engine, "prod"), one(BUILD, "tools.Build", 70));
    assert_eq!(callees(&engine, "prodMock"), []);
    assert_eq!(callees(&engine, "spec"), one(BUILD, "tools.Build", 70));
    assert_eq!(
        callees(&engine, "specMock"),
        one("aaa/src/test/kotlin/tools/BuildSpec.kt", "tools.mock", 70)
    );
    assert_eq!(callees(&engine, "parsed"), one(FACTORIES, "tools.Link", 70));
    assert_eq!(callees(&engine, "made"), one(LINK, "tools.Link", 70));
    assert_eq!(
        callees(&engine, "madeApart"),
        [
            one(LINK, "tools.Link", 70),
            one(LINK, "tools.Link.Link", 70)
        ]
        .concat()
    );
    assert_eq!(
        callees(&engine, "aliased"),
        one(FACTORIES, "tools.Alias", 70)
    );
}

const EXTENSIONS: &str = r#"package p

fun make(): Int = 1

fun String.shout(): String = this + "!"
"#;

const OTHER: &str = r"package z

fun make(): Int = 2
";

/// A file of the package `package` whose functions call the two of [`EXTENSIONS`] that it imports by `import`, each
/// named after the call and `suffix`.
fn calling(package: &str, import: &str, suffix: &str) -> String {
    format!(
        "package {package}\n\n{import}\n\nfun shouts{suffix}(text: String) = text.shout()\n\n\
         fun makes{suffix}() = make()\n"
    )
}

#[test]
fn an_imported_function_binds_from_another_module_and_from_directories_that_follow_no_package() {
    const BY_NAME: &str = "import p.make\nimport p.shout";
    for declaring in [
        "a/src/main/kotlin/p/Ext.kt",
        "core/common/src/Ext.common.kt",
    ] {
        let (_tree, engine) = build(&[
            (declaring, EXTENSIONS),
            ("a/src/main/kotlin/z/Other.kt", OTHER),
            (
                "a/src/main/kotlin/s/Near.kt",
                &calling("s", BY_NAME, "Near"),
            ),
            (
                "b/src/main/kotlin/q/Use.kt",
                &calling("q", BY_NAME, "Named"),
            ),
            (
                "b/src/main/kotlin/r/Star.kt",
                &calling("r", "import p.*", "Starred"),
            ),
            ("core/jvm/test/Apart.kt", &calling("t", BY_NAME, "Apart")),
            (
                "core/jvm/test/None.kt",
                &calling("u", "import p.absent", "None"),
            ),
        ]);

        for suffix in ["Near", "Named", "Starred", "Apart"] {
            let shout = callees(&engine, &format!("shouts{suffix}"));
            assert_eq!(shout, one(declaring, "p.shout", 70), "shouts{suffix}");
            let make = callees(&engine, &format!("makes{suffix}"));
            assert_eq!(make, one(declaring, "p.make", 70), "makes{suffix}");
        }
        for caller in ["shoutsNone", "makesNone"] {
            assert_eq!(callees(&engine, caller), [], "{caller}");
            assert_eq!(missed(&engine, caller), [Miss::NotAdmitted], "{caller}");
        }
    }
}

const SCOPES: &str = r"package q

import p.make
import p.shout
import z.*

fun scopedNamed() = make()

fun scopedNamedValue(text: String) = text.shout()

fun scopedOwn() = held()

fun scopedStarred() = wide()
";

#[test]
fn a_function_an_import_names_comes_before_one_of_the_package_and_that_before_one_of_a_star_import()
{
    let (_tree, engine) = build(&[
        ("a/src/main/kotlin/p/Ext.kt", EXTENSIONS),
        (
            "a/src/main/kotlin/z/Other.kt",
            "package z\n\nfun make() = 2\n\nfun String.shout() = 3\n\nfun held() = 4\n\nfun wide() = 5\n",
        ),
        ("b/src/main/kotlin/q/Use.kt", SCOPES),
        (
            "b/src/main/kotlin/q/Own.kt",
            "package q\n\nfun held() = 6\n",
        ),
        (
            "c/src/main/kotlin/q/Make.kt",
            "package q\n\nfun make() = 7\n",
        ),
    ]);

    for (caller, file, name, confidence) in [
        ("scopedNamed", "a/src/main/kotlin/p/Ext.kt", "p.make", 70),
        (
            "scopedNamedValue",
            "a/src/main/kotlin/p/Ext.kt",
            "p.shout",
            70,
        ),
        ("scopedOwn", "b/src/main/kotlin/q/Own.kt", "q.held", 95),
        (
            "scopedStarred",
            "a/src/main/kotlin/z/Other.kt",
            "z.wide",
            70,
        ),
    ] {
        assert_eq!(
            callees(&engine, caller),
            one(file, name, confidence),
            "{caller}"
        );
    }
}

const GENERATORS: &str = r"package m

import lib.Arb

fun Arb.Companion.shared(): Int = 1

fun <T> Arb<T>.named(): Int = 1

fun bare(): Int = 1
";

/// A file of the package `package` that calls the three functions of [`GENERATORS`], each call in a function named
/// after it and `suffix`.
fn generating(package: &str, suffix: &str) -> String {
    format!(
        "package {package}\n\nimport lib.Arb\nimport m.*\n\nfun shared{suffix}() = Arb.shared()\n\n\
         fun <T> named{suffix}(arb: Arb<T>) = arb.named()\n\nfun unknown{suffix}() = lib.arb().named()\n\n\
         fun bare{suffix}() = bare()\n"
    )
}

#[test]
fn of_several_modules_that_an_import_reaches_the_nearest_answers_and_a_tie_is_ambiguous() {
    const ONE: &str = "one/src/test/kotlin/m/Generators.kt";
    let (_tree, engine) = build(&[
        (ONE, GENERATORS),
        ("two/src/test/kotlin/m/Generators.kt", GENERATORS),
        (
            "one/src/test/kotlin/n/NearTest.kt",
            &generating("n", "Near"),
        ),
        (
            "three/src/test/kotlin/n/FarTest.kt",
            &generating("n", "Far"),
        ),
    ]);

    assert_eq!(callees(&engine, "sharedNear"), one(ONE, "m.shared", 70));
    assert_eq!(callees(&engine, "namedNear"), one(ONE, "m.named", 70));
    assert_eq!(callees(&engine, "unknownNear"), one(ONE, "m.named", 15));
    assert_eq!(callees(&engine, "bareNear"), one(ONE, "m.bare", 70));
    for caller in ["sharedFar", "namedFar", "unknownFar", "bareFar"] {
        assert_eq!(callees(&engine, caller), [], "{caller}");
        assert_eq!(missed(&engine, caller), [Miss::Ambiguous], "{caller}");
    }
}

#[test]
fn of_files_as_near_that_declare_an_imported_extension_the_one_of_an_imported_type_answers() {
    const EITHER: &str = "a/src/main/kotlin/p/Either.kt";
    let declaring = |ty: &str| {
        format!(
            "package p\n\nclass {ty}\n\nfun {ty}.chain(): Int = 1\n\nfun <T> parse(): T = TODO()\n"
        )
    };
    let (_tree, engine) = build(&[
        (EITHER, &declaring("Either")),
        ("a/src/main/kotlin/p/Ior.kt", &declaring("Ior")),
        (
            "b/src/main/kotlin/q/Typed.kt",
            "package q\n\nimport p.Either\nimport p.chain\n\nfun chains(e: Either) = lib.parse(e).chain()\n",
        ),
        (
            "b/src/main/kotlin/q/Plain.kt",
            "package q\n\nimport p.chain\n\nfun chainsAny() = lib.parse().chain()\n",
        ),
    ]);

    assert_eq!(callees(&engine, "chains"), one(EITHER, "p.chain", 15));
    assert_eq!(callees(&engine, "chainsAny"), []);
}

#[test]
fn no_nearness_tells_which_of_two_packages_imported_whole_a_call_means() {
    const PACKAGE: &str = "fun String.shout(): Int = 1\n\nfun make(): Int = 1\n";
    let (_tree, engine) = build(&[
        (
            "server/src/main/kotlin/m/Server.kt",
            &format!("package m\n\n{PACKAGE}"),
        ),
        (
            "client/src/main/kotlin/n/Client.kt",
            &format!("package n\n\n{PACKAGE}"),
        ),
        (
            "server/src/test/kotlin/q/UseTest.kt",
            "package q\n\nimport m.*\nimport n.*\n\nfun shouts(text: String) = text.shout()\n\nfun makes() = make()\n",
        ),
        (
            "server/src/main/kotlin/r/Own.kt",
            "package r\n\nimport m.*\nimport n.*\n\nfun ownShouts(text: String) = text.shout()\n\n\
             fun ownMakes() = make()\n",
        ),
    ]);

    let own = "server/src/main/kotlin/m/Server.kt";
    assert_eq!(callees(&engine, "ownShouts"), one(own, "m.shout", 70));
    assert_eq!(callees(&engine, "ownMakes"), one(own, "m.make", 70));
    for caller in ["shouts", "makes"] {
        assert_eq!(callees(&engine, caller), [], "{caller}");
        assert_eq!(missed(&engine, caller), [Miss::Ambiguous], "{caller}");
    }
}

const LOCK: &str = "package p\n\nclass Lock(val n: Int) {\n  fun go() {}\n}\n";

const OWN: &str = "package p\n\nclass Own(val n: Int) {\n  fun go() {}\n}\n";

const LOCKING: &str = r"package q

import java.util.Latch
import p.Lock
import p.Own

fun locks(l: Lock) = Lock(1)

fun owns(o: Own) = Own(1)

fun goes(l: Lock) = l.go()

fun latches(): Any = Latch(1)
";

#[test]
fn a_type_that_two_files_as_near_declare_binds_no_call_of_its_import() {
    let (_tree, engine) = build(&[
        ("one/c.kt", LOCK),
        ("two/c.kt", LOCK),
        (
            "three/u.kt",
            "package q\n\nimport p.Lock\n\nfun locks() = Lock(1)\n",
        ),
    ]);

    assert_eq!(callees(&engine, "locks"), []);
    assert_eq!(missed(&engine, "locks"), [Miss::Ambiguous]);
}

#[test]
fn a_type_an_import_renames_is_not_read_as_its_namesake_that_another_import_names() {
    let token = |package: &str| {
        format!("package {package}\n\nclass Token(val n: Int) {{\n  fun go() {{}}\n}}\n")
    };
    let (_tree, engine) = build(&[
        ("p/c.kt", &token("p")),
        ("q/d.kt", &token("q")),
        (
            "r/u.kt",
            "package r\n\nimport p.Token\nimport q.Token as Other\n\nfun named() = Token(1)\n\n\
             fun renamed() = Other(1)\n\nfun onRenamed(other: Other) = other.go()\n",
        ),
    ]);

    assert_eq!(callees(&engine, "named"), one("p/c.kt", "p.Token", 70));
    assert_eq!(callees(&engine, "renamed"), []);
    assert_eq!(
        callees(&engine, "onRenamed"),
        one("q/d.kt", "q.Token.go", 85)
    );
}

#[test]
fn an_imported_type_binds_from_a_file_of_another_name_and_its_file_has_the_importer() {
    let (_tree, engine) = build(&[
        ("p/c.kt", LOCK),
        ("p/Own.kt", OWN),
        ("q/u.kt", LOCKING),
        (
            "z/locks.kt",
            "package z\n\nclass Lock(val n: Int)\n\nclass Latch(val n: Int)\n",
        ),
    ]);

    assert_eq!(callees(&engine, "locks"), one("p/c.kt", "p.Lock", 70));
    assert_eq!(callees(&engine, "owns"), one("p/Own.kt", "p.Own", 70));
    assert_eq!(callees(&engine, "goes"), one("p/c.kt", "p.Lock.go", 85));
    assert_eq!(callees(&engine, "latches"), []);
    assert_eq!(importers(&engine, "p/c.kt"), ["q/u.kt"]);
    assert_eq!(importers(&engine, "p/Own.kt"), ["q/u.kt"]);
    assert_eq!(importers(&engine, "z/locks.kt"), [] as [&str; 0]);
    assert_eq!(references(&engine, "p.Lock", "q/u.kt"), [7, 7, 11]);
    assert_eq!(references(&engine, "p.Own", "q/u.kt"), [9, 9]);
}

#[test]
fn an_extension_an_import_names_comes_before_one_of_a_nearer_type_from_a_star_import() {
    const NAMED: &str = "a/src/main/kotlin/explicit/Ext.kt";
    let (_tree, engine) = build(&[
        (
            "a/src/main/kotlin/o/Types.kt",
            "package o\n\nopen class Base\n\nclass Sub : Base()\n",
        ),
        (
            NAMED,
            "package explicit\n\nimport o.Base\n\nfun Any.prefer() = 1\n\nfun Base.choose() = 1\n",
        ),
        (
            "a/src/main/kotlin/star/Ext.kt",
            "package star\n\nimport o.Sub\n\nfun String.prefer() = 2\n\nfun Sub.choose() = 2\n",
        ),
        (
            "b/src/main/kotlin/q/Use.kt",
            "package q\n\nimport explicit.choose\nimport explicit.prefer\nimport o.Sub\nimport star.*\n\n\
          fun chooses(sub: Sub) = sub.choose()\n\nfun prefers(s: String) = s.prefer()\n",
        ),
    ]);

    assert_eq!(
        callees(&engine, "chooses"),
        one(NAMED, "explicit.choose", 70)
    );
    assert_eq!(callees(&engine, "prefers"), []);
    assert_eq!(missed(&engine, "prefers"), [Miss::Ambiguous]);
}

#[test]
fn of_several_modules_that_declare_an_extension_in_one_package_the_nearest_to_the_caller_answers() {
    const ONE: &str = "one/src/test/kotlin/m/Generators.kt";
    let (_tree, engine) = build(&[
        (ONE, GENERATORS),
        ("two/src/test/kotlin/m/Generators.kt", GENERATORS),
        (
            "one/src/test/kotlin/m/NearTest.kt",
            &generating("m", "Beside"),
        ),
        (
            "one/src/test/kotlin/m/sub/SubTest.kt",
            &generating("m", "InTheModule"),
        ),
        (
            "one/src/test/kotlin/m/sub/OwnPackageTest.kt",
            &generating("m", "InThePackageAlone").replace("import m.*\n", ""),
        ),
        (
            "three/src/test/kotlin/m/FarTest.kt",
            &generating("m", "Far"),
        ),
    ]);

    for suffix in ["Beside", "InTheModule", "InThePackageAlone"] {
        let shared = callees(&engine, &format!("shared{suffix}"));
        assert_eq!(shared, one(ONE, "m.shared", 75), "shared{suffix}");
        let named = callees(&engine, &format!("named{suffix}"));
        assert_eq!(named, one(ONE, "m.named", 75), "named{suffix}");
        let unknown = callees(&engine, &format!("unknown{suffix}"));
        assert_eq!(unknown, one(ONE, "m.named", 15), "unknown{suffix}");
    }
    for caller in ["sharedFar", "namedFar", "unknownFar"] {
        assert_eq!(callees(&engine, caller), [], "{caller}");
        assert_eq!(missed(&engine, caller), [Miss::Ambiguous], "{caller}");
    }
}
