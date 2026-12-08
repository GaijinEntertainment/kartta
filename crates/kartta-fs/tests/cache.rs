//! The shared cache contract: what builds that name one directory share, and what a failure there costs.
#![expect(
    clippy::expect_used,
    reason = "clippy's allow-expect-in-tests only covers #[cfg(test)] modules, and an integration test crate is built \
              without cfg(test) — so the workspace no-panic posture has to be waived here, where a failed expectation \
              is the assertion"
)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use common::tree;
use kartta_cache::Store;
use kartta_fs::{
    BuildError, BuildOptions, BuildOutcome, CancelToken, Case, Content, ContentCacheStats,
    ContentHash, ContentIndexStorage, ContentVisitor, GrepOptions, Index, Namespace, Patterns,
    merge_content_cache,
};

const DAY: Duration = Duration::from_hours(24);

fn cached(cache: &Path) -> BuildOptions {
    let mut options = BuildOptions::default();
    options.content_index = Some(ContentIndexStorage::Memory);
    options.content_cache = Some(cache.to_path_buf());
    options
}

fn build(root: &Path, options: &BuildOptions) -> BuildOutcome {
    let outcome = Index::build(root, options).expect("build the index");
    assert_eq!(outcome.errors.len(), 0, "{:?}", outcome.errors);
    outcome
}

fn packs_and_entries(cache: &Path) -> (u64, u64) {
    let stats = Store::open(cache).expect("open the store").stats();
    (stats.packs, stats.entries)
}

fn found(index: &Index, pattern: &str) -> Vec<String> {
    let patterns = Patterns::new([pattern], Case::Sensitive).expect("compile");
    let matches = index.grep(&patterns, &GrepOptions::default());
    let mut paths = index.paths();

    matches
        .files()
        .iter()
        .map(|file| paths.get(file.position()).to_owned())
        .collect()
}

#[test]
fn a_build_adds_only_the_contents_the_store_lacks_wherever_they_sit() {
    let cache = tempfile::tempdir().expect("cache dir");
    let first = tree(&[
        ("src/run.rs", "pub fn run() {}\n"),
        ("notes.md", "run it\n"),
    ]);
    let second = tree(&[
        ("lib/run.rs", "pub fn run() {}\n"),
        ("docs/notes.md", "run it\n"),
        ("new.txt", "gamma\n"),
    ]);

    build(first.path(), &cached(cache.path()));
    let index = build(second.path(), &cached(cache.path())).index;

    assert_eq!(
        packs_and_entries(cache.path()),
        (2, 3),
        "the second pack holds the one content the first lacks"
    );
    assert_eq!(found(&index, "pub fn run"), ["lib/run.rs"]);
    assert_eq!(found(&index, "gamma"), ["new.txt"]);
}

#[test]
fn a_file_past_one_read_chunk_is_shared_as_a_small_one_is() {
    let cache = tempfile::tempdir().expect("cache dir");
    let large = "needle in a haystack\n".repeat(10_000);
    let first = tree(&[("large.txt", &large)]);
    let second = tree(&[("moved/large.txt", &large), ("new.txt", "gamma\n")]);

    build(first.path(), &cached(cache.path()));
    let index = build(second.path(), &cached(cache.path())).index;

    assert!(large.len() > 64 * 1024, "{} bytes", large.len());
    assert_eq!(
        packs_and_entries(cache.path()),
        (2, 2),
        "the second pack holds only the small file"
    );
    assert_eq!(found(&index, "needle"), ["moved/large.txt"]);
    assert_eq!(found(&index, "absent"), Vec::<String>::new());
}

#[test]
fn the_build_that_publishes_a_ninth_pack_merges_the_store() {
    let cache = tempfile::tempdir().expect("cache dir");
    let builds = 9;

    for at in 0..builds {
        let content = format!("content of build {at}\n");
        let root = tree(&[("file.txt", &content)]);
        build(root.path(), &cached(cache.path()));
    }

    assert_eq!(packs_and_entries(cache.path()), (1, builds));
}

#[test]
fn a_build_that_publishes_nothing_still_merges_a_store_past_eight_packs() {
    let cache = tempfile::tempdir().expect("cache dir");
    let packs = 9;
    let namespace = Namespace::new("elsewhere", b"1");
    for at in 0..packs {
        let writer = Store::open(cache.path()).expect("open").writer();
        let content = format!("published elsewhere {at}");
        writer
            .insert(
                &namespace,
                &ContentHash::of(content.as_bytes()),
                content.as_bytes(),
            )
            .expect("insert");
        writer.publish().expect("publish");
    }
    let empty = tree(&[]);

    build(empty.path(), &cached(cache.path()));

    assert_eq!(packs_and_entries(cache.path()), (1, packs));
}

fn publish_elsewhere(cache: &Path, packs: u64) {
    let namespace = Namespace::new("elsewhere", b"1");
    for at in 0..packs {
        let writer = Store::open(cache).expect("open").writer();
        let content = format!("published elsewhere {at}");
        writer
            .insert(
                &namespace,
                &ContentHash::of(content.as_bytes()),
                content.as_bytes(),
            )
            .expect("insert");
        writer.publish().expect("publish");
    }
}

fn skipping_merges(cache: &Path) -> BuildOptions {
    let mut options = cached(cache);
    options.content_cache_skip_merge = true;
    options
}

#[test]
fn a_build_that_skips_the_merge_leaves_a_store_past_eight_packs_as_it_was_plus_its_own_pack() {
    let cache = tempfile::tempdir().expect("cache dir");
    publish_elsewhere(cache.path(), 9);
    let root = tree(&[("a.txt", "alpha\n")]);

    let index = build(root.path(), &skipping_merges(cache.path())).index;

    assert_eq!(packs_and_entries(cache.path()), (10, 10));
    let stats = cache_stats(&index);
    assert_eq!((stats.skipped_merges(), stats.counts().merged), (1, 0));
}

#[test]
fn a_build_that_skips_the_merge_removes_nothing_older_than_its_time_to_live() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let cache = tempfile::tempdir().expect("cache dir");
    let pack = plant_unreadable_pack(cache.path(), "two days old", 2 * DAY);
    let mut options = skipping_merges(cache.path());
    options.content_cache_ttl = DAY;

    build(root.path(), &options);

    assert!(pack.exists());
}

#[test]
fn a_refresh_of_a_build_that_skips_the_merge_skips_it_too() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let cache = tempfile::tempdir().expect("cache dir");
    let mut options = skipping_merges(cache.path());
    options.content_cache_ttl = DAY;
    options.stamps = true;
    let mut index = build(root.path(), &options).index;
    let pack = plant_unreadable_pack(cache.path(), "two days old", 2 * DAY);
    publish_elsewhere(cache.path(), 9);

    let refreshed = index.refresh(None, None).expect("refresh");

    assert_eq!(refreshed.errors.len(), 0, "{:?}", refreshed.errors);
    assert!(pack.exists());
    assert_eq!(packs_and_entries(cache.path()), (10, 10));
    assert_eq!(cache_stats(&index).skipped_merges(), 2);
}

#[test]
fn a_refresh_shares_the_files_it_reads_through_the_same_store() {
    let cache = tempfile::tempdir().expect("cache dir");
    let root = tree(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);
    let mut options = cached(cache.path());
    options.stamps = true;
    let mut index = build(root.path(), &options).index;
    fs::write(root.path().join("b.txt"), "gamma, longer\n").expect("rewrite");

    let refreshed = index.refresh(None, None).expect("refresh");

    assert_eq!(refreshed.errors.len(), 0, "{:?}", refreshed.errors);
    assert_eq!(packs_and_entries(cache.path()), (2, 3));
    assert_eq!(found(&index, "gamma"), ["b.txt"]);
}

#[test]
fn a_cache_that_cannot_be_opened_costs_only_the_sharing() {
    let root = tree(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);
    let not_a_directory = tempfile::NamedTempFile::new().expect("temp file");
    let options = cached(not_a_directory.path());

    let outcome = Index::build(root.path(), &options).expect("build the index");

    assert!(
        matches!(
            outcome.errors.as_slice(),
            [BuildError::Cache { native_path, .. }] if native_path == not_a_directory.path()
        ),
        "{:?}",
        outcome.errors
    );
    let index = outcome.index;
    assert_eq!(
        index.content_index_stats().map(|stats| stats.files()),
        Some(2)
    );
    assert_eq!(found(&index, "alpha"), ["a.txt"]);
}

#[derive(Debug, PartialEq)]
struct Visited {
    path: String,
    cached: Option<Vec<u8>>,
}

struct Lengths {
    namespace: Namespace,
    visited: Mutex<Vec<Visited>>,
}

impl Lengths {
    fn new() -> Self {
        Self {
            namespace: Namespace::new("lengths", b"byte length, little-endian usize, 1"),
            visited: Mutex::new(Vec::new()),
        }
    }

    fn visited(self) -> Vec<Visited> {
        let mut visited = self.visited.into_inner().expect("lock");
        visited.sort_by(|left, right| left.path.cmp(&right.path));
        visited
    }
}

impl ContentVisitor for Lengths {
    fn wants(&self, _path: &str) -> bool {
        true
    }

    fn visit(&self, content: Content<'_>) {
        let cached = content.cached(&self.namespace).map(<[u8]>::to_vec);
        if cached.is_none() {
            content.cache(&self.namespace, &content.bytes().len().to_le_bytes());
        }
        self.visited.lock().expect("lock").push(Visited {
            path: content.path().to_owned(),
            cached,
        });
    }
}

fn build_visited(root: &Path, options: &BuildOptions, visitor: &Lengths) {
    let outcome = Index::build_with(root, options, Some(visitor), None).expect("build the index");
    assert_eq!(outcome.errors.len(), 0, "{:?}", outcome.errors);
}

#[test]
fn a_visitor_finds_what_a_build_of_another_tree_cached_for_the_same_content() {
    let cache = tempfile::tempdir().expect("cache dir");
    let content = "alpha\n";
    let first = tree(&[("a.txt", content)]);
    let moved = tree(&[("moved/a.txt", content)]);
    let before = Lengths::new();
    let after = Lengths::new();

    build_visited(first.path(), &cached(cache.path()), &before);
    build_visited(moved.path(), &cached(cache.path()), &after);

    assert_eq!(
        before.visited(),
        [Visited {
            path: "a.txt".to_owned(),
            cached: None,
        }]
    );
    assert_eq!(
        after.visited(),
        [Visited {
            path: "moved/a.txt".to_owned(),
            cached: Some(content.len().to_le_bytes().to_vec()),
        }]
    );
    assert_eq!(
        packs_and_entries(cache.path()),
        (1, 2),
        "the trigrams and the visitor's entry share the first build's pack"
    );
}

#[test]
fn a_visitor_without_a_content_index_still_shares_through_the_cache() {
    let cache = tempfile::tempdir().expect("cache dir");
    let root = tree(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);
    let mut options = BuildOptions::default();
    options.content_cache = Some(cache.path().to_path_buf());

    build_visited(root.path(), &options, &Lengths::new());

    assert_eq!(packs_and_entries(cache.path()), (1, 2));
}

fn plant_unreadable_pack(cache: &Path, name: &str, age: Duration) -> PathBuf {
    let pack = cache.join(format!("{name}.pack"));
    fs::File::create(&pack)
        .and_then(|file| file.set_modified(SystemTime::now() - age))
        .expect("plant a pack of another format");
    pack
}

#[test]
fn a_build_removes_what_is_older_than_the_time_to_live_it_names() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let cache = tempfile::tempdir().expect("cache dir");
    let pack = plant_unreadable_pack(cache.path(), "two days old", 2 * DAY);
    let mut options = cached(cache.path());
    options.content_cache_ttl = DAY;

    build(root.path(), &options);

    assert!(!pack.exists());
}

#[test]
fn a_refresh_removes_what_is_older_than_the_build_s_time_to_live() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let cache = tempfile::tempdir().expect("cache dir");
    let mut options = cached(cache.path());
    options.content_cache_ttl = DAY;
    let mut index = build(root.path(), &options).index;
    let pack = plant_unreadable_pack(cache.path(), "two days old", 2 * DAY);

    let refreshed = index.refresh(None, None).expect("refresh");

    assert_eq!(refreshed.errors.len(), 0, "{:?}", refreshed.errors);
    assert!(!pack.exists());
}

#[test]
fn a_time_to_live_of_zero_is_a_week_and_never_empties_the_store() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let cache = tempfile::tempdir().expect("cache dir");
    let kept = plant_unreadable_pack(cache.path(), "two days old", 2 * DAY);
    let expired = plant_unreadable_pack(cache.path(), "eight days old", 8 * DAY);
    let options = cached(cache.path());

    build(root.path(), &options);

    assert_eq!(options.content_cache_ttl, Duration::ZERO);
    assert!(kept.exists() && !expired.exists());
    assert_eq!(packs_and_entries(cache.path()), (1, 1));
}

#[test]
fn a_merge_with_no_build_folds_the_packs_and_reads_a_time_to_live_of_zero_as_a_week() {
    let cache = tempfile::tempdir().expect("cache dir");
    publish_elsewhere(cache.path(), 9);
    let two_days_old = plant_unreadable_pack(cache.path(), "two days old", 2 * DAY);
    let eight_days_old = plant_unreadable_pack(cache.path(), "eight days old", 8 * DAY);

    let counts = merge_content_cache(cache.path(), Duration::ZERO).expect("merge");

    assert_eq!(
        (counts.merged, counts.unreadable, counts.expired),
        (9, 1, 0)
    );
    assert!(two_days_old.exists() && !eight_days_old.exists());
    assert_eq!(packs_and_entries(cache.path()), (1, 9));
}

#[test]
fn a_merge_with_no_build_removes_what_is_older_than_the_time_to_live_it_names() {
    let cache = tempfile::tempdir().expect("cache dir");
    let pack = plant_unreadable_pack(cache.path(), "two days old", 2 * DAY);

    let counts = merge_content_cache(cache.path(), DAY).expect("merge");

    assert_eq!(counts.unreadable, 1);
    assert!(!pack.exists());
}

#[test]
fn a_merge_with_no_build_answers_why_it_could_not_open_the_directory() {
    let not_a_directory = tempfile::NamedTempFile::new().expect("a file");

    assert!(merge_content_cache(not_a_directory.path(), Duration::ZERO).is_err());
}

#[test]
fn a_build_without_a_cache_hands_the_visitor_no_entry() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let lengths = Lengths::new();

    build_visited(root.path(), &BuildOptions::default(), &lengths);

    assert_eq!(
        lengths.visited(),
        [Visited {
            path: "a.txt".to_owned(),
            cached: None,
        }]
    );
}

const fn cache_stats(index: &Index) -> ContentCacheStats {
    index
        .content_cache_stats()
        .expect("the build named a cache")
}

#[test]
fn a_cold_build_counts_its_misses_and_what_it_published_and_a_warm_one_its_hits() {
    let cache = tempfile::tempdir().expect("cache dir");
    let root = tree(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);

    let cold = cache_stats(&build(root.path(), &cached(cache.path())).index);
    let warm = cache_stats(&build(root.path(), &cached(cache.path())).index);

    let (cold, warm) = (cold.counts(), warm.counts());
    assert_eq!(
        (cold.hits, cold.misses, cold.published, cold.unpublished),
        (0, 2, 2, 0)
    );
    assert_eq!((warm.hits, warm.misses, warm.published), (2, 0, 0));
    assert!(warm.hit_bytes > 0 && cold.published_bytes == warm.hit_bytes);
}

#[test]
fn a_build_that_named_no_cache_has_no_cache_stats() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let mut options = BuildOptions::default();
    options.content_index = Some(ContentIndexStorage::Memory);

    assert_eq!(
        build(root.path(), &options).index.content_cache_stats(),
        None
    );
}

#[test]
fn a_build_that_reads_nothing_for_the_cache_it_named_has_no_cache_stats() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let parent = tempfile::tempdir().expect("cache parent");
    let cache = parent.path().join("cache");
    let mut options = BuildOptions::default();
    options.content_cache = Some(cache.clone());

    assert_eq!(
        build(root.path(), &options).index.content_cache_stats(),
        None
    );
    assert!(!cache.exists(), "no walk opened the directory");
}

#[test]
fn a_cache_that_cannot_be_opened_counts_each_walk_that_tried() {
    let root = tree(&[("a.txt", "alpha\n")]);
    let not_a_directory = tempfile::NamedTempFile::new().expect("temp file");
    let mut options = cached(not_a_directory.path());
    options.stamps = true;
    let mut index = Index::build(root.path(), &options)
        .expect("build the index")
        .index;
    let built = cache_stats(&index);

    index.refresh(None, None).expect("refresh");

    assert_eq!((built.unopened(), built.counts().misses), (1, 0));
    assert_eq!(cache_stats(&index).unopened(), 2);
}

#[cfg(unix)]
#[test]
fn a_refresh_whose_walk_fails_still_counts_the_open_it_tried() {
    use std::os::unix::fs::PermissionsExt;

    let root = tree(&[("a.txt", "alpha\n")]);
    let not_a_directory = tempfile::NamedTempFile::new().expect("temp file");
    let mut options = cached(not_a_directory.path());
    options.stamps = true;
    let mut index = Index::build(root.path(), &options)
        .expect("build the index")
        .index;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o000)).expect("lock the root");

    let refreshed = index.refresh(None, None);

    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).expect("unlock the root");
    // a user whom permissions do not bind, as root is, lists the root all the same
    let Err(error) = refreshed else {
        return;
    };
    assert!(matches!(error, BuildError::Walk(_)), "{error:?}");
    assert_eq!(cache_stats(&index).unopened(), 2);
}

#[test]
fn a_refresh_adds_what_its_store_counted_to_the_build_s_counts() {
    let cache = tempfile::tempdir().expect("cache dir");
    let root = tree(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);
    let mut options = cached(cache.path());
    options.stamps = true;
    let mut index = build(root.path(), &options).index;
    fs::write(root.path().join("b.txt"), "gamma, longer\n").expect("rewrite");

    index.refresh(None, None).expect("refresh");

    let counts = cache_stats(&index).counts();
    assert_eq!((counts.misses, counts.published), (3, 3));
}

struct Cancelling {
    namespace: Namespace,
    cancel: CancelToken,
}

impl ContentVisitor for Cancelling {
    fn wants(&self, _path: &str) -> bool {
        true
    }

    fn visit(&self, content: Content<'_>) {
        if content.cached(&self.namespace).is_none() {
            content.cache(&self.namespace, b"seen");
        }
        self.cancel.cancel();
    }
}

fn cancelling() -> Cancelling {
    Cancelling {
        namespace: Namespace::new("cancelling", b"1"),
        cancel: CancelToken::new(),
    }
}

#[test]
fn a_refresh_cancelled_in_its_walk_adds_its_lookups_and_counts_what_it_computed_as_unpublished() {
    let cache = tempfile::tempdir().expect("cache dir");
    let root = tree(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);
    let mut options = cached(cache.path());
    options.stamps = true;
    let mut index = build(root.path(), &options).index;
    let built = cache_stats(&index).counts();
    fs::write(root.path().join("b.txt"), "gamma, longer\n").expect("rewrite");
    let visitor = cancelling();

    let refreshed = index.refresh(Some(&visitor), Some(&visitor.cancel));

    assert!(matches!(refreshed, Err(BuildError::Cancelled)));
    let counted = cache_stats(&index).counts();
    assert!(counted.misses > built.misses, "{counted:?}");
    assert_eq!(counted.published, built.published);
    assert!(counted.unpublished > built.unpublished, "{counted:?}");
}

#[test]
fn a_refresh_of_named_paths_cancelled_in_its_walk_adds_its_lookups_and_what_it_computed() {
    let cache = tempfile::tempdir().expect("cache dir");
    let root = tree(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);
    let mut options = cached(cache.path());
    options.stamps = true;
    let mut index = build(root.path(), &options).index;
    let built = cache_stats(&index).counts();
    fs::write(root.path().join("b.txt"), "gamma, longer\n").expect("rewrite");
    let visitor = cancelling();

    let refreshed = index.refresh_paths(["b.txt"], Some(&visitor), Some(&visitor.cancel));

    assert!(refreshed.is_err());
    let counted = cache_stats(&index).counts();
    assert!(counted.misses > built.misses, "{counted:?}");
    assert!(
        counted.published + counted.unpublished > built.published + built.unpublished,
        "{counted:?}"
    );
}

#[test]
fn a_refresh_of_named_paths_adds_what_its_store_counted_to_the_build_s_counts() {
    let cache = tempfile::tempdir().expect("cache dir");
    let root = tree(&[("a.txt", "alpha\n"), ("b.txt", "beta\n")]);
    let mut options = cached(cache.path());
    options.stamps = true;
    let mut index = build(root.path(), &options).index;
    fs::write(root.path().join("b.txt"), "gamma, longer\n").expect("rewrite");

    index.refresh_paths(["b.txt"], None, None).expect("refresh");

    let counts = cache_stats(&index).counts();
    assert_eq!((counts.misses, counts.published), (3, 3));
}

#[test]
fn the_build_that_merges_the_store_counts_the_packs_it_merged() {
    let cache = tempfile::tempdir().expect("cache dir");
    let namespace = Namespace::new("elsewhere", b"1");
    for at in 0..9 {
        let writer = Store::open(cache.path()).expect("open").writer();
        let content = format!("published elsewhere {at}");
        writer
            .insert(
                &namespace,
                &ContentHash::of(content.as_bytes()),
                content.as_bytes(),
            )
            .expect("insert");
        writer.publish().expect("publish");
    }
    let empty = tree(&[]);

    let index = build(empty.path(), &cached(cache.path())).index;

    let stats = cache_stats(&index);
    let counts = stats.counts();
    assert_eq!(
        (counts.merged, counts.unremoved, stats.skipped_merges()),
        (9, 0, 0)
    );
}
