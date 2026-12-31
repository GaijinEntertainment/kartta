//! What an index holds of the files git tracks although an ignore rule matches them, and what a refresh makes of a
//! change to what git tracks. The repositories are git's own, so each index file read here is one git wrote.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test) — so the workspace no-panic posture has to be waived here, where a failed expectation \
              is the assertion"
)]

mod common;

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use common::{tree, write};
use kartta_fs::{
    BuildError, BuildOptions, BuildOutcome, Content, ContentVisitor, IgnoreSources, Index,
    RefreshOutcome,
};
use tempfile::TempDir;

/// Runs git in `dir` with `input` on its standard input, under no configuration but the repository's own.
fn git_fed(dir: &Path, args: &[&str], input: &str) -> String {
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let mut running = command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run git");
    (running.stdin.take().expect("git's input"))
        .write_all(input.as_bytes())
        .expect("write git's input");
    let output = running.wait_with_output().expect("git ends");
    assert!(output.status.success(), "git {args:?}: {output:?}");

    String::from_utf8(output.stdout).expect("git answers UTF-8")
}

fn git(dir: &Path, args: &[&str]) -> String {
    git_fed(dir, args, "")
}

/// A repository holding `spec`, whose git tracks the paths of `forced` and no other.
fn repository(spec: &[(&str, &str)], forced: &[&str]) -> TempDir {
    let dir = tree(spec);
    git(dir.path(), &["init", "-q"]);
    add(dir.path(), forced);
    dir
}

fn add(dir: &Path, paths: &[&str]) {
    git(dir, &[&["add", "-f", "--"], paths].concat());
}

fn built(root: &Path) -> BuildOutcome {
    Index::build(root, &BuildOptions::default()).expect("build the index")
}

fn build(root: &Path) -> Index {
    let outcome = built(root);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    outcome.index
}

fn paths(index: &Index) -> Vec<String> {
    index
        .entries()
        .map(|entry| entry.path().to_owned())
        .collect()
}

const GENERATED: [(&str, &str); 4] = [
    (".gitignore", "generated/\n"),
    ("app/price.py", ""),
    ("generated/draft.py", ""),
    ("generated/rates.py", ""),
];
const WITHOUT_RATES: [&str; 3] = [".gitignore", "app", "app/price.py"];
const WITH_RATES: [&str; 5] = [
    ".gitignore",
    "app",
    "app/price.py",
    "generated",
    "generated/rates.py",
];

#[test]
fn a_tracked_file_in_an_ignored_directory_is_indexed_without_the_untracked_one_beside_it() {
    let dir = repository(&GENERATED, &["generated/rates.py"]);

    assert_eq!(paths(&build(dir.path())), WITH_RATES);
}

#[cfg(unix)]
#[test]
fn an_ignored_directory_that_cannot_be_read_is_reported_where_git_tracks_a_file_in_it() {
    use std::os::unix::fs::PermissionsExt;

    let dir = repository(&GENERATED, &["generated/rates.py"]);
    let locked = dir.path().join("generated");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("lock");
    let binds = fs::read_dir(&locked).is_err();
    let outcome = built(dir.path());
    // constraint: a directory left unreadable cannot be removed, so the mode is restored before any assertion fails
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("unlock");
    if !binds {
        return; // running as a user permissions do not bind, such as root
    }

    assert_eq!(
        paths(&outcome.index),
        [".gitignore", "app", "app/price.py", "generated"]
    );
    let failures: Vec<_> = (outcome.errors.iter())
        .map(|error| (error.label(), error.native_path()))
        .collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(failures[0].0, "walk");
    assert!((failures[0].1).is_some_and(|path| path.ends_with("generated")));
}

#[test]
fn a_tracked_file_a_rule_for_files_hides_is_indexed_and_an_untracked_one_is_not() {
    let dir = repository(
        &[
            (".gitignore", "tags.*\n/build/*\n"),
            ("build/kept.rs", ""),
            ("build/made.rs", ""),
            ("src/tags.py", ""),
            ("src/tags.rs", ""),
        ],
        &["src/tags.rs", "build/kept.rs"],
    );

    assert_eq!(
        paths(&build(dir.path())),
        [".gitignore", "build", "build/kept.rs", "src", "src/tags.rs"]
    );
}

#[test]
fn an_ignored_directory_is_entered_only_towards_a_tracked_file_and_no_rule_in_it_shows_another() {
    let dir = repository(
        &[
            (".gitignore", "vendor/\n"),
            ("vendor/.gitignore", "!shown.rs\n"),
            ("vendor/a/b/kept.rs", ""),
            ("vendor/a/made.rs", ""),
            ("vendor/a/shown.rs", ""),
            ("vendor/a-b/made.rs", ""),
            ("vendor/shown.rs", ""),
            ("vendor/z/made.rs", ""),
        ],
        &["vendor/.gitignore", "vendor/a/b/kept.rs"],
    );

    assert_eq!(
        paths(&build(dir.path())),
        [
            ".gitignore",
            "vendor",
            "vendor/.gitignore",
            "vendor/a",
            "vendor/a/b",
            "vendor/a/b/kept.rs"
        ]
    );
}

#[derive(Default)]
struct Visited(Mutex<Vec<String>>);

impl ContentVisitor for Visited {
    fn wants(&self, _path: &str) -> bool {
        true
    }

    fn visit(&self, content: Content<'_>) {
        self.0.lock().expect("lock").push(content.path().to_owned());
    }
}

#[test]
fn a_visitor_is_handed_each_tracked_file_the_rules_hide_a_gitignore_that_hides_itself_included() {
    let dir = repository(
        &[
            (".gitignore", ".*\ngenerated/\n"),
            ("generated/draft.py", ""),
            ("generated/rates.py", ""),
        ],
        &[".gitignore", "generated/rates.py"],
    );
    let visited = Visited::default();

    Index::build_with(dir.path(), &BuildOptions::default(), Some(&visited), None).expect("build");

    let mut handed = visited.0.into_inner().expect("the paths handed over");
    handed.sort_unstable();
    assert_eq!(handed, [".gitignore", "generated/rates.py"]);
}

#[test]
fn a_root_below_the_top_of_the_repository_holds_the_files_tracked_below_it() {
    let dir = repository(
        &[
            ("generated/above.py", ""),
            ("sub/.gitignore", "generated/\n"),
            ("sub/generated/draft.py", ""),
            ("sub/generated/rates.py", ""),
            ("sub-b/generated/rates.py", ""),
        ],
        &[
            "generated/above.py",
            "sub/generated/rates.py",
            "sub-b/generated/rates.py",
        ],
    );

    assert_eq!(
        paths(&build(&dir.path().join("sub"))),
        [".gitignore", "generated", "generated/rates.py"]
    );
}

#[test]
fn a_linked_worktree_holds_the_files_its_own_index_tracks() {
    let main = repository(&GENERATED, &[".gitignore", "generated/draft.py"]);
    git(main.path(), &["commit", "-qm", "a"]);
    let outer = tree(&[]);
    let linked = outer.path().join("linked");
    let named = linked.to_str().expect("a UTF-8 path");
    git(main.path(), &["worktree", "add", "-q", named]);
    write(&linked, "generated/rates.py", "");
    add(&linked, &["generated/rates.py"]);
    git(&linked, &["rm", "-q", "--cached", "generated/draft.py"]);

    assert_eq!(
        paths(&build(&linked)),
        [".git", ".gitignore", "generated", "generated/rates.py"][1..]
    );
}

#[test]
fn a_submodule_as_the_root_holds_the_files_its_own_repository_tracks() {
    let outer = repository(&[], &[]);
    let root = outer.path().join("sub");
    for (path, content) in GENERATED {
        write(&root, path, content);
    }
    fs::create_dir_all(outer.path().join(".git/modules")).expect("make the modules directory");
    git(
        &root,
        &["init", "-q", "--separate-git-dir=../.git/modules/sub"],
    );
    write(&root, ".git", "gitdir: ../.git/modules/sub\n");
    add(&root, &["generated/rates.py"]);

    assert_eq!(paths(&build(&root)), WITH_RATES);
}

#[test]
fn no_nested_checkout_inside_an_ignored_directory_is_indexed_for_a_tracked_file_beside_it() {
    let dir = repository(
        &[
            (".gitignore", "ext/\n"),
            ("ext/nested/lib.rs", ""),
            ("ext/one.rs", ""),
        ],
        &["ext/one.rs"],
    );
    let nested = dir.path().join("ext/nested");
    git(&nested, &["init", "-q"]);
    add(&nested, &["lib.rs"]);
    git(&nested, &["commit", "-qm", "a"]);
    add(dir.path(), &["ext/nested"]);

    assert!(
        git(dir.path(), &["ls-files", "-s"]).contains("160000"),
        "the nested checkout is a gitlink of the outer repository"
    );
    assert_eq!(
        paths(&build(dir.path())),
        [".gitignore", "ext", "ext/one.rs"]
    );
}

#[test]
fn a_nested_repository_keeps_out_what_its_own_rules_hide_whatever_it_tracks() {
    let dir = repository(&[("app.py", "")], &["app.py"]);
    let nested = dir.path().join("nested");
    for (path, content) in GENERATED {
        write(&nested, path, content);
    }
    git(&nested, &["init", "-q"]);
    add(&nested, &["generated/rates.py"]);

    assert_eq!(
        paths(&build(dir.path())),
        [
            "app.py",
            "nested",
            "nested/.gitignore",
            "nested/app",
            "nested/app/price.py"
        ]
    );
}

#[test]
fn a_tracked_file_no_longer_on_disk_brings_nothing_in() {
    let dir = repository(&GENERATED, &["generated/rates.py"]);
    fs::remove_file(dir.path().join("generated/rates.py")).expect("remove");

    assert_eq!(paths(&build(dir.path())), WITHOUT_RATES);
}

#[test]
fn a_tracked_file_under_a_pruned_name_stays_out() {
    let dir = repository(
        &[(".gitignore", ".idea/\n"), (".idea/a.xml", "")],
        &[".idea/a.xml"],
    );

    assert_eq!(paths(&build(dir.path())), [".gitignore"]);
}

#[test]
fn a_build_without_ignore_rules_holds_every_file_whatever_git_tracks() {
    let dir = repository(&GENERATED, &["generated/rates.py"]);
    let mut options = BuildOptions::default();
    options.ignore_sources = IgnoreSources::None;

    let outcome = Index::build(dir.path(), &options).expect("build");

    assert!(outcome.index.entry("generated/draft.py").is_some());
}

#[cfg(unix)]
#[test]
fn a_repository_whose_git_directory_is_reached_through_a_symlink_holds_its_tracked_files() {
    let dir = repository(&GENERATED, &["generated/rates.py"]);
    let outer = tree(&[]);
    let moved = outer.path().join("moved.git");
    fs::rename(dir.path().join(".git"), &moved).expect("move the git directory");
    std::os::unix::fs::symlink(&moved, dir.path().join(".git")).expect("link");

    assert_eq!(paths(&build(dir.path())), WITH_RATES);
}

#[cfg(unix)]
#[test]
fn a_tracked_symlink_a_rule_hides_stays_out() {
    let dir = repository(&[(".gitignore", "links/\n*.lnk\n"), ("a.rs", "")], &[]);
    fs::create_dir(dir.path().join("links")).expect("make a directory");
    for link in ["links/one", "two.lnk"] {
        std::os::unix::fs::symlink("../a.rs", dir.path().join(link)).expect("link");
    }
    add(dir.path(), &["links/one", "two.lnk"]);

    assert_eq!(paths(&build(dir.path())), [".gitignore", "a.rs"]);
}

// constraint: macOS and Windows refuse a file name that is not UTF-8
#[cfg(target_os = "linux")]
#[test]
fn a_tracked_name_that_is_not_utf8_is_reported_and_hides_no_other_tracked_file() {
    use std::os::unix::ffi::OsStrExt;

    let dir = repository(&GENERATED, &[]);
    let name = std::ffi::OsStr::from_bytes(b"generated/\xff.py");
    fs::write(dir.path().join(name), "").expect("write file");
    git(dir.path(), &["add", "-f", "generated"]);
    git(dir.path(), &["rm", "-q", "--cached", "generated/draft.py"]);

    let outcome = built(dir.path());

    assert_eq!(paths(&outcome.index), WITH_RATES);
    let labels: Vec<_> = outcome.errors.iter().map(BuildError::label).collect();
    assert_eq!(labels, ["name"]);
}

// constraint: git on a filesystem that finds a name in another letter case tracks the file under the name it was added
// by, whatever a rename makes of the case
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_tracked_file_whose_directory_changed_its_letter_case_is_indexed_by_the_name_on_disk() {
    let dir = repository(
        &[
            (".gitignore", "[Gg]enerated/\n"),
            ("generated/draft.py", ""),
            ("generated/rates.py", ""),
        ],
        &["generated/rates.py"],
    );
    fs::rename(dir.path().join("generated"), dir.path().join("Generated")).expect("rename");

    assert_eq!(
        paths(&build(dir.path())),
        [".gitignore", "Generated", "Generated/rates.py"]
    );
}

#[test]
fn a_directory_without_a_repository_holds_what_its_rules_keep() {
    let dir = tree(&GENERATED);

    assert_eq!(paths(&build(dir.path())), WITHOUT_RATES);
}

#[test]
fn a_repository_without_an_index_file_holds_what_its_rules_keep() {
    let dir = tree(&GENERATED);
    git(dir.path(), &["init", "-q"]);

    assert_eq!(paths(&build(dir.path())), WITHOUT_RATES);
}

#[test]
fn an_index_of_each_version_and_hash_git_writes_is_read() {
    let long = format!("generated/{}/deep.py", "d".repeat(120));
    let mut spec = GENERATED.to_vec();
    spec.extend([("generated/rates/a.py", ""), (long.as_str(), "")]);
    for hash in ["sha1", "sha256"] {
        for version in ["2", "3", "4"] {
            let dir = tree(&spec);
            let root = dir.path();
            git(root, &["init", "-q", &format!("--object-format={hash}")]);
            add(root, &["app/price.py", "generated/rates.py", &long]);
            git(root, &["update-index", "--index-version", version]);
            if version != "2" {
                git(root, &["add", "-N", "-f", "generated/rates/a.py"]);
            }

            let written = fs::read(root.join(".git/index")).expect("read git's index");
            assert_eq!(written[7].to_string(), version, "{hash}");
            let index = build(root);
            for (path, held) in [
                ("generated/rates.py", true),
                (long.as_str(), true),
                ("generated/rates/a.py", version != "2"),
                ("generated/draft.py", false),
            ] {
                assert_eq!(
                    index.entry(path).is_some(),
                    held,
                    "{path} of version {version} with {hash}"
                );
            }
        }
    }
}

#[test]
fn a_file_in_conflict_is_indexed_once() {
    let dir = repository(&GENERATED, &["generated/rates.py"]);
    let entry = git(dir.path(), &["ls-files", "-s", "generated/rates.py"]);
    let stages = [" 1\t", " 2\t", " 3\t"].map(|stage| entry.replace(" 0\t", stage));
    git(dir.path(), &["rm", "-q", "--cached", "generated/rates.py"]);
    git_fed(
        dir.path(),
        &["update-index", "--index-info"],
        &stages.concat(),
    );

    assert_eq!(
        git(dir.path(), &["ls-files", "-u"]).lines().count(),
        3,
        "git holds the three stages"
    );
    assert_eq!(paths(&build(dir.path())), WITH_RATES);
}

/// Asserts that a build of `root` holds what its rules keep alone, and says once that it could not list the files git
/// tracks.
fn assert_unlisted(root: &Path, what: &str) {
    let outcome = built(root);

    assert_eq!(paths(&outcome.index), WITHOUT_RATES, "{what}");
    let labels: Vec<_> = outcome.errors.iter().map(BuildError::label).collect();
    assert_eq!(labels, ["tracked"], "{what}");
}

#[test]
fn an_index_file_cut_short_anywhere_fails_no_build_and_is_reported() {
    for version in ["2", "4"] {
        let dir = repository(&GENERATED, &["app/price.py", "generated/rates.py"]);
        git(dir.path(), &["update-index", "--index-version", version]);
        git(dir.path(), &["write-tree"]);
        let native_path = dir.path().join(".git/index");
        let whole = fs::read(&native_path).expect("read git's index");
        let entries = (whole.windows(4))
            .position(|name| name == b"TREE")
            .expect("the index holds an extension after its entries");
        // constraint: cut one checksum past its entries, the file is a whole index without the extension, and git,
        // which checks no checksum, reads it so too (git v2.98.0 `read-cache.c:1737-1738`)
        let whole_without_extension = entries + 20;

        for len in (0..whole.len()).filter(|&len| len != whole_without_extension) {
            fs::write(&native_path, &whole[..len]).expect("cut the index");
            assert_unlisted(
                dir.path(),
                &format!("{len} of {} bytes of version {version}", whole.len()),
            );
        }
    }
}

#[test]
fn a_split_index_and_a_sparse_one_fail_no_build_and_are_reported() {
    let split = repository(&GENERATED, &["generated/rates.py"]);
    git(split.path(), &["update-index", "--split-index"]);
    assert_unlisted(split.path(), "a split index");

    let sparse = repository(&GENERATED, &["generated/rates.py", "app/price.py"]);
    write(sparse.path(), "other/deep/a.py", "");
    add(sparse.path(), &["other"]);
    git(sparse.path(), &["commit", "-qm", "a"]);
    git(
        sparse.path(),
        &[
            "sparse-checkout",
            "set",
            "--cone",
            "--sparse-index",
            "app",
            "generated",
        ],
    );
    assert!(
        git(sparse.path(), &["ls-files", "--sparse"]).contains("other/\n"),
        "the index holds a directory as one entry"
    );
    assert_unlisted(sparse.path(), "a sparse index");
}

/// Refreshes `index` whole and, from the same state, by `named`, and asserts that each makes the index a build makes,
/// which holds `expected`.
fn assert_refreshed(index: &Index, named: &[&str], expected: &[&str]) -> RefreshOutcome {
    let mut whole = index.clone();
    let outcome = whole.refresh(None, None).expect("refresh the tree");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(paths(&whole), expected, "a refresh of the tree");

    let mut parts = index.clone();
    let outcome = parts
        .refresh_paths(named.iter().copied(), None, None)
        .expect("refresh the paths");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(paths(&parts), expected, "a refresh of {named:?}");

    assert_eq!(paths(&build(index.root())), expected, "a build");
    outcome
}

#[test]
fn a_refresh_takes_in_a_file_added_to_git_and_drops_one_removed_from_it() {
    let dir = repository(&GENERATED, &["app/price.py"]);
    let before = build(dir.path());
    assert_eq!(paths(&before), WITHOUT_RATES);

    add(dir.path(), &["generated/rates.py"]);
    let outcome = assert_refreshed(&before, &["generated/rates.py"], &WITH_RATES);
    assert_eq!(outcome.added, ["generated/rates.py"]);

    let held = build(dir.path());
    git(dir.path(), &["rm", "-q", "--cached", "generated/rates.py"]);
    let outcome = assert_refreshed(&held, &["generated/rates.py"], &WITHOUT_RATES);
    assert_eq!(outcome.removed, ["generated/rates.py"]);
    assert_eq!(outcome.walked, ["generated"]);
}

#[test]
fn a_refresh_takes_in_and_drops_a_file_a_rule_for_files_hides_with_git() {
    let dir = repository(&[(".gitignore", "tags.*\n"), ("src/tags.rs", "")], &[]);
    let before = build(dir.path());
    let without = [".gitignore", "src"];
    let with = [".gitignore", "src", "src/tags.rs"];
    assert_eq!(paths(&before), without);

    add(dir.path(), &["src/tags.rs"]);
    assert_refreshed(&before, &["src/tags.rs"], &with);

    let held = build(dir.path());
    git(dir.path(), &["rm", "-q", "--cached", "src/tags.rs"]);
    assert_refreshed(&held, &["src/tags.rs"], &without);
}

#[test]
fn a_refresh_follows_the_files_of_an_ignored_directory_the_index_holds() {
    let dir = repository(&GENERATED, &["generated/rates.py"]);
    let index = build(dir.path());

    write(dir.path(), "generated/deep/made.py", "");
    assert_refreshed(&index, &["generated/deep/made.py"], &WITH_RATES);

    fs::remove_file(dir.path().join("generated/rates.py")).expect("remove");
    assert_refreshed(&index, &["generated/rates.py"], &WITHOUT_RATES);
}

#[test]
fn a_refresh_keeps_a_tracked_file_an_edited_gitignore_comes_to_hide() {
    let dir = repository(&GENERATED, &["app/price.py", "generated/rates.py"]);
    write(dir.path(), "app/made.py", "");
    let index = build(dir.path());

    write(dir.path(), ".gitignore", "generated/\napp/\n");

    assert_refreshed(&index, &[".gitignore"], &WITH_RATES);
}

#[test]
fn a_refresh_reads_again_a_list_it_could_not_read_before() {
    let dir = repository(&GENERATED, &["generated/rates.py"]);
    git(dir.path(), &["update-index", "--split-index"]);
    let index = built(dir.path()).index;
    assert_eq!(paths(&index), WITHOUT_RATES);

    git(dir.path(), &["update-index", "--no-split-index"]);

    assert_refreshed(&index, &["generated"], &WITH_RATES);
}

#[cfg(feature = "watch")]
#[test]
fn a_watch_follows_a_tracked_file_in_an_ignored_directory() {
    use std::time::{Duration, Instant};

    let dir = repository(&GENERATED, &["generated/rates.py"]);
    let (outcome, watcher) =
        Index::build_watched(dir.path(), &BuildOptions::default(), None, None).expect("build");
    let (mut index, mut watcher) = (outcome.index, watcher.expect("a watcher"));
    assert_eq!(paths(&index), WITH_RATES);

    fs::remove_file(dir.path().join("generated/rates.py")).expect("remove");
    let deadline = Instant::now() + Duration::from_secs(10);
    while index.entry("generated/rates.py").is_some() && Instant::now() < deadline {
        let changes = watcher.wait(Duration::from_secs(1)).expect("changes");
        let (_, followed) = index
            .refresh_paths_watched(changes.iter().map(String::as_str), &mut watcher, None, None)
            .expect("refresh the paths");
        followed.expect("the watcher follows");
    }

    assert_eq!(paths(&index), WITHOUT_RATES);
}
