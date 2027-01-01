use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Component, Path};
use std::sync::Arc;
use std::{fmt, io, iter};

use foldhash::fast::FixedState;
use kartta_fs::{
    BuildError, BuildOptions, BuildOutcome, CancelToken, Content, ContentVisitor, Entry, EntryKind,
    Index, PathFault, RefreshOutcome, Stopped,
};
#[cfg(feature = "watch")]
use kartta_fs::{WatchError, Watcher};
use kartta_graph::{Change, ChangeQuery, Definition, Graph, Region, Resolution};
use kartta_lang::{DocComments, Language, Symbol};

use crate::extracting::{Extracting, FileCounts, claimant};
use crate::following::{Following, Refreshing, Walked};
use crate::resolving::{Graphs, Resolving};
use crate::source::{FileLines, Source, SourceOptions};
use crate::stats::{EngineMemory, EngineStats, LanguageFiles};

const ENTRIES_PER_PART: usize = 30;
const FEWEST_PARTS: usize = 50;

/// A reader of the files an engine's walks read, beside the engine's languages.
///
/// The walk that builds the engine hands it every file a language claims and every other file it
/// [wants](FileReader::wants), from the read that extracts the file, and each refresh hands it the files it reads
/// again. [`kartta_fs::Index::content_position`] tells which file an id it kept names, and answers `None` for one a
/// refresh read again or dropped. A reader serves one engine, since the ids of two indexes can be equal.
pub trait FileReader: Send + Sync + fmt::Debug {
    /// Whether the walk reads the file at `path`, which no language claims, for this reader.
    fn wants(&self, path: &str) -> bool;

    /// Takes a file, with the language that claims it, if one does, and the definitions extracted from it. The walk's
    /// threads call it side by side.
    fn read(&self, content: &Content<'_>, language: Option<&dyn Language>, definitions: &[Symbol]);

    /// Called at the end of a build and of each refresh, when the index of `engine` holds every file the reader was
    /// handed that is still there, and its graphs what the languages made of them.
    fn settle(&self, engine: &Engine);
}

/// What an engine is built with beside its languages: the options of its index, and a reader of the files its walks
/// read. A `&BuildOptions` converts into one with no reader.
#[derive(Debug, Clone)]
pub struct EngineOptions<'o> {
    /// How the engine's index is built.
    pub index: &'o BuildOptions,
    /// The reader, which the engine keeps for its refreshes.
    pub reader: Option<Arc<dyn FileReader>>,
}

impl<'o> From<&'o BuildOptions> for EngineOptions<'o> {
    fn from(index: &'o BuildOptions) -> Self {
        Self {
            index,
            reader: None,
        }
    }
}

/// A tree's file index and the code graph of its languages, built from one walk that reads each source file once.
///
/// [`Engine::build`] walks the tree with [`kartta_fs`], and every file a language [claims](Language::claims) is read
/// during that walk and extracted on the walk's threads. Once the walk is done, each extraction is resolved against
/// the index and goes into the graph of its language's [family](Language::family), so files of languages that call
/// each other share one graph.
#[derive(Debug)]
pub struct Engine {
    index: Index,
    languages: Vec<Box<dyn Language>>,
    reader: Option<Arc<dyn FileReader>>,
    file_counts: Vec<FileCounts>,
    families: Vec<Family>,
    family_of: Vec<usize>,
    following: Option<Following>,
}

#[derive(Debug)]
pub(crate) struct Family {
    pub(crate) name: String,
    pub(crate) graph: Graph,
}

/// What one [`Engine::build`] produced: the engine, and the failures the build collected.
#[derive(Debug)]
#[non_exhaustive]
pub struct EngineOutcome {
    /// The engine the build produced. Check [`EngineOutcome::errors`] before keeping it alone: a graph built from an
    /// incomplete walk looks exactly like one built from a complete walk.
    pub engine: Engine,
    /// The failures the build collected rather than returned, as [`kartta_fs::BuildOutcome::errors`] reports them,
    /// each costing only what it names. A source file listed as [`BuildError::Read`] is indexed, and no graph holds it.
    pub errors: Vec<BuildError>,
}

/// What one [`Engine::refresh`] or [`Engine::refresh_paths`] did: what the index's refresh walked and found, and what
/// the graphs took in, dropped and resolved again.
#[derive(Debug, Default)]
pub struct EngineRefresh {
    /// What the index's refresh reports: the parts it walked, the regular files it added and removed, and the ids it
    /// retired.
    pub index: RefreshOutcome,
    pub(crate) errors: Vec<BuildError>,
    /// The files the walk read, new or changed, whose extraction went into a graph.
    pub extracted: usize,
    /// The files the walk carried over unchanged that were read and resolved again, because a question their
    /// resolution asked of the tree has another answer now, or their family
    /// [reconfigured](EngineRefresh::reconfigured).
    pub resolved_again: usize,
    /// The files the graphs held and hold no more: gone, hidden by the ignore rules, no longer read as text, or not
    /// read again where a change reached them.
    pub dropped: usize,
    /// Whether the refresh wrote to the [content cache](BuildOptions::content_cache), so the cache works.
    pub cache_written: bool,
    /// The [families](Language::family) whose resolver read another configuration than it read before, a `go.mod` or
    /// a `tsconfig.json`, and does not [resolve as](kartta_lang::Resolver::resolves_as) it resolved before, so that
    /// every file of theirs was resolved again, in the order of [`Engine::graphs`].
    pub reconfigured: Vec<String>,
    /// The paths an [`Engine::refresh_paths`] was named, the parts they came to and the limit those passed, when it
    /// refreshed the whole tree in their place; `None` from [`Engine::refresh`] and from a call that walked the parts
    /// of its paths.
    pub widened: Option<Widened>,
}

/// How an [`Engine::refresh_paths`] came to refresh the whole tree: the paths it was named came to more parts than it
/// walks apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Widened {
    /// The paths the call was named.
    pub named: usize,
    /// The parts those paths came to, as [`kartta_fs::Index::parts_of`] answers them, more than `limit`.
    pub parts: usize,
    /// The most parts the call would have walked apart, [`Engine::refresh_paths_limit`] when it began.
    pub limit: usize,
}

/// What one [`Engine::analyze_change`] answers: what the change reaches across the families, and why no graph holds
/// each region it counts in [`Change::unheld_regions`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct EngineChange<'e> {
    /// What the change reaches, the families' answers [merged](Change::merge).
    pub change: Change<'e>,
    /// The regions whose path the index does not hold.
    pub missing_regions: usize,
    /// The regions whose path the index holds as a symlink, which no graph holds whatever it points at.
    pub symlink_regions: usize,
    /// The regions whose path the index holds as a directory, which no graph holds: a graph holds files.
    pub directory_regions: usize,
    /// The regions whose path the index holds as a socket, a fifo or a device node, which no graph holds: a graph
    /// holds regular files.
    pub special_regions: usize,
    /// The regions of held files that no language claims or declines.
    pub unclaimed_regions: usize,
    /// The regions of held files that a language leaves out of its graph, counted per language and reason in the order
    /// the regions first name them. The rest of `change`'s unheld regions are of held files the graph that claims them
    /// holds no record of.
    pub declined: Vec<DeclinedRegions<'e>>,
}

/// The regions of held files that one language leaves out of its graph for one reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DeclinedRegions<'e> {
    /// The first language that [declines](Language::declines) their files.
    pub language: &'e str,
    /// The reason it states.
    pub reason: &'e str,
    /// How many regions name such a file.
    pub regions: usize,
}

/// A symlink the index holds, and where it points.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Symlink<'e> {
    /// Where the link points, as the link stores it: relative to the link's directory unless absolute, and possibly
    /// outside the tree. `None` when the walk could not read it or it is not valid UTF-8.
    pub target: Option<&'e str>,
    /// The entry the index holds where the target points, `None` when the target leaves the index root, names nothing
    /// the index holds, or passes through a symlink on its way, which the index holds nothing below.
    pub resolved: Option<Entry<'e>>,
}

impl EngineRefresh {
    /// The failures the refresh collected rather than returned: those of the index's walk, then the files a graph
    /// could not read again, each listed as [`BuildError::Read`] and held by no graph.
    pub fn errors(&self) -> impl Iterator<Item = &BuildError> {
        self.index.errors.iter().chain(&self.errors)
    }
}

/// The [label](BuildError::label) of [`BuildError::Cache`].
const CACHE: &str = "cache";

/// Takes `failed`, a refresh's failures, into `stored`, so `stored` lists what the tree fails now, each once.
///
/// `failed` is what the caller keeps of the [`EngineRefresh::errors`] of `refresh`; `stored` holds those kept from the
/// build and the refreshes before it. `at` answers a failure's [label](BuildError::label), its root-relative path, when
/// it names one in the tree, and its message.
///
/// A stored failure under a part walked again, or at a path the refresh failed at, gives way to the refresh's. A
/// failure of the content cache, wherever the cache is, stays until a refresh [writes to
/// it](EngineRefresh::cache_written), fails at it again, or walks the whole tree: a refresh of some parts that writes
/// nothing to the cache does not show that it works. Any other failure that names no path in the tree
/// stays until a refresh of the whole tree, or until the refresh fails with the same message.
pub fn replace_failures<T>(
    stored: &mut Vec<T>,
    refresh: &EngineRefresh,
    failed: Vec<T>,
    at: impl Fn(&T) -> (&'static str, Option<Cow<'_, str>>, &str),
) {
    let walked: HashSet<&str, FixedState> =
        refresh.index.walked.iter().map(String::as_str).collect();
    let mut cache_settled = refresh.cache_written || walked.contains("");
    let mut failed_paths: HashSet<Cow<'_, str>, FixedState> = HashSet::default();
    let mut failed_pathless: HashSet<&str, FixedState> = HashSet::default();
    for failure in &failed {
        match at(failure) {
            (CACHE, ..) => cache_settled = true,
            (_, Some(path), _) => _ = failed_paths.insert(path),
            (_, None, message) => _ = failed_pathless.insert(message),
        }
    }
    stored.retain(|failure| match at(failure) {
        (CACHE, ..) => !cache_settled,
        (_, Some(path), _) => {
            !failed_paths.contains(&*path) && !ancestors(&path).any(|part| walked.contains(part))
        }
        (_, None, message) => !walked.contains("") && !failed_pathless.contains(message),
    });
    stored.extend(failed);
}

/// The root-relative path `path`, and every directory above it up to the root, the empty path.
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    iter::once("")
        .chain(path.match_indices('/').filter_map(|(at, _)| path.get(..at)))
        .chain(iter::once(path))
}

impl Engine {
    /// Walks `root`, indexes it as [`kartta_fs::Index::build_with`] does under `options`, and builds the graph of each
    /// language family from the files `languages` claim, stopping when `cancel` is cancelled.
    ///
    /// A file goes to the first of `languages` that claims it, and each family's graph resolves calls under the
    /// [conventions](Language::conventions) of the first of its languages. A claimed file goes into a graph only when
    /// the walk reads it for a [`kartta_fs::ContentVisitor`]: a regular file the index holds and that is text by
    /// the rule [`kartta_fs::Index::is_binary`] applies. The walk reads each such file once and extracts it there; a
    /// file a [resolver](Language::resolver) asks the [`Repository`](kartta_lang::Repository) for, such as a
    /// `go.mod`, is read when the resolver asks.
    ///
    /// With [`BuildOptions::content_cache`], an extraction is taken from the cache when an earlier build of the same
    /// bytes by the same [fingerprint](Language::fingerprint) put it there, and is put there otherwise. The cache keeps
    /// a language's extractions under the namespace whose kind is `graph/` followed by the language's
    /// [name](Language::name), and whose fingerprint is the language's, followed by [`kartta_lang::FINGERPRINT`], which
    /// covers the form they are kept in. A build sees the cache as it was when the build opened it, and publishes what
    /// it extracted once its walk is done, so builds that run at once over a cache that lacks a file each extract that
    /// file.
    ///
    /// Until the walk is done, the build holds each extraction in that form. The extractions are then resolved on the
    /// index's [threads](kartta_fs::Index::on_threads) in batches, each batch inserted in path order before the next is
    /// resolved, so only one batch is held resolved at a time. Each family's files resolve through one
    /// [resolver](Language::resolver), which the first of its languages builds once, and only when one of them claimed
    /// a file the build read, so a family with nothing to resolve reads no configuration.
    ///
    /// On Linux with glibc, the index build and this build both end with the trim [`kartta_fs::Index::build`]
    /// describes: the index build once its walk is done, and this build once the graphs hold every extraction, since
    /// resolving frees each extraction and its decode.
    ///
    /// # Errors
    ///
    /// As [`kartta_fs::Index::build_with`], and [`BuildError::Stopped`] when `cancel` stopped the build before it
    /// resolved every extraction, which hands back the index and drops the graphs: a cancel past the walk leaves an
    /// index of the whole tree. Every deeper failure is collected into [`EngineOutcome::errors`]. An extraction the
    /// cache holds in a form this build cannot read is extracted again from a second read of the file, and that read
    /// failing is collected as [`BuildError::Read`].
    pub fn build<'o>(
        root: impl AsRef<Path>,
        options: impl Into<EngineOptions<'o>>,
        languages: Vec<Box<dyn Language>>,
        cancel: Option<&CancelToken>,
    ) -> Result<EngineOutcome, BuildError> {
        let root = root.as_ref();
        let options = options.into();
        let index = options.index;
        let (outcome, ()) = Self::build_from_walk(options, languages, cancel, |visitor| {
            Ok((Index::build_with(root, index, Some(visitor), cancel)?, ()))
        })?;
        Ok(outcome)
    }

    /// Checks that [`Engine::build_watched`] would take `options`, which it does itself before it watches or walks, so
    /// that a caller holding an engine can refuse a wrong call before it lets that engine go.
    ///
    /// # Errors
    ///
    /// [`BuildError::WatchWithoutStamps`] when `options` keeps no [stamps](BuildOptions::stamps): each change the
    /// watcher reports is taken in by a refresh, which [`Engine::refresh`] refuses without them.
    #[cfg(feature = "watch")]
    pub const fn check_watched(options: &BuildOptions) -> Result<(), BuildError> {
        if options.stamps {
            Ok(())
        } else {
            Err(BuildError::WatchWithoutStamps)
        }
    }

    /// Starts a [`Watcher`] on `root`, then builds as [`Engine::build`] does, walking the tree as
    /// [`kartta_fs::Index::build_watched`] does, so the watcher holds every change made while the build walked, which
    /// [`Watcher::drain`] then hands over for [`Engine::refresh_paths_watched`].
    ///
    /// # Errors
    ///
    /// As [`Engine::build`], and the refusal of [`Engine::check_watched`] before anything is watched or walked. The
    /// watcher's own failures are the second value, as [`kartta_fs::Index::build_watched`] says.
    #[cfg(feature = "watch")]
    pub fn build_watched<'o>(
        root: impl AsRef<Path>,
        options: impl Into<EngineOptions<'o>>,
        languages: Vec<Box<dyn Language>>,
        cancel: Option<&CancelToken>,
    ) -> Result<(EngineOutcome, Result<Watcher, WatchError>), BuildError> {
        let options = options.into();
        let index = options.index;
        Self::check_watched(index)?;
        let root = root.as_ref();
        Self::build_from_walk(options, languages, cancel, |visitor| {
            Index::build_watched(root, index, Some(visitor), cancel)
        })
    }

    fn build_from_walk<T>(
        options: EngineOptions<'_>,
        languages: Vec<Box<dyn Language>>,
        cancel: Option<&CancelToken>,
        walk: impl FnOnce(&dyn ContentVisitor) -> Result<(BuildOutcome, T), BuildError>,
    ) -> Result<(EngineOutcome, T), BuildError> {
        let EngineOptions {
            index: options,
            reader,
        } = options;
        let extracting = Extracting::new(&languages, reader.as_deref());
        let (
            BuildOutcome {
                index, mut errors, ..
            },
            walked,
        ) = walk(&extracting)?;
        let (extracted, mut file_counts) = extracting.into_extracted();

        let (families, family_of) = families(&languages);
        let resolving = Resolving {
            index: &index,
            languages: &languages,
            family_of: &family_of,
            cancel,
            recording: options.stamps,
        };
        let Graphs {
            families,
            inserted,
            resolvers,
        } = resolving.graphs(families, extracted);
        errors.extend(inserted.errors);
        if inserted.cancelled {
            release_freed_memory();
            return Err(BuildError::Stopped(Box::new(Stopped {
                index,
                errors,
                unvisited: 0,
            })));
        }
        for (counts, held) in file_counts.iter_mut().zip(inserted.held) {
            counts.held = held;
        }
        let following = options
            .stamps
            .then(|| Following::new(inserted.followed, resolvers));

        let engine = Self {
            index,
            languages,
            reader,
            file_counts,
            families,
            family_of,
            following,
        };
        if let Some(reader) = &engine.reader {
            reader.settle(&engine);
        }
        release_freed_memory();
        Ok((EngineOutcome { engine, errors }, walked))
    }

    /// Walks the tree again as [`kartta_fs::Index::refresh`] does and brings every family's graph up to it, in place,
    /// so each answers as a build of the tree would now, stopping the walk when `cancel` is cancelled.
    ///
    /// A refresh needs [`BuildOptions::stamps`] at the build: for each file its graphs hold, the engine kept the
    /// questions its family's [resolver](Language::resolver) asked of the tree while it resolved that file: a file read
    /// again is extracted again, through the content cache when it holds the new bytes, a file gone or no longer read
    /// as text leaves its graph, and a file whose questions the refresh answers differently, such as an include that
    /// now finds a file or a Go package that gained one, is read again and resolved again. With stamps the engine keeps
    /// each family's resolver, and builds it again only for a refresh that reaches what it asked of the tree as it was
    /// built, such as a `.sqconfig` it read that a write reached since, which it tells by a stat of each file it read
    /// inside the walked parts. A family that kept no resolver, because no file of it was there at the build, builds
    /// one when a refresh hands it a file to resolve. When the configuration a kept resolver read changed and the
    /// resolver built again does not [resolve as](kartta_lang::Resolver::resolves_as) the kept one, every file of its
    /// family is read and resolved again. [`EngineRefresh`] counts each. A kept resolver holds what its language
    /// derived from the configuration, 1.3 MiB for every family together on a tree of 2.9 million entries. With stamps
    /// the engine also keeps the tables a refresh's resolvers built to find files, by name and by a path in another
    /// case, eight bytes for each regular file of each table a resolver asked for, and the next refresh moves them with
    /// the entries it kept rather than building them again from every entry.
    ///
    /// The engine attributes a question to the file whose resolution asked it on the asking thread, so a
    /// [`Resolver`](kartta_lang::Resolver) that asks from another thread, or answers one file from what it asked for
    /// another, leaves a change to that answer unseen.
    ///
    /// # Errors
    ///
    /// [`BuildError::RefreshWithoutStamps`] for an engine built without [`BuildOptions::stamps`], before anything is
    /// walked. Otherwise as [`kartta_fs::Index::refresh`]: a returned error, a cancelled refresh included, leaves the
    /// engine answering as it did. Once the index is replaced, the graphs are brought up to it whatever `cancel` says.
    pub fn refresh(&mut self, cancel: Option<&CancelToken>) -> Result<EngineRefresh, BuildError> {
        let (refresh, ()) = self
            .refresh_from_walk(|index, visitor| Ok((index.refresh(Some(visitor), cancel)?, ())))?;
        Ok(refresh)
    }

    /// Starts a [`Watcher`] on the tree, then refreshes as [`Engine::refresh`] does, walking the tree as
    /// [`kartta_fs::Index::refresh_watched`] does, so the watcher holds every change made while the refresh walked.
    ///
    /// # Errors
    ///
    /// As [`Engine::refresh`]. The watcher's own failures are the second value, as
    /// [`kartta_fs::Index::build_watched`] says.
    #[cfg(feature = "watch")]
    pub fn refresh_watched(
        &mut self,
        cancel: Option<&CancelToken>,
    ) -> Result<(EngineRefresh, Result<Watcher, WatchError>), BuildError> {
        self.refresh_from_walk(|index, visitor| index.refresh_watched(Some(visitor), cancel))
    }

    /// Walks again only the parts of the tree at `paths`, as [`kartta_fs::Index::refresh_paths`] does, and brings
    /// every family's graph up to them as [`Engine::refresh`] does, stopping the walk when `cancel` is cancelled.
    ///
    /// The paths are what changed, as a [`kartta_fs::Watcher`] or a version control tool names them, and a change no
    /// path names is not seen. The named files are read and extracted on the index's threads, as a whole refresh's
    /// are, except that a call with one file among its parts reads it on the calling thread. The parts' stats, and
    /// then, while ignore rules apply, the rules of the directories above them, are each asked in turn on the calling
    /// thread until one answers as slowly as a network mount does, and the rest side by side on threads of the call's
    /// own, so a call whose paths come to more parts than [`Engine::refresh_paths_limit`] is [`Engine::refresh`], and
    /// [`EngineRefresh::widened`] says so. The
    /// parts are those [`kartta_fs::Index::parts_of`] answers: the paths inside a directory the index does not hold,
    /// such as an ignored `target/`, are one part, and a path the index skips is none. A call named more paths than the
    /// limit works their parts out first, at the cost [`kartta_fs::Index::parts_of`] states, whether it then walks them
    /// or the whole tree.
    ///
    /// # Errors
    ///
    /// As [`kartta_fs::Index::refresh_paths`], and as [`Engine::refresh`]: an engine built without
    /// [`BuildOptions::stamps`] refuses a path by its spelling as the index does, then refuses the refresh.
    pub fn refresh_paths<'p>(
        &mut self,
        paths: impl IntoIterator<Item = &'p str>,
        cancel: Option<&CancelToken>,
    ) -> Result<EngineRefresh, BuildError> {
        let (refresh, ()) = self.refresh_parts(paths, |index, parts, visitor| {
            Ok((index.refresh_paths(parts, Some(visitor), cancel)?, ()))
        })?;
        Ok(refresh)
    }

    /// Walks again the parts of the tree at `paths` as [`Engine::refresh_paths`] does, under `watcher`, as
    /// [`kartta_fs::Index::refresh_paths_watched`] walks them, so a change made in a directory the refresh took in
    /// reaches `watcher` too, a refresh of the whole tree past [`Engine::refresh_paths_limit`] included.
    ///
    /// # Errors
    ///
    /// As [`Engine::refresh_paths`]. The second value says whether `watcher` still covers the tree, as
    /// [`kartta_fs::Index::refresh_paths_watched`] says.
    #[cfg(feature = "watch")]
    pub fn refresh_paths_watched<'p>(
        &mut self,
        paths: impl IntoIterator<Item = &'p str>,
        watcher: &mut Watcher,
        cancel: Option<&CancelToken>,
    ) -> Result<(EngineRefresh, Result<(), WatchError>), BuildError> {
        self.refresh_parts(paths, |index, parts, visitor| {
            index.refresh_paths_watched(parts, watcher, Some(visitor), cancel)
        })
    }

    fn refresh_parts<'p, T>(
        &mut self,
        paths: impl IntoIterator<Item = &'p str>,
        walk: impl FnOnce(
            &mut Index,
            &mut dyn Iterator<Item = &str>,
            &dyn ContentVisitor,
        ) -> Result<(RefreshOutcome, T), BuildError>,
    ) -> Result<(EngineRefresh, T), BuildError> {
        let mut paths = paths.into_iter();
        if self.following.is_none() {
            // constraint: kartta_fs::Index::refresh_paths refuses a path by its fault, and a refresh that never reaches
            // it must too
            if let Some((path, fault)) = paths.find_map(|path| Some((path, PathFault::of(path)?))) {
                return Err(BuildError::Misspelled {
                    path: path.to_owned(),
                    fault,
                });
            }
            return Err(BuildError::RefreshWithoutStamps);
        }
        let limit = self.refresh_paths_limit();
        let first: Vec<&str> = paths.by_ref().take(limit + 1).collect();
        if first.len() <= limit {
            return self
                .refresh_from_walk(|index, visitor| walk(index, &mut first.into_iter(), visitor));
        }
        let mut named = 0;
        let parts = self
            .index
            .parts_of(first.into_iter().chain(paths).inspect(|_| named += 1))?;
        if parts.len() > limit {
            let (mut refresh, walked) =
                self.refresh_from_walk(|index, visitor| walk(index, &mut iter::once(""), visitor))?;
            refresh.widened = Some(Widened {
                named,
                parts: parts.len(),
                limit,
            });
            return Ok((refresh, walked));
        }
        self.refresh_from_walk(|index, visitor| {
            walk(index, &mut parts.iter().map(String::as_str), visitor)
        })
    }

    /// The most parts [`Engine::refresh_paths`] walks apart before it refreshes the whole tree in their place: one for
    /// every 30 entries the index holds, since a whole refresh costs a pass over every entry, and never fewer than 50.
    #[must_use]
    pub fn refresh_paths_limit(&self) -> usize {
        (self.index.len() / ENTRIES_PER_PART).max(FEWEST_PARTS)
    }

    fn refresh_from_walk<T>(
        &mut self,
        walk: impl FnOnce(&mut Index, &dyn ContentVisitor) -> Result<(RefreshOutcome, T), BuildError>,
    ) -> Result<(EngineRefresh, T), BuildError> {
        let Some(following) = self.following.as_mut() else {
            return Err(BuildError::RefreshWithoutStamps);
        };
        let extracting = Extracting::new(&self.languages, self.reader.as_deref());
        let written_before = written_to_cache(&self.index);
        let (outcome, walked) = walk(&mut self.index, &extracting)?;
        let (extracted, counts) = extracting.into_extracted();
        let mut refresh = following.refresh(
            Refreshing {
                index: &self.index,
                languages: &self.languages,
                family_of: &self.family_of,
                families: &mut self.families,
                file_counts: &mut self.file_counts,
            },
            Walked {
                outcome,
                extracted,
                counts,
            },
        );
        refresh.cache_written = written_to_cache(&self.index) > written_before;
        if let Some(reader) = &self.reader {
            reader.settle(self);
        }
        Ok((refresh, walked))
    }

    /// The tree's file index.
    #[must_use]
    pub const fn index(&self) -> &Index {
        &self.index
    }

    /// Each language's [name](Language::name) and the name of its family, in the order they were given to
    /// [`Engine::build`].
    pub fn languages(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.languages
            .iter()
            .zip(&self.family_of)
            .map(|(language, &family)| (language.name(), self.families[family].name.as_str()))
    }

    /// Each language family's name and graph, in the order their first languages were given to [`Engine::build`].
    pub fn graphs(&self) -> impl ExactSizeIterator<Item = (&str, &Graph)> + Clone {
        self.families
            .iter()
            .map(|family| (family.name.as_str(), &family.graph))
    }

    /// The name and graph of the family whose language claims the file at `path`, or `None` when no language does.
    ///
    /// The graph answers for the file only if the build read it; a claimed path the tree does not hold is in no graph.
    #[must_use]
    pub fn graph_of(&self, path: &str) -> Option<(&str, &Graph)> {
        let family = &self.families[self.family_claiming(path)?];
        Some((&family.name, &family.graph))
    }

    /// The name of the first language that leaves the file at `path` out of its graph, a file of its kind it does not
    /// claim, and the reason it [states](Language::declines); `None` when no language does.
    #[must_use]
    pub fn declined(&self, path: &str) -> Option<(&str, &str)> {
        self.languages
            .iter()
            .find_map(|language| Some((language.name(), language.declines(path)?)))
    }

    /// Why the language that claims the file at `path` [leaves unread](Language::leaves_unread) a file that holds
    /// `source`; `None` when the language reads that content, and when no language claims the file.
    #[must_use]
    pub fn unread(&self, path: &str, source: &[u8]) -> Option<&str> {
        self.languages[claimant(&self.languages, path)?].leaves_unread(source)
    }

    /// The symlink the index holds at `path`, with the entry its target points to; `None` when the index holds no
    /// symlink there.
    #[must_use]
    pub fn symlink(&self, path: &str) -> Option<Symlink<'_>> {
        let entry = self
            .index
            .entry(path)
            .filter(|entry| entry.kind() == EntryKind::Symlink)?;
        let target = entry.target();
        Some(Symlink {
            target,
            resolved: target.and_then(|target| self.resolved(path, target)),
        })
    }

    /// The entry `target`, the target of the symlink at `link`, points to, when the index root holds it.
    fn resolved(&self, link: &str, target: &str) -> Option<Entry<'_>> {
        let target = Path::new(target);
        let (mut names, rest): (Vec<&str>, &Path) = if target.is_absolute() {
            let root = self.index.root();
            let rest = match target.strip_prefix(root) {
                Ok(rest) => rest,
                Err(_) => target.strip_prefix(root.canonicalize().ok()?).ok()?,
            };
            (Vec::new(), rest)
        } else {
            let dir = link.rsplit_once('/').map(|(dir, _)| dir.split('/'));
            (dir.into_iter().flatten().collect(), target)
        };
        for component in rest.components() {
            match component {
                Component::CurDir => {}
                Component::Normal(name) => names.push(name.to_str()?),
                Component::ParentDir => {
                    // constraint: `..` after a symlink leaves the directory the link points to, not the one that
                    // holds it (`library/std/src/path.rs:3422-3423` at the pinned Rust), so only a held directory
                    // loses a name to it
                    let dir = names.join("/");
                    names.pop()?;
                    (self.index.entry(&dir)?.kind() == EntryKind::Dir).then_some(())?;
                }
                Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        self.index.entry(&names.join("/"))
    }

    /// What a change to the lines of `regions` reaches, across the families whose languages claim their files: each
    /// family's graph analyzes the regions of its files as [`Graph::analyze_change`] does, under `query`, and
    /// [`Change::merge`] ranks the answers together and cuts them at its limits. A region whose path the index does not
    /// hold or holds as a symlink, a directory or a special file, or whose held file no language claims, counts as
    /// unheld, and the answer says which of these it is and, for a file a language declines, the language and its
    /// reason.
    #[must_use]
    pub fn analyze_change(
        &self,
        regions: &[Region<'_>],
        query: impl Into<ChangeQuery>,
    ) -> EngineChange<'_> {
        let query = query.into();
        let mut by_family: Vec<Vec<Region<'_>>> = vec![Vec::new(); self.families.len()];
        let mut answer = EngineChange::default();
        for region in regions {
            let kind = self.index.entry(region.path).map(|entry| entry.kind());
            if kind.is_none() {
                answer.missing_regions += 1;
            } else if kind == Some(EntryKind::Symlink) {
                answer.symlink_regions += 1;
            } else if kind == Some(EntryKind::Dir) {
                answer.directory_regions += 1;
            } else if kind == Some(EntryKind::Other) {
                answer.special_regions += 1;
            } else if let Some(family) = self.family_claiming(region.path) {
                by_family[family].push(region.clone());
            } else if let Some((language, reason)) = self.declined(region.path) {
                let met = answer
                    .declined
                    .iter_mut()
                    .find(|met| met.language == language && met.reason == reason);
                match met {
                    Some(met) => met.regions += 1,
                    None => answer.declined.push(DeclinedRegions {
                        language,
                        reason,
                        regions: 1,
                    }),
                }
            } else {
                answer.unclaimed_regions += 1;
            }
        }
        answer.change = Change::merge(
            self.families
                .iter()
                .zip(&by_family)
                .filter(|(_, regions)| !regions.is_empty())
                .map(|(family, regions)| family.graph.analyze_change(regions, query)),
            query,
        );
        let declined: usize = answer
            .declined
            .iter()
            .map(|declined| declined.regions)
            .sum();
        answer.change.unheld_regions += answer.missing_regions
            + answer.symlink_regions
            + answer.directory_regions
            + answer.special_regions
            + answer.unclaimed_regions
            + declined;
        answer
    }

    /// What the build made of each language's files, and what each family's graph holds, as [`Graph::stats`] counts
    /// it. The files are counted as the build met them, so this costs only the graphs' counts.
    #[must_use]
    pub fn stats(&self) -> EngineStats<'_> {
        let languages = self
            .languages()
            .zip(&self.file_counts)
            .map(|((name, family), counts)| LanguageFiles {
                name,
                family,
                claimed: counts.claimed,
                read: counts.read,
                cached: counts.cached,
                held: counts.held,
            })
            .collect();
        EngineStats {
            languages,
            families: self
                .graphs()
                .map(|(name, graph)| (name, graph.stats()))
                .collect(),
        }
    }

    /// The bytes the engine holds, by component, summed over their structures when asked: the file index and its
    /// content index as [`Index::memory`] sums them, each family's graph as [`Graph::allocated_bytes`] does, and what
    /// an engine built with [stamps](BuildOptions::stamps) keeps to follow its tree. The cost is one pass over every
    /// file each graph holds and every list of its tables, over every file the engine follows, and over the index's
    /// symlinks, worktrees, ignored directories held for a tracked file and content index segments.
    #[must_use]
    pub fn memory(&self) -> EngineMemory<'_> {
        EngineMemory {
            index: self.index.memory(),
            families: self
                .graphs()
                .map(|(name, graph)| (name, graph.allocated_bytes()))
                .collect(),
            follow: self
                .following
                .as_ref()
                .map_or(0, Following::allocated_bytes),
        }
    }

    /// How every call site of each family's graph binds, resolved as [`Graph::resolution`] does on the index's
    /// [threads](kartta_fs::Index::on_threads), at most `limit` of each family's unbound sites listed. Each family
    /// resolves after the one before it, in the order of [`Engine::graphs`].
    #[must_use]
    pub fn resolution(&self, limit: usize) -> Vec<(&str, Resolution<'_>)> {
        self.index.on_threads(|| {
            self.graphs()
                .map(|(name, graph)| (name, graph.resolution(limit)))
                .collect()
        })
    }

    /// The text of each of `definitions`, in their order, read from its file now: from the doc comment that the file's
    /// language writes directly above the definition through the definition's last line, as much of it as `options`
    /// lets through. A file is read once for all of its definitions, and only as far as the last line one of them ends
    /// on.
    ///
    /// The graph holds the lines the build found a definition on, so a file edited since the build answers its new
    /// text at those lines, and [`Source::resized`] says that it changed. An element is the error of opening or
    /// reading the file where that failed, its message naming the file: a file deleted since the build answers
    /// [`io::ErrorKind::NotFound`].
    #[must_use]
    pub fn sources(
        &self,
        definitions: &[Definition<'_>],
        options: SourceOptions,
    ) -> Vec<io::Result<Source>> {
        let mut order: Vec<usize> = (0..definitions.len()).collect();
        order.sort_by_key(|&at| definitions[at].file);
        let mut sources: Vec<Option<io::Result<Source>>> =
            iter::repeat_with(|| None).take(definitions.len()).collect();
        for run in order.chunk_by(|&left, &right| definitions[left].file == definitions[right].file)
        {
            let path = definitions[run[0]].file;
            let through = run
                .iter()
                .map(|&at| options.last_line_answered(&definitions[at]))
                .max();
            let file = self.file_lines(path, through.unwrap_or(0));
            let reading = file
                .as_ref()
                .map(|file| file.reading(self.doc_comments(path), options));
            for &at in run {
                sources[at] = Some(match &reading {
                    Ok(reading) => Ok(reading.source(&definitions[at])),
                    Err(error) => Err(io::Error::new(error.kind(), format!("{path}: {error}"))),
                });
            }
        }
        sources.into_iter().flatten().collect()
    }

    fn file_lines(&self, path: &str, through: u32) -> io::Result<FileLines> {
        FileLines::read(
            &self.index.root().join(path),
            |now| self.index.changed_since_read(path, now),
            through,
        )
    }

    /// How the language that claims `path` writes documentation, [`DocComments::NONE`] where none does.
    #[must_use]
    pub fn doc_comments(&self, path: &str) -> DocComments {
        claimant(&self.languages, path).map_or(DocComments::NONE, |language| {
            self.languages[language].doc_comments()
        })
    }

    fn family_claiming(&self, path: &str) -> Option<usize> {
        claimant(&self.languages, path).map(|language| self.family_of[language])
    }
}

/// How many entries the walks of `index` wrote to its content cache.
fn written_to_cache(index: &Index) -> u64 {
    index
        .content_cache_stats()
        .map_or(0, |stats| stats.counts().published)
}

pub(crate) fn families(languages: &[Box<dyn Language>]) -> (Vec<Family>, Vec<usize>) {
    let mut families: Vec<Family> = Vec::new();
    let mut family_of = Vec::with_capacity(languages.len());

    for language in languages {
        let name = language.family();
        let at = families
            .iter()
            .position(|family| family.name == name)
            .unwrap_or_else(|| {
                families.push(Family {
                    name: name.to_owned(),
                    graph: Graph::new(language.conventions()),
                });
                families.len() - 1
            });
        family_of.push(at);
    }

    (families, family_of)
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn release_freed_memory() {
    // SAFETY: `malloc_trim` takes no pointer: it returns the pages of glibc's own free chunks to the system, each arena
    // under its own lock, so it is sound from any thread at any time.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
const fn release_freed_memory() {}

#[cfg(test)]
mod tests {
    use super::*;

    type Failure = (&'static str, Option<&'static str>, &'static str);

    fn refreshed(walked: &[&str], cache_written: bool) -> EngineRefresh {
        let mut refresh = EngineRefresh::default();
        refresh.index.walked = walked.iter().map(|&part| part.to_owned()).collect();
        refresh.cache_written = cache_written;
        refresh
    }

    fn messages_after(
        mut stored: Vec<Failure>,
        refresh: &EngineRefresh,
        failed: Vec<Failure>,
    ) -> Vec<&'static str> {
        replace_failures(&mut stored, refresh, failed, |&(kind, path, message)| {
            (kind, path.map(Cow::Borrowed), message)
        });
        stored.into_iter().map(|(.., message)| message).collect()
    }

    #[test]
    fn a_refresh_replaces_the_failures_under_what_it_walked_and_those_it_met_again() {
        let stored = vec![
            ("read", Some("src/a.rs"), "a unread"),
            ("read", Some("src/deep/b.rs"), "b unread"),
            ("read", Some("srcs/c.rs"), "c unread"),
            ("read", Some("lib/d.rs"), "d unread"),
            ("content_index", None, "index unkept"),
            ("tracked", None, "list unread"),
        ];
        let failed = vec![
            ("read", Some("lib/d.rs"), "d unread again"),
            ("tracked", None, "list unread"),
        ];

        assert_eq!(
            messages_after(stored, &refreshed(&["src"], true), failed),
            ["c unread", "index unkept", "d unread again", "list unread"]
        );
    }

    #[test]
    fn a_failure_of_the_cache_stays_until_a_refresh_writes_to_it_or_fails_at_it_again() {
        let stored = || {
            vec![
                ("cache", None, "cache unwritable"),
                ("cache", Some("src/cache"), "cache in the tree unwritable"),
            ]
        };
        let failed = vec![("cache", None, "cache full")];
        let walked = |cache_written| refreshed(&["src"], cache_written);

        assert_eq!(
            messages_after(stored(), &walked(false), Vec::new()),
            ["cache unwritable", "cache in the tree unwritable"]
        );
        assert_eq!(
            messages_after(stored(), &walked(false), failed),
            ["cache full"]
        );
        assert_eq!(messages_after(stored(), &walked(true), Vec::new()), [""; 0]);
    }

    #[test]
    fn a_refresh_of_the_tree_replaces_every_failure() {
        let stored = vec![
            ("read", Some("a.rs"), "a unread"),
            ("cache", None, "cache unwritable"),
            ("tracked", None, "list unread"),
        ];
        let failed = vec![("read", Some("b.rs"), "b unread")];

        assert_eq!(
            messages_after(stored, &refreshed(&[""], false), failed),
            ["b unread"]
        );
    }
}
