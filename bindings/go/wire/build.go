package wire

// BuildOptions are the params of the build method. The zero value builds every language kartta ships, under the
// tree's own .gitignore files, with no content index and no cache.
type BuildOptions struct {
	// ID names the build for a cancel, any value 0 included; nil leaves it unnamed. The kartta package passes it on as
	// it is.
	ID *uint64 `json:"id,omitempty"`
	// BindingID names the build for a cancel ByBindingID, apart from ID: a binding over the wire names each call it
	// runs by one, so the IDs its callers give never stop a call of its own. The kartta package's Build and Call set
	// it, in place of any the params give.
	BindingID uint64 `json:"binding_id,omitempty"`
	// Languages are the languages to build graphs of, by the names Version lists; nil builds every one, and an empty
	// list none.
	Languages []string `json:"languages"`
	// Threads bounds the threads the index runs on, at least 1; nil takes every core, and 0 answers InvalidParams.
	Threads *int `json:"threads,omitempty"`
	// Ignore is IgnoreInTree, the default, or IgnoreNone.
	Ignore Ignore `json:"ignore,omitempty"`
	// PrunedNames changes the entry names the walk neither indexes nor descends, editor and OS clutter by default.
	PrunedNames *SetChange `json:"pruned_names,omitempty"`
	// BinaryExtensions changes the extensions that settle a file as binary unread.
	BinaryExtensions *SetChange `json:"binary_extensions,omitempty"`
	// ContentIndex builds a trigram index of file content, kept where it says.
	ContentIndex *ContentIndex `json:"content_index,omitempty"`
	// ContentCache is a directory per-file data is shared through across builds.
	ContentCache string `json:"content_cache,omitempty"`
	// ContentCacheTTLSecs is the seconds after the build that computed it began that a cache entry expires; 0 is a week.
	ContentCacheTTLSecs uint64 `json:"content_cache_ttl_secs,omitempty"`
	// ContentCacheSkipMerge leaves the merge of ContentCache to another build: the build still takes entries from the
	// cache and publishes what it computed, and neither folds the directory's packs, nor expires its entries, nor
	// removes the files killed writers and older formats left; a Refresh of its engine does the same. It serves a host
	// that runs many builds over one directory at once and picks the builds that keep it. A directory that only such
	// builds use grows without bound: each that computed an entry the directory lacked adds a pack, nothing expires, and
	// a lookup that misses searches every pack.
	ContentCacheSkipMerge bool `json:"content_cache_skip_merge,omitempty"`
	// Stamps keeps the time each file the build reads last changed, so that a refresh reads again only the files that
	// changed since and those a change reaches. It holds memory for as long as the index lives: eight bytes a file for
	// its time, and what each file's resolution asked of the tree, most of it, 32 MiB over a tree of 182,714 entries.
	// On unix the time is the inode change time, which no write can set back; elsewhere it is the modification time,
	// so an edit that keeps a file's size and sets its modification time back goes unseen. A file changed within two
	// seconds before the build began is read again by the next refresh whatever its stamp says. nil keeps none, unless
	// Watch is set, which keeps stamps, and Watch with false answers InvalidParams.
	Stamps *bool `json:"stamps,omitempty"`
	// Watch follows the tree through the operating system's change notifications: the library refreshes the index
	// from each change on a thread of its own, as Refresh does, until the next Build or Close, so no Refresh is needed
	// for a change the notifications report. Build answers once the index holds the changes reported while it was
	// built; one macOS or Windows reports late is taken in after. Stats.Watch says whether the index still follows the
	// tree, and why not.
	Watch bool `json:"watch,omitempty"`
}

// Watch says whether the index follows its tree, which decides whether an answer can be older than the tree.
type Watch struct {
	// Following reports that a watcher refreshes the index from each change the operating system reports. When it is
	// false, the index takes a change in only through Refresh or another Build.
	Following bool `json:"following"`
	// Reason says why the watch a build asked for is off: it could not start, or it stopped. Empty while the watch
	// follows the tree, and when the build asked for no watch.
	Reason string `json:"reason,omitempty"`
	// Restarts counts the watchers the watch started over a refresh of the whole tree, because the one before dropped
	// changes, stopped, met the inotify limit, or saw the root deleted or moved.
	Restarts int `json:"restarts,omitempty"`
}

// Ignore names which ignore rules a build applies.
type Ignore string

// The ignore rule sets.
const (
	// IgnoreInTree applies the .gitignore files inside the tree.
	IgnoreInTree Ignore = "in_tree"
	// IgnoreNone applies no ignore rule.
	IgnoreNone Ignore = "none"
)

// SetChange extends a built-in set or replaces it; set exactly one field.
type SetChange struct {
	Extend  []string `json:"extend,omitempty"`
	Replace []string `json:"replace,omitempty"`
}

// ContentIndex says where a build keeps its trigram index of file content.
type ContentIndex struct {
	// Storage is StorageMemory, StorageFile or StorageMapped.
	Storage Storage `json:"storage"`
	// Dir is the directory the file and mapped storages create their scratch files in; both require it, and the
	// memory storage refuses it.
	Dir string `json:"dir,omitempty"`
}

// Storage names where a content index lives.
type Storage string

// The content index storages.
const (
	StorageMemory Storage = "memory"
	StorageFile   Storage = "file"
	StorageMapped Storage = "mapped"
)

// CancelParams are the params of the cancel method. Naming no call stops every build in flight, running or waiting its
// turn, every grep and every refresh in flight.
type CancelParams struct {
	// Build is the ID of the build to stop; nil names none.
	Build *uint64 `json:"build,omitempty"`
	// Grep is the ID of the grep to stop; nil names none.
	Grep *uint64 `json:"grep,omitempty"`
	// Refresh is the ID of the refresh to stop; nil names none.
	Refresh *uint64 `json:"refresh,omitempty"`
	// By is the name of a call the IDs above are compared with: ByID, the default, or ByBindingID.
	By By `json:"by,omitempty"`
}

// By is the name of a build, a grep or a refresh that a cancel compares its IDs with. An ID by one name never stops a
// call by the other.
type By string

// The names a cancel compares its IDs with.
const (
	// ByID compares them with the ID a call's caller gives.
	ByID By = "id"
	// ByBindingID compares them with the BindingID a binding gives each call it runs.
	ByBindingID By = "binding_id"
)

// CancelAnswer is the answer of the cancel method.
type CancelAnswer struct {
	// Stopped reports whether the cancel stopped a call in flight. A named call that has not entered the library starts
	// stopped, unless cancels that stopped nothing named 1,024 distinct later ids of its kind by the same name before
	// it entered; a grep that had already opened its last file answers whole, with Cancelled false, and a refresh past
	// its walk finishes.
	Stopped bool `json:"stopped"`
}

// Stats is the answer of the build and stats methods.
type Stats struct {
	// Entries counts the entries the index holds, directories included.
	Entries int `json:"entries"`
	// PrunedWorktrees names the directories the index holds empty, each a linked worktree of the repository the root
	// belongs to, root-relative and in the index's entry order; nothing below them is indexed. Nil when none.
	PrunedWorktrees []string `json:"pruned_worktrees,omitempty"`
	// Threads counts the threads the index runs on: the build's Threads, or the ambient pool's size when it named none.
	Threads   int             `json:"threads"`
	Languages []LanguageFiles `json:"languages"`
	Graphs    []GraphStats    `json:"graphs"`
	// ContentIndex is nil when the build made none.
	ContentIndex *ContentIndexStats `json:"content_index,omitempty"`
	// ContentIndexFailure says why the build made no content index though it was asked for one; a build of the handle
	// tries again, and a refresh does not.
	ContentIndexFailure string `json:"content_index_failure,omitempty"`
	// ContentCache is nil when the build named no ContentCache.
	ContentCache *ContentCacheStats `json:"content_cache,omitempty"`
	Errors       BuildErrors        `json:"errors"`
	Watch        Watch              `json:"watch"`
	Memory       Memory             `json:"memory"`
	// StoppedBuild is nil unless the answer reads a stopped build's index, which leaves Languages and Graphs empty.
	StoppedBuild *StoppedBuild `json:"stopped_build,omitempty"`
}

// Memory counts the bytes the engine holds, by component, summed over its structures when the answer is made, each
// block at the size the engine asked for rather than what the allocator rounded it up to. The process holds more: the
// free space the build left in the allocator, the threads' stacks and the library's own pages.
type Memory struct {
	// FileIndex counts the bytes the index allocated for its entries and what it knows of them, the content index
	// apart.
	FileIndex uint64 `json:"file_index"`
	// ContentIndex counts the bytes the content index allocated: the whole index where memory storage keeps it, and
	// wherever it is kept, the records that find its lists.
	ContentIndex uint64 `json:"content_index,omitempty"`
	// ContentIndexMapped counts the bytes of the content index mapped from its scratch file, where mapped storage keeps
	// it; the system keeps resident only the pages searches read.
	ContentIndexMapped uint64 `json:"content_index_mapped,omitempty"`
	// Graphs holds each family's graph, in the order of Stats.Graphs.
	Graphs []GraphMemory `json:"graphs"`
	// Follow counts the bytes an engine built with stamps keeps to follow its tree: each held file's path and the
	// questions its resolution asked, and the tables a refresh finds files in.
	Follow uint64 `json:"follow,omitempty"`
}

// GraphMemory counts the bytes one family's graph allocated: its files, the names it interned and the tables that find
// them.
type GraphMemory struct {
	Name  string `json:"name"`
	Bytes uint64 `json:"bytes,omitempty"`
}

// StoppedBuild says that a cancel stopped the last build, so the handle holds its index and no graph, and an answer
// that carries it lacks what that index lacks: a path it does not name may exist.
type StoppedBuild struct {
	// Entries counts the entries the index holds.
	Entries int `json:"entries"`
	// Unvisited counts the entries the walk listed and the cancel turned away: a floor on what the index lacks, since
	// one that is a directory holds more. 0 when the cancel turned nothing away.
	Unvisited int `json:"unvisited"`
}

// LanguageFiles counts what a build made of one language's files.
type LanguageFiles struct {
	Name   string `json:"name"`
	Family string `json:"family"`
	// Claimed counts the files the language was the first to claim, of those the index holds.
	Claimed int `json:"claimed"`
	// Read counts the claimed files read as text.
	Read int `json:"read"`
	// Cached counts the read files whose extraction the content cache answered.
	Cached int `json:"cached"`
	// Held counts the read files the family's graph holds.
	Held int `json:"held"`
}

// GraphStats counts what one family's graph holds.
type GraphStats struct {
	Name                string         `json:"name"`
	Files               int            `json:"files"`
	FilesWithoutSymbols int            `json:"files_without_symbols"`
	Symbols             int            `json:"symbols"`
	Kinds               map[string]int `json:"kinds"`
	Calls               int            `json:"calls"`
	LocalCalls          int            `json:"local_calls"`
	Uses                int            `json:"uses"`
	Reads               int            `json:"reads"`
	Writes              int            `json:"writes"`
	Updates             int            `json:"updates"`
	Types               int            `json:"types"`
	Includes            int            `json:"includes"`
	// Includers is what the graph records as including a file, as Dependents' Includers states it; empty where its
	// language states none.
	Includers string `json:"includers,omitempty"`
	// TypeUsesUnrecorded is set when the graph records no use of a type where code names it as one.
	TypeUsesUnrecorded bool `json:"type_uses_unrecorded,omitempty"`
	// UnrecordedData lists the kinds among field, variable and constant whose reads and writes the graph records
	// nowhere, as Definition's Kind spells them; nil when it records such uses of every kind it holds.
	UnrecordedData []string `json:"unrecorded_data,omitempty"`
}

// ContentIndexStats counts what a content index holds.
type ContentIndexStats struct {
	Files int `json:"files"`
	// Unindexed counts the text files the index holds nothing of, because their read failed; a grep that selects one
	// reads it.
	Unindexed int    `json:"unindexed,omitempty"`
	Trigrams  int    `json:"trigrams"`
	Bytes     uint64 `json:"bytes"`
}

// ContentCacheStats counts what the content cache did for the build and every refresh since, added up. Each count only
// grows for the life of the engine, so a host that reads them now and again derives rates from the differences. A
// refresh that fails adds what its store did all the same.
type ContentCacheStats struct {
	// Unopened counts the build and refreshes that could not open the cache directory, and so shared nothing.
	Unopened uint64 `json:"unopened"`
	// SkippedMerges counts the build and refreshes that published and left the merge to another build, as
	// BuildOptions.ContentCacheSkipMerge asks. Beside it, a Merged of 0 says that no merge ran, not that the directory
	// held nothing to merge.
	SkippedMerges uint64 `json:"skipped_merges"`
	// Hits counts the lookups a sound entry answered, and HitBytes the payload bytes they lent.
	Hits     uint64 `json:"hits"`
	HitBytes uint64 `json:"hit_bytes"`
	// Misses counts the lookups no entry answered, and Damaged those whose key only entries hold whose payload lies
	// outside their pack or fails its check.
	Misses  uint64 `json:"misses"`
	Damaged uint64 `json:"damaged"`
	// Published counts the entries the build and refreshes published, PublishedBytes their payload bytes, and
	// Unpublished those they computed and could not publish.
	Published      uint64 `json:"published"`
	PublishedBytes uint64 `json:"published_bytes"`
	Unpublished    uint64 `json:"unpublished"`
	// Merged counts the packs the merges merged; Expired, Orphans and Unreadable the expired entries, the temporary
	// files and the unreadable packs they removed; Unremoved the files they could not remove.
	Merged     uint64 `json:"merged"`
	Expired    uint64 `json:"expired"`
	Orphans    uint64 `json:"orphans"`
	Unreadable uint64 `json:"unreadable"`
	Unremoved  uint64 `json:"unremoved"`
}

// BuildErrors are the failures a build collected rather than stopped on: Total of them, the first of them Listed.
type BuildErrors struct {
	Total  int            `json:"total"`
	Listed []BuildFailure `json:"listed"`
}

// BuildFailure is one failure a build collected.
type BuildFailure struct {
	// Kind is walk, ignore, tracked, name, read, content_index or cache; a failure of any other kind stops the call and
	// answers its code.
	Kind string `json:"kind"`
	// Path is the path that failed, as the system spells it. One in the tree starts with the root as Open was given it.
	Path string `json:"path,omitempty"`
	// File is Path relative to the root, which RefreshParams.Paths takes. It is empty for the root itself and for a path
	// outside the tree, such as a cache directory, which Path tells apart. The File of a tracked failure, such as
	// .git/index, is one a refresh of Paths skips: only a refresh of the whole tree ends that failure.
	File    string `json:"file,omitempty"`
	Message string `json:"message"`
}

// Version is the answer of the version method.
type Version struct {
	ABI       uint32   `json:"abi"`
	Version   string   `json:"version"`
	Methods   []string `json:"methods"`
	Languages []string `json:"languages"`
}
