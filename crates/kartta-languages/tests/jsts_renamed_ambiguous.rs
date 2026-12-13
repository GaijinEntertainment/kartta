//! What the ambiguous count of a TypeScript function holds when another file imports it under a new name: the calls
//! written with that name in the files whose import renames it, never those of an unrelated namesake.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and the build helpers of an integration \
              test crate are neither; a failed build is the assertion"
)]

use std::fs;

use kartta::{BuildOptions, Engine, Limits, Selector, SiteQuery};
use tempfile::TempDir;

fn build(files: &[(&str, &str)]) -> (TempDir, Engine) {
    let tree = tempfile::tempdir().expect("a temporary directory");
    for (path, source) in files {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::write(path, source).expect("the file is written");
    }
    let languages = kartta_languages::select(["typescript", "tsx", "javascript"])
        .expect("the languages are known");
    let outcome = Engine::build(tree.path(), &BuildOptions::default(), languages, None)
        .expect("the tree builds");
    assert!(outcome.errors.is_empty());
    (tree, outcome.engine)
}

#[test]
fn an_ambiguous_call_of_a_namesake_counts_for_no_function_an_import_renames_to_that_name() {
    let (_tree, engine) = build(&[
        ("src/data.ts", "export function answer() {\n  return 1\n}\n"),
        (
            "src/direct.ts",
            "import { answer as render } from './data'\n\nexport function show() {\n  return render()\n}\n",
        ),
        (
            "other/data.ts",
            "export function answer() {\n  return 4\n}\n",
        ),
        (
            "app/run.ts",
            "export function run() {\n  return answer()\n}\n",
        ),
        ("ui/a.ts", "export function render() {\n  return 2\n}\n"),
        ("ui/b.ts", "export function render() {\n  return 3\n}\n"),
        (
            "app/page.ts",
            "export function page() {\n  return render()\n}\n",
        ),
    ]);
    let (_, graph) = engine
        .graph_of("src/data.ts")
        .expect("a language claims the file");

    let callers = graph
        .callers(
            Selector::new("answer", Some("src/data.ts")),
            Limits::new(1).with_ambiguous(10),
        )
        .expect("the function is defined");
    let references = graph
        .references(
            Selector::new("answer", Some("src/data.ts")),
            SiteQuery::new(10),
        )
        .expect("the function is defined");
    let render = graph
        .callers(
            Selector::new("render", Some("ui/a.ts")),
            Limits::new(1).with_ambiguous(10),
        )
        .expect("the function is defined");

    let reached: Vec<(&str, &str)> = (callers.reached.iter())
        .map(|reached| (reached.symbol.file, reached.symbol.name))
        .collect();

    assert_eq!(
        reached,
        [("src/direct.ts", "show")],
        "the call of the import's own name binds"
    );
    let listed: Vec<(&str, u32)> = (callers.ambiguous_sites.iter())
        .map(|site| (site.site_of.file, site.line))
        .collect();
    assert_eq!(
        (callers.ambiguous, listed, references.ambiguous),
        (1, vec![("app/run.ts", 2)], 1),
        "the bare answer() counts and is listed; the unrelated render() in a file that imports nothing is neither"
    );
    let namesake: Vec<(&str, u32)> = (render.ambiguous_sites.iter())
        .map(|site| (site.site_of.file, site.line))
        .collect();
    assert_eq!(
        (render.ambiguous, namesake),
        (1, vec![("app/page.ts", 2)]),
        "the call still counts, and is listed, for the namesakes it may mean"
    );
}

#[test]
fn a_call_of_a_name_an_unrelated_import_renames_again_counts_for_no_renamed_function() {
    let (_tree, engine) = build(&[
        ("src/data.ts", "export function answer() {\n  return 1\n}\n"),
        (
            "src/direct.ts",
            "import { answer as render } from './data'\n\nexport function show() {\n  return render()\n}\n",
        ),
        ("ui/a.ts", "export function paint() {\n  return 2\n}\n"),
        ("ui/b.ts", "export function paint() {\n  return 3\n}\n"),
        ("ui/c.ts", "export const other = 1\n"),
        (
            "app/page.ts",
            "import { render as paint } from '../ui/c'\n\nexport function page() {\n  return paint()\n}\n",
        ),
    ]);
    let (_, graph) = engine
        .graph_of("src/data.ts")
        .expect("a language claims the file");

    let answer = graph
        .callers(Selector::new("answer", Some("src/data.ts")), Limits::new(1))
        .expect("the function is defined");
    let paint = graph
        .callers(Selector::new("paint", Some("ui/a.ts")), Limits::new(1))
        .expect("the function is defined");

    assert_eq!(
        (answer.ambiguous, paint.ambiguous),
        (0, 1),
        "the page renames another module's render, so its paint() may mean a paint, not answer"
    );
}
