use std::io;
use std::marker::PhantomData;
use std::num::{NonZeroU64, NonZeroUsize};
use std::ops::Range;
use std::{iter, slice};

use kartta_walk::{CancelToken, EntryKind};
use rayon::prelude::*;

use crate::content_index::Narrowed;
use crate::filter::Filter;
use crate::index::{Index, Paths, node_sized};
use crate::list::{excluded_ancestor, is_below};
use crate::matches::{Failure, Line, LineKind, MatchedFile, Matches, Narrowing, Tally, Total};
use crate::patterns::Patterns;
use crate::scan::{Found, Scanned, Scanner};

const BATCH: usize = 256;
const MIN_FILES_PER_SCANNER: usize = 16;
const PLAN_CHUNK_LEN: usize = 16 * 1024;
/// How many files the first batch of a group search holds, and how many scanners share a batch at most. Each batch is
/// twice as long as the one before, so a search reads at most about twice the files up to the match of its last group.
const FIRST_BATCH: usize = 8;
const GROUPED_AT_ONCE: usize = 2048;

/// Which files a content search reads, how much of each match it reports, and when it stops.
///
/// Every bound is absent by default, which searches every regular file the index holds that is not binary and returns
/// every match.
///
/// # Examples
///
/// ```
/// use kartta_fs::{Filter, GrepOptions};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let sources = Filter::new(["*.rs"])?;
/// let vendored = Filter::new(["**/vendor"])?;
/// let options = GrepOptions::default()
///     .filter(&sources)
///     .exclude(&vendored)
///     .context(2)
///     .limit(100);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct GrepOptions<'a> {
    /// The files to search, matched by their root-relative path. `None` searches every regular file.
    pub filter: Option<&'a Filter>,
    /// The files to leave out, matched by their root-relative path: a matched file is not searched, and a matched
    /// directory is not searched together with everything beneath it, as [`ListOptions::exclude`](crate::ListOptions)
    /// treats one. [`Matches::excluded`] counts the files it removed. `None` excludes nothing.
    pub exclude: Option<&'a Filter>,
    /// How many lines before and after each match to report beside it.
    pub context: usize,
    /// How many matching lines to return at most, spent in index order. Context lines do not count. `None` returns
    /// every match.
    pub limit: Option<NonZeroUsize>,
    /// Whether to search every candidate past the limit, counting every match there without returning one.
    ///
    /// Off by default, because it reads the rest of the tree, where a search without it stops at the first match past
    /// the limit. On, the answer carries [`Matches::total_lines`] and [`Matches::total_files`].
    pub count_all: bool,
    /// Whether a file's search ends at its first matching line, so each matched file reports one and
    /// [`GrepOptions::limit`] counts files.
    ///
    /// Off by default. On, a file's search ends at that match, so no context line follows it, and
    /// [`GrepOptions::count_all`] counts one line a matched file: [`Matches::total_lines`] equals
    /// [`Matches::total_files`].
    pub first_match: bool,
    /// How many bytes of a line to report. A longer matching line is cut around its first match and a longer context
    /// line keeps its start; [`Line::cut`] says how much each lost. `None` reports lines whole.
    ///
    /// A cut never splits a character, and never leaves a line empty: a limit narrower than the character the kept
    /// text starts on keeps that one character whole, so a limit under four bytes may be exceeded by up to three. A
    /// matching line cut to nothing would report a match without the text that matched.
    pub max_line_bytes: Option<NonZeroUsize>,
    /// The largest file to search. A larger one is skipped unread and counted in [`Matches::oversized`]. `None`
    /// searches every size.
    ///
    /// Files are streamed, so a file's size costs no memory; a line's does, because the searcher holds a whole line at
    /// a time. A file holding a line longer than 256 MiB is therefore a [`Matches::failures`] entry whatever this is
    /// set to, rather than a buffer grown to the file's size.
    pub max_file_bytes: Option<NonZeroU64>,
    /// An outside stop signal, checked before each file. A search it stops reports what it covered, with
    /// [`Matches::cancelled`] set; which files that is depends on which threads checked the signal first, so two
    /// cancelled searches of one tree may cover different files.
    pub cancel: Option<&'a CancelToken>,
}

impl<'a> GrepOptions<'a> {
    /// Searches only the files `filter` selects.
    #[must_use]
    pub const fn filter(mut self, filter: &'a Filter) -> Self {
        self.filter = Some(filter);
        self
    }

    /// Leaves out every file `exclude` matches, and everything beneath a matched directory.
    #[must_use]
    pub const fn exclude(mut self, exclude: &'a Filter) -> Self {
        self.exclude = Some(exclude);
        self
    }

    /// Reports `context` lines before and after each match.
    #[must_use]
    pub const fn context(mut self, context: usize) -> Self {
        self.context = context;
        self
    }

    /// Returns at most `limit` matching lines. `0` lifts the bound, as `None` does.
    #[must_use]
    pub const fn limit(mut self, limit: usize) -> Self {
        self.limit = NonZeroUsize::new(limit);
        self
    }

    /// Counts every match past the limit.
    #[must_use]
    pub const fn count_all(mut self) -> Self {
        self.count_all = true;
        self
    }

    /// Ends each file's search at its first matching line.
    #[must_use]
    pub const fn first_match(mut self) -> Self {
        self.first_match = true;
        self
    }

    /// Reports at most `max` bytes of each line. `0` lifts the bound, as `None` does.
    #[must_use]
    pub const fn max_line_bytes(mut self, max: usize) -> Self {
        self.max_line_bytes = NonZeroUsize::new(max);
        self
    }

    /// Skips files larger than `max` bytes. `0` lifts the bound, as `None` does.
    #[must_use]
    pub const fn max_file_bytes(mut self, max: u64) -> Self {
        self.max_file_bytes = NonZeroU64::new(max);
        self
    }

    /// Stops the search once `cancel` is cancelled.
    #[must_use]
    pub const fn cancel(mut self, cancel: &'a CancelToken) -> Self {
        self.cancel = Some(cancel);
        self
    }
}

/// What an [`Index::search_groups`] looks for: the groups of files it has found no match in, and how much it may read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GroupSearch<G> {
    /// The groups no file read so far holds a match for, which a search takes out as it finds one.
    pub open: Vec<G>,
    /// How many files may still be read, by one search or by several in turn.
    pub files_left: usize,
    /// The most bytes a file holds to be read; a larger one is skipped, and counts as read. `0` lifts the bound.
    pub max_file_bytes: u64,
}

impl<G: Eq> GroupSearch<G> {
    /// A search for the groups `open` in at most `files_left` files of at most `max_file_bytes` each.
    #[must_use]
    pub const fn new(open: Vec<G>, files_left: usize, max_file_bytes: u64) -> Self {
        Self {
            open,
            files_left,
            max_file_bytes,
        }
    }
}

impl Index {
    /// Searches the content of indexed files for `patterns`, line by line, and answers in index order.
    ///
    /// A line matches when any pattern matches it. The answer lists the matched files in [`Index::entries`] order with
    /// their lines in file order, so it is the same on every run however the search was scheduled, and
    /// [`GrepOptions::limit`] takes the first matches in that order rather than the best. A cancellation is the
    /// exception: which files it turns away depends on which threads checked it first.
    ///
    /// Only regular files are searched. A symlink is reported, never read through, so one the filter selects is
    /// counted in [`Matches::symlinks`] and its target, when it lies inside the tree, is searched under its own path. A
    /// binary file is skipped, by the rule [`Index::is_binary`] applies: an extension in
    /// [`BuildOptions::binary_extensions`](crate::BuildOptions::binary_extensions) skips it unopened, and otherwise a
    /// NUL in its first 64 KiB does.
    ///
    /// [`Matches`] accounts for every candidate the search did not cover. Once the limit fills, the search reads on
    /// only until one more match proves the cut, so [`Matches::truncated`] is exact. A limited search that finds no
    /// further match reads every candidate, as a search without a limit does. [`GrepOptions::count_all`] reads every
    /// candidate in any case, and counts what lies past the limit.
    ///
    /// **This reads the filesystem**: a candidate is opened when it is searched, and what is read is the file as it is
    /// then, not as it was at the walk. The size and the binary verdict each open learns are kept, as [`Index::size`]
    /// and [`Index::is_binary`] keep theirs, so a candidate whose kept verdict is binary, or whose kept size exceeds
    /// [`GrepOptions::max_file_bytes`], is skipped without being opened again, and one whose kept verdict is text is
    /// searched without its first 64 KiB being checked again: each file has the one verdict [`Index::is_binary`]
    /// answers, from the first read that settled it.
    ///
    /// An index built with [`BuildOptions::content_index`](crate::BuildOptions::content_index) opens fewer files: a
    /// candidate missing a trigram every match must contain is counted in [`Matches::ruled_out`] and never read, and
    /// [`Matches::narrowing`] says whether the index narrowed the search, or why it did not. Which
    /// files hold a match is the same either way, as of the content the build read; a file changed since the build is
    /// ruled in or out by that content.
    ///
    /// The search runs on the index's threads, as many as [`Index::threads`] reports.
    ///
    /// # Examples
    ///
    /// ```
    /// use kartta_fs::{BuildOptions, Case, GrepOptions, Index, Patterns};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let dir = tempfile::tempdir()?;
    /// std::fs::create_dir_all(dir.path().join("src"))?;
    /// std::fs::write(dir.path().join("src/main.rs"), "fn main() {\n    run();\n}\n")?;
    /// std::fs::write(dir.path().join("src/run.rs"), "pub fn run() {}\n")?;
    ///
    /// let index = Index::build(dir.path(), &BuildOptions::default())?.index;
    ///
    /// let patterns = Patterns::new([r"\brun\("], Case::Sensitive)?;
    /// let found = index.grep(&patterns, &GrepOptions::default());
    /// let mut paths = index.paths();
    /// let hits: Vec<(String, u64)> = found
    ///     .files()
    ///     .iter()
    ///     .flat_map(|file| {
    ///         let path = paths.get(file.position()).to_owned();
    ///         file.lines().iter().map(move |line| (path.clone(), line.number()))
    ///     })
    ///     .collect();
    /// assert_eq!(hits, [("src/main.rs".to_owned(), 2), ("src/run.rs".to_owned(), 1)]);
    /// assert!(!found.truncated() && found.unsearched() == 0, "a complete answer");
    ///
    /// let capped = index.grep(&patterns, &GrepOptions::default().limit(1));
    /// assert_eq!(capped.lines(), 1);
    /// assert!(capped.truncated(), "the second match was seen and turned away");
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn grep(&self, patterns: &Patterns, options: &GrepOptions<'_>) -> Matches<'_> {
        let mut answers = self.on_threads(|| {
            self.grep_on_current_threads(slice::from_ref(patterns), options, PLAN_CHUNK_LEN)
        });
        answers.swap_remove(0)
    }

    /// Searches the content of indexed files once for several pattern sets, and answers each set as [`Index::grep`]
    /// answers it alone, in the order of `sets`.
    ///
    /// A file is opened at most once, and its bytes stream through the matcher of each set that still searches it, so
    /// a call of several sets opens a file once where a call of [`Index::grep`] per set opens it once a set. Each set
    /// keeps its own limit, truncation, counts and content-index narrowing, and its own batches of the candidates that
    /// narrowing admits: a set whose cut is proven takes no file past its batch that proved it into its answer, though
    /// its matcher can still run over the rest of a batch another set searches. The search ends once every set has
    /// stopped or the candidates run out.
    ///
    /// Each answer is the one [`Index::grep`] gives for its set alone over the same file contents, save for a
    /// cancellation: as there, which files it turns away is the scheduler's choice, and it marks only the sets it left
    /// a file unsearched for. A read that fails fails the file for the sets whose read met it. An empty slice of sets
    /// returns an empty `Vec` and reads no file.
    ///
    /// # Examples
    ///
    /// ```
    /// use kartta_fs::{BuildOptions, Case, GrepOptions, Index, Patterns};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let dir = tempfile::tempdir()?;
    /// std::fs::write(dir.path().join("a.rs"), "fn run() {}\nfn stop() {}\n")?;
    /// std::fs::write(dir.path().join("b.rs"), "fn run() {}\n")?;
    ///
    /// let index = Index::build(dir.path(), &BuildOptions::default())?.index;
    ///
    /// let run = Patterns::new([r"fn run"], Case::Sensitive)?;
    /// let stop = Patterns::new([r"fn stop"], Case::Sensitive)?;
    /// let [runs, stops] = <[_; 2]>::try_from(index.grep_each(&[run, stop], &GrepOptions::default().limit(1)))
    ///     .map_err(|_| "two sets, two answers")?;
    ///
    /// assert_eq!((runs.lines(), runs.truncated()), (1, true), "the second run is past the limit of its set");
    /// assert_eq!((stops.lines(), stops.truncated()), (1, false), "the stop is the only one of its set");
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn grep_each(&self, sets: &[Patterns], options: &GrepOptions<'_>) -> Vec<Matches<'_>> {
        if sets.is_empty() {
            return Vec::new();
        }
        self.on_threads(|| self.grep_on_current_threads(sets, options, PLAN_CHUNK_LEN))
    }

    /// Finds which groups of files hold a line that `patterns` match, and takes them out of the `open` ones of
    /// `search`: `group_of` names the group of a file by its path, and `None` leaves the file out.
    ///
    /// It reads the files of the open groups that [`Index::grep`] searches, in index order and in growing batches, each
    /// no further than its first match, and takes a group out after the batch that holds its match. Each file of a
    /// batch takes one from `search.files_left`; one skipped for its size, or whose read fails, does too and counts as
    /// one without a match. The search ends when none is left, and a group still open then may match in a file it did
    /// not reach. So the index and the search alone decide which files are read, never the threads. `group_of` runs on
    /// the index's threads, on several files at a time.
    ///
    /// # Errors
    ///
    /// Returns why the content index cannot narrow the search, with no file read, since such a search would read every
    /// file of an open group: any [`Narrowing`] but [`Narrowing::Narrowed`].
    ///
    /// # Examples
    ///
    /// ```
    /// use kartta_fs::{BuildOptions, Case, ContentIndexStorage, GroupSearch, Index, Patterns};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let dir = tempfile::tempdir()?;
    /// std::fs::write(dir.path().join("a.rs"), "fn run() {}\n")?;
    /// std::fs::write(dir.path().join("b.md"), "running\n")?;
    /// let mut options = BuildOptions::default();
    /// options.content_index = Some(ContentIndexStorage::Memory);
    /// let index = Index::build(dir.path(), &options)?.index;
    ///
    /// let mut search = GroupSearch::new(vec!["rs", "md"], 1000, 1024 * 1024);
    /// let run = Patterns::new([r"\brun\b"], Case::Sensitive)?;
    /// let told = index.search_groups(&run, &mut search, |path| {
    ///     Some(if path.ends_with(".rs") { "rs" } else { "md" })
    /// });
    ///
    /// assert!(told.is_ok());
    /// assert_eq!(search.open, ["md"]);
    /// # Ok(())
    /// # }
    /// ```
    pub fn search_groups<G: Eq + Send + Sync>(
        &self,
        patterns: &Patterns,
        search: &mut GroupSearch<G>,
        group_of: impl Fn(&str) -> Option<G> + Sync,
    ) -> Result<(), Narrowing> {
        self.on_threads(|| self.search_groups_on_current_threads(patterns, search, &group_of))
    }

    fn search_groups_on_current_threads<G: Eq + Send + Sync>(
        &self,
        patterns: &Patterns,
        search: &mut GroupSearch<G>,
        group_of: impl Fn(&str) -> Option<G> + Sync,
    ) -> Result<(), Narrowing> {
        let narrowed = self.narrowed(patterns.requirement())?;
        let options = GrepOptions::default()
            .first_match()
            .max_file_bytes(search.max_file_bytes);
        let sets = slice::from_ref(patterns);
        let group_at = |paths: &mut Paths<'_>, at: usize| {
            let path = paths.get(at);
            let group = (!self.binary_extensions().matches(path)).then(|| group_of(path))??;
            Some((at, group))
        };
        let holds_match = |scanner: &mut Scanner<'_>, at: usize| {
            let scanned = scanner.scan(at, &[Some(1)]);
            matches!(scanned, Scanned::Searched(found) if matches!(&found[..], [Some(Ok(found))] if found.kept > 0))
        };
        let mut admitted = (0..self.len())
            .filter(|&at| narrowed.admits(at) && self.kind_at(at) == EntryKind::File)
            .peekable();
        let mut unread: Vec<(usize, G)> = Vec::new();
        let mut batch = FIRST_BATCH;
        while search.files_left > 0 && !search.open.is_empty() {
            while unread.len() < batch && admitted.peek().is_some() {
                let chunk: Vec<usize> = admitted.by_ref().take(GROUPED_AT_ONCE).collect();
                let grouped = (chunk.par_iter())
                    .map_init(|| self.paths(), |paths, &at| group_at(paths, at))
                    .flatten()
                    .filter(|(_, group)| search.open.contains(group));
                unread.par_extend(grouped);
            }
            let read = unread.len().min(batch).min(search.files_left);
            if read == 0 {
                break;
            }
            let matched: Vec<G> = (unread.par_drain(..read))
                .with_min_len(batch / FIRST_BATCH)
                .map_init(
                    || Scanner::new(self, sets, &options),
                    |scanner, (at, group)| holds_match(scanner, at).then_some(group),
                )
                .flatten()
                .collect();
            search.files_left -= read;
            search.open.retain(|group| !matched.contains(group));
            unread.retain(|(_, group)| search.open.contains(group));
            batch *= 2;
        }
        Ok(())
    }

    fn grep_on_current_threads(
        &self,
        sets: &[Patterns],
        options: &GrepOptions<'_>,
        run_len: usize,
    ) -> Vec<Matches<'_>> {
        let narrowed: Vec<Result<Narrowed, Narrowing>> = sets
            .iter()
            .map(|set| self.narrowed(set.requirement()))
            .collect();
        let (runs, tally) = self.plan_grep(options, &narrowed, run_len);
        let mut folds: Vec<Fold<'_>> = narrowed
            .into_iter()
            .map(|narrowed| Fold::new(options, tally, narrowed))
            .collect();
        let mut batches = runs.iter().flat_map(|run| run.chunks(BATCH).enumerate());

        while let Some((chunk, batch)) = batches.next() {
            if chunk == 0 {
                folds.iter_mut().for_each(Fold::begin_run);
            }
            let done = folds.iter().all(Fold::done);
            let cancelled = !done && options.cancel.is_some_and(CancelToken::is_cancelled);
            if done || cancelled {
                let rest = iter::once(batch).chain(batches.map(|(_, rest)| rest));
                stop_all(&mut folds, &rest, cancelled);
                break;
            }

            let scanned: Vec<Scanned> = batch
                .par_iter()
                .with_min_len(MIN_FILES_PER_SCANNER)
                .map_init(
                    || {
                        (
                            Scanner::new(self, sets, options),
                            Vec::with_capacity(sets.len()),
                        )
                    },
                    |(scanner, wanted), &at| {
                        let at = at as usize;
                        wanted.clear();
                        wanted.extend(folds.iter().map(|fold| fold.wanted(at)));
                        scanner.scan(at, wanted)
                    },
                )
                .collect();

            for (&at, outcome) in batch.iter().zip(scanned) {
                fold_file(&mut folds, at as usize, outcome);
            }
        }

        folds.into_iter().map(Fold::finish).collect()
    }

    fn plan_grep(
        &self,
        options: &GrepOptions<'_>,
        narrowed: &[Result<Narrowed, Narrowing>],
        run_len: usize,
    ) -> (Vec<Vec<u32>>, Tally) {
        let planned: Vec<(Vec<u32>, Tally)> = (0..self.len())
            .into_par_iter()
            .step_by(run_len)
            .map(|start| {
                let positions = start..self.len().min(start + run_len);
                self.plan_chunk(positions, options, narrowed)
            })
            .collect();

        let mut tally = Tally::default();
        let runs = planned
            .into_iter()
            .map(|(run, part)| {
                tally.add(&part);
                run
            })
            .collect();

        (runs, tally)
    }

    fn plan_chunk(
        &self,
        positions: Range<usize>,
        options: &GrepOptions<'_>,
        narrowed: &[Result<Narrowed, Narrowing>],
    ) -> (Vec<u32>, Tally) {
        let mut paths = self.paths();
        let mut planner = Planner {
            index: self,
            options,
            narrowed,
            excluded_dir: None,
            candidates: Vec::new(),
            tally: Tally::default(),
        };

        if let Some(exclude) = options.exclude
            && !positions.is_empty()
        {
            planner.excluded_dir =
                excluded_ancestor(paths.get(positions.start), exclude).map(str::to_owned);
        }
        for at in positions {
            planner.plan(at, paths.get(at));
        }

        (planner.candidates, planner.tally)
    }
}

struct Planner<'a, 'o> {
    index: &'a Index,
    options: &'a GrepOptions<'o>,
    narrowed: &'a [Result<Narrowed, Narrowing>],
    // constraint: index order is depth-first — once an entry is not beneath this directory, no later one is
    excluded_dir: Option<String>,
    candidates: Vec<u32>,
    tally: Tally,
}

impl Planner<'_, '_> {
    fn plan(&mut self, at: usize, path: &str) {
        let kind = self.index.kind_at(at);
        let beneath = self.beneath_excluded(path);

        match kind {
            EntryKind::Dir if !beneath && self.excludes(path) => {
                self.excluded_dir = Some(path.to_owned());
            }
            EntryKind::File if self.selects(path) => {
                if beneath || self.excludes(path) {
                    self.tally.excluded += 1;
                } else {
                    self.admit(at, path);
                }
            }
            EntryKind::Symlink if self.selects(path) => self.tally.symlinks += 1,
            _ => {}
        }
    }

    fn beneath_excluded(&mut self, path: &str) -> bool {
        let beneath = self
            .excluded_dir
            .as_deref()
            .is_some_and(|dir| is_below(path, dir));
        if !beneath {
            self.excluded_dir = None;
        }

        beneath
    }

    fn selects(&self, path: &str) -> bool {
        self.options
            .filter
            .is_none_or(|filter| filter.matches(path))
    }

    fn excludes(&self, path: &str) -> bool {
        self.options
            .exclude
            .is_some_and(|exclude| exclude.matches(path))
    }

    fn admit(&mut self, at: usize, path: &str) {
        self.tally.candidates += 1;

        let inspection = self.index.inspection();
        if self.index.binary_extensions().matches(path) {
            self.tally.binary += 1;
        } else if self.options.max_file_bytes.is_some_and(|max| {
            inspection
                .known_size(at)
                .is_some_and(|size| size > max.get())
        }) {
            self.tally.oversized += 1;
        } else if inspection.known_binary(at) == Some(true) {
            self.tally.binary += 1;
        } else if self
            .narrowed
            .iter()
            .all(|narrowed| narrowed.as_ref().is_ok_and(|narrowed| !narrowed.admits(at)))
        {
            self.tally.ruled_out += 1;
        } else {
            self.candidates.push(node_sized(at));
        }
    }
}

struct Fold<'a> {
    narrowed: Result<Narrowed, Narrowing>,
    limit: usize,
    context: u64,
    files: Vec<MatchedFile<'a>>,
    lines: usize,
    truncated: bool,
    total: Option<Total>,
    cancelled: bool,
    tally: Tally,
    failures: Vec<Failure>,
    /// The candidates of the current run this set's narrowing admits and its search took, which place its own batches.
    seen: usize,
}

impl<'a> Fold<'a> {
    fn new(options: &GrepOptions<'_>, tally: Tally, narrowed: Result<Narrowed, Narrowing>) -> Self {
        Self {
            narrowed,
            limit: options.limit.map_or(usize::MAX, NonZeroUsize::get),
            context: options.context as u64,
            files: Vec::new(),
            lines: 0,
            truncated: false,
            total: options.count_all.then_some(Total::default()),
            cancelled: false,
            tally,
            failures: Vec::new(),
            seen: 0,
        }
    }

    const fn budget(&self) -> usize {
        self.limit - self.lines
    }

    const fn proven(&self) -> bool {
        self.truncated && self.total.is_none()
    }

    fn rules_out(&self, at: usize) -> bool {
        self.narrowed
            .as_ref()
            .is_ok_and(|narrowed| !narrowed.admits(at))
    }

    /// Starts a run of the plan, where a search of this set alone starts a batch.
    const fn begin_run(&mut self) {
        self.seen = 0;
    }

    /// Whether a search of this set alone has stopped, or stops at its next candidate: its cut is proven and its own
    /// batch, of the candidates its narrowing admits, has ended.
    const fn done(&self) -> bool {
        self.proven() && self.seen.is_multiple_of(BATCH)
    }

    /// The room this set has for the file at `at`, or `None` where the set does not search it: it is done, or its
    /// narrowing rules the file out.
    fn wanted(&self, at: usize) -> Option<usize> {
        (!self.done() && !self.rules_out(at)).then(|| self.budget())
    }

    /// Leaves the batches past the search's end unsearched, and takes a cancellation only where it turned away a file
    /// this set would have searched.
    fn stop<'b>(&mut self, rest: impl Iterator<Item = &'b [u32]>, cancelled: bool) {
        let left: usize = rest.map(|positions| self.leave_unsearched(positions)).sum();
        self.cancelled |= cancelled && !self.proven() && left > 0;
    }

    fn leave_unsearched(&mut self, positions: &[u32]) -> usize {
        let ruled_out = positions
            .iter()
            .filter(|&&at| self.rules_out(at as usize))
            .count();
        let unsearched = positions.len() - ruled_out;
        self.tally.ruled_out += ruled_out;
        self.tally.unsearched += unsearched;
        unsearched
    }

    /// Folds what the scan of the file at `at` found for the set at `set`. A failure is handed on to the next set as a
    /// copy of itself.
    fn take(&mut self, at: usize, outcome: &mut Scanned, set: usize) {
        if self.rules_out(at) {
            self.tally.ruled_out += 1;
            return;
        }
        if self.done() {
            self.tally.unsearched += 1;
            return;
        }
        self.seen += 1;
        match outcome {
            Scanned::Searched(found) => match found.get_mut(set).and_then(Option::take) {
                Some(Ok(found)) if !self.proven() => self.take_found(at, found),
                Some(Err(error)) => self.failures.push(Failure {
                    position: at,
                    error,
                }),
                _ => self.tally.unsearched += 1,
            },
            Scanned::Binary => self.tally.binary += 1,
            Scanned::Oversized => self.tally.oversized += 1,
            Scanned::Failed(error) => {
                let copy = copied(error);
                self.failures.push(Failure {
                    position: at,
                    error: std::mem::replace(error, copy),
                });
            }
            Scanned::Unsearched => {
                self.cancelled = true;
                self.tally.unsearched += 1;
            }
        }
    }

    /// Folds a file the set searched. One whose every match lies past the limit, with no count asked, is left
    /// unsearched: the answer neither shows nor counts what it holds.
    fn take_found(&mut self, at: usize, mut found: Found) {
        if let Some(total) = &mut self.total {
            let matched = found.kept + found.past;
            total.lines += matched;
            total.files += usize::from(matched > 0);
        }

        let room = self.budget();
        if found.kept > room {
            truncate_to_matches(&mut found.lines, room, self.context);
            found.kept = room;
            self.truncated = true;
        } else if found.past > 0 {
            self.truncated = true;
        }

        self.lines += found.kept;
        if found.kept == 0 && self.proven() {
            self.tally.unsearched += 1;
            return;
        }
        self.tally.searched += 1;
        if !found.lines.is_empty() {
            self.files.push(MatchedFile {
                position: at,
                lines: found.lines,
                index: PhantomData,
            });
        }
    }

    fn finish(self) -> Matches<'a> {
        let narrowing = self.narrowed.err().unwrap_or(Narrowing::Narrowed);
        Matches {
            files: self.files,
            lines: self.lines,
            truncated: self.truncated,
            total: self.total,
            cancelled: self.cancelled,
            tally: self.tally,
            failures: self.failures,
            narrowing,
        }
    }
}

fn stop_all<'b>(
    folds: &mut [Fold<'_>],
    rest: &(impl Iterator<Item = &'b [u32]> + Clone),
    cancelled: bool,
) {
    for fold in folds {
        fold.stop(rest.clone(), cancelled);
    }
}

fn fold_file(folds: &mut [Fold<'_>], at: usize, mut outcome: Scanned) {
    for (set, fold) in folds.iter_mut().enumerate() {
        fold.take(at, &mut outcome, set);
    }
}

fn copied(error: &io::Error) -> io::Error {
    error.raw_os_error().map_or_else(
        || io::Error::new(error.kind(), error.to_string()),
        io::Error::from_raw_os_error,
    )
}

fn truncate_to_matches(lines: &mut Vec<Line>, kept: usize, context: u64) {
    let mut seen = 0;
    let Some(last) = lines.iter().position(|line| {
        seen += usize::from(line.kind == LineKind::Match);
        line.kind == LineKind::Match && seen == kept
    }) else {
        lines.clear();
        return;
    };

    let reach = lines[last].number.saturating_add(context);
    let end = lines[last + 1..]
        .iter()
        .position(|line| line.kind == LineKind::Match || line.number > reach)
        .map_or(lines.len(), |offset| last + 1 + offset);
    lines.truncate(end);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::BuildOptions;

    #[test]
    fn a_run_starting_inside_an_excluded_directory_excludes_from_its_first_entry() {
        // constraint: a planning run starts inside a directory only past PLAN_CHUNK_LEN entries, a tree too large to
        // build here, so the run is planned directly
        let dir = tempfile::tempdir().expect("create temp dir");
        for path in ["vendor/a.rs", "vendor/b.rs", "z.rs"] {
            let full = dir.path().join(path);
            std::fs::create_dir_all(full.parent().expect("a parent")).expect("create directory");
            std::fs::write(full, "x").expect("write file");
        }
        let index = Index::build(dir.path(), &BuildOptions::default())
            .expect("build")
            .index;
        let exclude = Filter::new(["vendor"]).expect("compile");
        let options = GrepOptions::default().exclude(&exclude);

        let (candidates, tally) = index.plan_chunk(2..4, &options, &[Err(Narrowing::NoIndex)]);

        assert_eq!(
            index.paths().get(2),
            "vendor/b.rs",
            "the run starts inside vendor"
        );
        assert_eq!(candidates, [3]);
        assert_eq!(tally.excluded, 1);
    }

    #[test]
    fn a_file_scanned_after_the_limit_proved_the_cut_still_reports_what_it_was() {
        let mut fold = Fold::new(
            &GrepOptions::default().limit(1),
            Tally::default(),
            Err(Narrowing::NoIndex),
        );
        fold.lines = 1;
        fold.truncated = true;
        fold.seen = 1;
        let found = Found {
            lines: Vec::new(),
            kept: 1,
            past: 0,
        };

        fold.take(0, &mut Scanned::Searched(vec![Some(Ok(found))]), 0);
        fold.take(1, &mut Scanned::Binary, 0);
        fold.take(
            2,
            &mut Scanned::Failed(io::ErrorKind::PermissionDenied.into()),
            0,
        );
        fold.take(3, &mut Scanned::Unsearched, 0);

        assert_eq!(
            fold.tally.unsearched, 2,
            "the searched file's lines are not in the answer, and the cancelled one was never read"
        );
        assert_eq!(fold.tally.searched, 0);
        assert_eq!(fold.tally.binary, 1);
        assert_eq!(
            fold.failures.len(),
            1,
            "a file that would not read is reported"
        );
        assert!(fold.cancelled, "the cancellation turned a file away");
    }

    #[test]
    fn each_run_starts_a_batch_of_its_own() {
        let dir = tempfile::tempdir().expect("create temp dir");
        for at in 0..254 {
            std::fs::write(dir.path().join(format!("a{at:03}.txt")), "hay\n").expect("write file");
        }
        for (name, content) in [
            ("b0.txt", "needle\n"),
            ("b1.txt", "needle\n"),
            ("b2.txt", "\0needle\n"),
        ] {
            std::fs::write(dir.path().join(name), content).expect("write file");
        }
        let index = Index::build(dir.path(), &BuildOptions::default())
            .expect("build")
            .index;
        let sets = [Patterns::new(["needle"], crate::Case::Sensitive).expect("compile")];
        let run_len = (0..index.len())
            .find(|&at| index.paths().get(at) == "b0.txt")
            .expect("b0.txt is indexed");

        let found = index.grep_on_current_threads(&sets, &GrepOptions::default().limit(1), run_len);

        assert!(found[0].truncated(), "the second file proved the cut");
        assert_eq!(
            found[0].binary(),
            1,
            "the cut is proven by the second file of a run, so the third is still in that run's first batch"
        );
    }
}
