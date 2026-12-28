//! Files ranked by the words of a task description.

use std::borrow::Cow;
use std::sync::OnceLock;

use foldhash::fast::FixedState;
use hashbrown::HashSet;
use rayon::prelude::{
    IndexedParallelIterator, IntoParallelIterator, IntoParallelRefIterator, ParallelIterator,
    ParallelSlice,
};

use crate::graph::{Definition, Graph, keep_first, narrow};
use crate::search::{inverse_frequency, real, word_hash};
use crate::stored::{StoredFile, SymbolAt};
use crate::strings::Str;
use crate::words::{path_words, words};

const MAX_TASK_WORDS: usize = 16;
const MIN_WORD_CHARS: usize = 3;
const K1: f64 = 1.2;
const B: f64 = 0.3;
const NAMES: usize = 0;
const PATH: usize = 1;
const REFERENCES: usize = 2;
const FIELDS: usize = 3;
const WEIGHTS: [f64; FIELDS] = [1.0, 1.0, 0.5];
const FILES_PER_TASK: usize = 64;
const STRINGS_PER_TASK: usize = 4096;
const STOP_WORDS: [&str; 41] = [
    "the", "and", "for", "with", "from", "into", "onto", "that", "this", "its", "not", "are",
    "was", "but", "all", "any", "can", "has", "have", "when", "than", "then", "them", "they",
    "one", "out", "via", "per", "each", "who", "what", "which", "where", "how", "only", "also",
    "more", "most", "own", "off", "too",
];

/// A file a task search ranked.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TaskFile<'g> {
    /// The root-relative path.
    pub path: &'g str,
    /// What the file ranks by, highest first. Each graph weighs words by its own files, so the scores of several
    /// language families' graphs do not rank alike.
    pub score: f64,
    /// Whether every definition the file holds is test code; a file with no definition is not.
    pub test: bool,
    /// The definitions outside test code whose name or owner holds a word the search looked for, those holding the most
    /// of them first, then by line.
    pub definitions: Vec<Definition<'g>>,
}

/// What a task search found, and what it left out.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TaskFiles<'g> {
    /// The best files, at most the search's limit, best first.
    pub files: Vec<TaskFile<'g>>,
    /// The files that hold a word the search looked for, before the limit.
    pub total: usize,
    /// The words the search looked for, stemmed, in the order the task first spells them.
    pub words: Vec<String>,
    /// Of `words`, those no file holds.
    pub unmatched_words: Vec<String>,
    /// The distinct words past the sixteenth, which the search did not look for.
    pub dropped_words: usize,
}

impl Graph {
    /// The files whose words best match the words of `task`, a description of a change, best first, at most `limit`
    /// of them.
    ///
    /// The task splits into words as [`Graph::search`] splits a query. A word shorter than three characters or on a
    /// short list of English function words is not looked for, and each word is stemmed: a trailing `ies` becomes
    /// `y`, and `ing`, `ed`, `es` after `s`, `x` or `z`, and a final `s` unless the word ends in `ss` are cut
    /// when enough of the word stays. The first sixteen distinct stemmed words are looked for.
    ///
    /// A file holds three fields of stemmed words: those of its definitions' qualified names and names, a word of a
    /// qualified name that neither its definition's name nor its owner holds, as a package's or a module's, counting
    /// once for the file; those of the last three segments of its path; and those of the distinct callee names of its
    /// calls, the names of its uses and the paths of the files it includes; a call bound to a local of its function
    /// names no callee. It scores by BM25F over the words it shares with the task, k1 1.2 and b 0.3, the fields
    /// weighted 1, 1 and 0.5 and each normalized by its mean length over the graph's files, at least 1. Equal scores
    /// rank by path.
    ///
    /// The first task search of a graph that looks for a word builds every file's fields in one batch on the rayon
    /// pool it is called on, splitting each distinct string the files name once; a file inserted or removed later
    /// drops only its own fields, which the next task search builds again. A graph never asked a task with a word
    /// holds no field.
    #[must_use]
    pub fn task_files(&self, task: &str, limit: usize) -> TaskFiles<'_> {
        let asked = TaskWords::new(task);
        if asked.words.is_empty() {
            return asked.answer(Vec::new(), 0, [0; MAX_TASK_WORDS]);
        }
        let terms = self.task_terms();
        let (mut scored, holders) = scored(terms, &asked);
        let total = scored.len();
        let order = |left: &(u32, f64), right: &(u32, f64)| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| self.path_rank(left.0).cmp(&self.path_rank(right.0)))
        };
        keep_first(&mut scored, limit, order);
        scored.sort_unstable_by(order);
        let files = (scored.into_iter())
            .map(|(slot, score)| self.task_file(slot, score, &asked))
            .collect();
        asked.answer(files, total, holders)
    }

    // constraint: no lock is set from work on the rayon pool, since a worker that waits inside an initializer for its
    // parallel parts can take up a second task search that asks the same lock; two searches that meet an unbuilt slot
    // both build it, and the first to set it wins
    fn task_terms(&self) -> &[OnceLock<FileTerms>] {
        let held = (self.task_terms.slots)
            .get_or_init(|| (0..self.files.len()).map(|_| OnceLock::new()).collect());
        let unbuilt: Vec<u32> = (self.live_slots())
            .filter(|&slot| held[slot as usize].get().is_none())
            .collect();
        for (slot, terms) in unbuilt.iter().zip(self.built_terms(&unbuilt)) {
            held[*slot as usize].get_or_init(|| terms);
        }
        held
    }

    fn live_slots(&self) -> impl Iterator<Item = u32> + '_ {
        (self.files.iter().enumerate())
            .filter(|(_, file)| file.is_some())
            .map(|(slot, _)| narrow(slot))
    }

    fn built_terms(&self, slots: &[u32]) -> Vec<FileTerms> {
        if slots.is_empty() {
            return Vec::new();
        }
        let named: Vec<Named<'_>> = (slots.par_iter())
            .with_min_len(FILES_PER_TASK)
            .map(|&slot| Named::of(self.file(slot)))
            .collect();
        let mut index = vec![0_u32; self.strings.len()];
        let mut distinct: Vec<Str> = Vec::new();
        for id in named.iter().flat_map(Named::strings) {
            let at = &mut index[id.index()];
            if *at == 0 {
                distinct.push(id);
                *at = narrow(distinct.len());
            }
        }
        let split = Split::of(self, &distinct);
        let words_of = |id: Str| split.words(index[id.index()]);
        (slots.par_iter().zip(&named))
            .with_min_len(FILES_PER_TASK)
            .map_init(Bags::default, |bags, (&slot, named)| {
                bags.clear();
                for symbol in &named.file.symbols {
                    let (qualified, name) =
                        (words_of(symbol.qualified_name), words_of(symbol.name));
                    bags.name(qualified, name, symbol.owner.map_or(&[][..], words_of));
                }
                for &id in &named.references {
                    bags.fields[REFERENCES].extend_from_slice(words_of(id));
                }
                let Bags {
                    fields,
                    word,
                    enclosing,
                } = bags;
                enclosing.sort_unstable();
                enclosing.dedup();
                fields[NAMES].extend_from_slice(enclosing);
                let path = self.strings.resolve(self.file(slot).path);
                path_words(path, word, &mut |text| {
                    fields[PATH].push(stemmed_hash(text));
                });
                FileTerms::new(fields)
            })
            .collect()
    }
}

fn scored(
    terms: &[OnceLock<FileTerms>],
    asked: &TaskWords,
) -> (Vec<(u32, f64)>, [usize; MAX_TASK_WORDS]) {
    let (files, lengths) = (terms.iter().filter_map(OnceLock::get)).fold(
        (0_usize, [0_u64; FIELDS]),
        |(files, mut lengths), held| {
            for (sum, &length) in lengths.iter_mut().zip(&held.lengths) {
                *sum += u64::from(length);
            }
            (files + 1, lengths)
        },
    );
    #[expect(
        clippy::cast_precision_loss,
        reason = "a graph's summed field lengths stay far below 2^52, past which an f64 drops units"
    )]
    let means = lengths.map(|length| (length as f64 / real(files.max(1))).max(1.0));
    let words = asked.hashes.len();
    let holders = (0..terms.len())
        .into_par_iter()
        .with_min_len(FILES_PER_TASK)
        .fold(
            || [0_usize; MAX_TASK_WORDS],
            |mut holders, slot| {
                if let Some(held) = terms[slot].get() {
                    let weighed = weighed(held, &asked.hashes, &means);
                    for (holders, &value) in holders.iter_mut().zip(&weighed[..words]) {
                        *holders += usize::from(value > 0.0);
                    }
                }
                holders
            },
        )
        .reduce(
            || [0; MAX_TASK_WORDS],
            |mut left, right| {
                for (left, right) in left.iter_mut().zip(right) {
                    *left += right;
                }
                left
            },
        );
    let weights = holders.map(|holders| inverse_frequency(real(files), real(holders)));
    let scored = (0..terms.len())
        .into_par_iter()
        .with_min_len(FILES_PER_TASK)
        .filter_map(|slot| {
            let weighed = weighed(terms[slot].get()?, &asked.hashes, &means);
            let score: f64 = (weighed[..words].iter().zip(weights))
                .filter(|&(&pseudo, _)| pseudo > 0.0)
                .map(|(&pseudo, weight)| weight * pseudo / (K1 + pseudo))
                .sum();
            (score > 0.0).then_some((narrow(slot), score))
        })
        .collect();
    (scored, holders)
}

impl Graph {
    fn task_file(&self, slot: u32, score: f64, asked: &TaskWords) -> TaskFile<'_> {
        let file = self.file(slot);
        let mut test = !file.symbols.is_empty();
        let mut word = String::new();
        let mut held: Vec<(u32, SymbolAt)> = Vec::new();
        for (index, symbol) in file.symbols.iter().enumerate() {
            let at = SymbolAt::new(slot, narrow(index));
            if self.flags(at).is_test() {
                continue;
            }
            test = false;
            let owner = symbol.owner.map_or("", |owner| self.strings.resolve(owner));
            let words_held = asked.held_by([self.strings.resolve(symbol.name), owner], &mut word);
            if words_held > 0 {
                held.push((words_held, at));
            }
        }
        held.sort_unstable_by(|(left_held, left), (right_held, right)| {
            (right_held.cmp(left_held))
                .then_with(|| self.sym(*left).line.cmp(&self.sym(*right).line))
                .then(left.index.cmp(&right.index))
        });
        TaskFile {
            path: self.strings.resolve(file.path),
            score,
            test,
            definitions: held
                .into_iter()
                .map(|(_, at)| self.definition_at(at))
                .collect(),
        }
    }
}

/// Each slot's fields for a task search, none until the first one.
#[derive(Debug, Default)]
pub(crate) struct TaskTerms {
    // constraint: by slot and apart from `StoredFile`, so a graph never searched by task holds one empty lock and no
    // bytes per file
    slots: OnceLock<Vec<OnceLock<FileTerms>>>,
}

impl TaskTerms {
    /// Drops the fields of `slot`, of the `slots` the graph now holds, so the next task search builds them again.
    pub(crate) fn unbuild(&mut self, slot: u32, slots: usize) {
        if let Some(held) = self.slots.get_mut() {
            held.resize_with(slots, OnceLock::new);
            if let Some(terms) = held.get_mut(slot as usize) {
                terms.take();
            }
        }
    }

    pub(crate) fn allocated_bytes(&self) -> usize {
        self.slots.get().map_or(0, |held| {
            held.capacity() * size_of::<OnceLock<FileTerms>>()
                + (held.iter().filter_map(OnceLock::get))
                    .map(FileTerms::allocated_bytes)
                    .sum::<usize>()
        })
    }
}

/// One file's words in the three fields a task search reads.
#[derive(Debug)]
pub(crate) struct FileTerms {
    // constraint: each field's word hashes sorted and distinct, the fields one after another, then each hash's count,
    // two to an element, the first in the low half, so a file's fields take one block
    held: Box<[u32]>,
    ends: [u32; FIELDS],
    lengths: [u32; FIELDS],
}

impl FileTerms {
    fn new(fields: &mut [Vec<u32>; FIELDS]) -> Self {
        let (mut held, mut counts) = (Vec::new(), Vec::new());
        let (mut ends, mut lengths) = ([0; FIELDS], [0; FIELDS]);
        for (field, bag) in fields.iter_mut().enumerate() {
            lengths[field] = narrow(bag.len());
            bag.sort_unstable();
            for run in bag.chunk_by(|left, right| left == right) {
                held.push(run[0]);
                counts.push(u16::try_from(run.len()).unwrap_or(u16::MAX));
            }
            ends[field] = narrow(held.len());
        }
        held.extend(
            counts.chunks(2).map(|pair| {
                u32::from(pair[0]) | u32::from(pair.get(1).copied().unwrap_or(0)) << 16
            }),
        );
        Self {
            held: held.into_boxed_slice(),
            ends,
            lengths,
        }
    }

    fn count(&self, field: usize, hash: u32) -> u32 {
        let start = field.checked_sub(1).map_or(0, |before| self.ends[before]) as usize;
        let end = self.ends[field] as usize;
        self.held[start..end]
            .binary_search(&hash)
            .map_or(0, |at| self.count_at(start + at))
    }

    fn count_at(&self, at: usize) -> u32 {
        let pair = self.held[self.ends[FIELDS - 1] as usize + at / 2];
        if at.is_multiple_of(2) {
            pair & 0xFFFF
        } else {
            pair >> 16
        }
    }

    fn allocated_bytes(&self) -> usize {
        size_of_val(&*self.held)
    }
}

/// The strings one file names, by field: each of its definitions' qualified name, name and owner, and the distinct
/// callee names of its calls, the names of its uses and the paths of the files it includes.
struct Named<'g> {
    file: &'g StoredFile,
    references: Vec<Str>,
}

impl<'g> Named<'g> {
    fn of(file: &'g StoredFile) -> Self {
        let mut references: Vec<Str> = (file.calls.iter().map(|call| call.callee))
            .chain(file.uses.iter().map(|used| used.name))
            .chain(file.file_scope_names.iter().map(|&(name, _)| name))
            .chain(file.includes.iter().copied())
            .collect();
        references.sort_unstable();
        references.dedup();
        Self { file, references }
    }

    fn strings(&self) -> impl Iterator<Item = Str> + '_ {
        (self.file.symbols.iter())
            .flat_map(|symbol| [Some(symbol.qualified_name), Some(symbol.name), symbol.owner])
            .flatten()
            .chain(self.references.iter().copied())
    }
}

/// The stemmed word hashes of each distinct string of a batch, one after another, in chunks of
/// `STRINGS_PER_TASK` strings.
struct Split {
    chunks: Vec<(Vec<u32>, Vec<u32>)>,
}

impl Split {
    fn of(graph: &Graph, distinct: &[Str]) -> Self {
        let chunks = (distinct.par_chunks(STRINGS_PER_TASK))
            .map(|chunk| {
                let (mut hashes, mut ends, mut word) = (Vec::new(), Vec::new(), String::new());
                for &id in chunk {
                    let text = graph.strings.resolve(id);
                    words(text, &mut word, &mut |text| hashes.push(stemmed_hash(text)));
                    ends.push(narrow(hashes.len()));
                }
                (hashes, ends)
            })
            .collect();
        Self { chunks }
    }

    /// The words of the distinct string numbered `at`, counted from one.
    fn words(&self, at: u32) -> &[u32] {
        let at = at as usize - 1;
        let (hashes, ends) = &self.chunks[at / STRINGS_PER_TASK];
        let at = at % STRINGS_PER_TASK;
        let start = at.checked_sub(1).map_or(0, |before| ends[before]) as usize;
        &hashes[start..ends[at] as usize]
    }
}

#[derive(Default)]
struct Bags {
    fields: [Vec<u32>; FIELDS],
    word: String,
    enclosing: Vec<u32>,
}

impl Bags {
    fn clear(&mut self) {
        for field in &mut self.fields {
            field.clear();
        }
        self.enclosing.clear();
    }

    /// Adds one definition's words to the names field: those of its qualified name that its name or its owner holds,
    /// then those of its name. The other words of the qualified name, which name what encloses the definition, wait
    /// in `enclosing` to count once for the file.
    fn name(&mut self, qualified: &[u32], name: &[u32], owner: &[u32]) {
        for &word in qualified {
            if name.contains(&word) || owner.contains(&word) {
                self.fields[NAMES].push(word);
            } else {
                self.enclosing.push(word);
            }
        }
        self.fields[NAMES].extend_from_slice(name);
    }
}

struct TaskWords {
    words: Vec<String>,
    hashes: Vec<u32>,
    dropped: usize,
}

impl TaskWords {
    fn new(task: &str) -> Self {
        let mut asked: Vec<String> = Vec::new();
        let mut dropped: HashSet<String, FixedState> = HashSet::default();
        words(task, &mut String::new(), &mut |word| {
            if word.chars().count() < MIN_WORD_CHARS || STOP_WORDS.contains(&word) {
                return;
            }
            let word = stem(word);
            if asked.iter().any(|held| *held == word) || dropped.contains(&*word) {
                return;
            }
            if asked.len() < MAX_TASK_WORDS {
                asked.push(word.into_owned());
            } else {
                dropped.insert(word.into_owned());
            }
        });
        Self {
            hashes: asked.iter().map(|word| word_hash(word)).collect(),
            words: asked,
            dropped: dropped.len(),
        }
    }

    fn held_by(&self, texts: [&str; 2], word: &mut String) -> u32 {
        let mut held = 0_u32;
        let mut mark = |text: &str| {
            let hash = stemmed_hash(text);
            if let Some(at) = self.hashes.iter().position(|&asked| asked == hash) {
                held |= 1 << at;
            }
        };
        for text in texts {
            words(text, word, &mut mark);
        }
        held.count_ones()
    }

    fn answer(
        self,
        files: Vec<TaskFile<'_>>,
        total: usize,
        holders: [usize; MAX_TASK_WORDS],
    ) -> TaskFiles<'_> {
        let unmatched_words = (self.words.iter().zip(holders))
            .filter(|&(_, holders)| holders == 0)
            .map(|(word, _)| word.clone())
            .collect();
        TaskFiles {
            files,
            total,
            words: self.words,
            unmatched_words,
            dropped_words: self.dropped,
        }
    }
}

// constraint: each field's count of a word is weighed and normalized by the field's length before the fields are
// summed, so the saturation the score applies runs once over a word every field holds
fn weighed(held: &FileTerms, asked: &[u32], means: &[f64; FIELDS]) -> [f64; MAX_TASK_WORDS] {
    let norms: [f64; FIELDS] = std::array::from_fn(|field| {
        B.mul_add(f64::from(held.lengths[field]) / means[field], 1.0 - B)
    });
    let mut pseudo = [0.0; MAX_TASK_WORDS];
    for (value, &hash) in pseudo.iter_mut().zip(asked) {
        *value = (0..FIELDS)
            .map(|field| WEIGHTS[field] * f64::from(held.count(field, hash)) / norms[field])
            .sum();
    }
    pseudo
}

fn stemmed_hash(word: &str) -> u32 {
    word_hash(&stem(word))
}

/// `word`, in lowercase, without its plural, `-ing` or `-ed` ending, so a word of a query meets its other forms.
// constraint: each cut ends where an ASCII ending starts, so what stays is a whole UTF-8 word
#[must_use]
pub fn stem(word: &str) -> Cow<'_, str> {
    let n = word.len();
    if n > 4 && word.ends_with("ies") {
        return Cow::Owned(format!("{}y", &word[..n - 3]));
    }
    if n > 5 && word.ends_with("ing") {
        return Cow::Borrowed(&word[..n - 3]);
    }
    if n > 4 && word.ends_with("ed") {
        return Cow::Borrowed(&word[..n - 2]);
    }
    if n > 3 && word.ends_with("es") && matches!(word.as_bytes()[n - 3], b's' | b'x' | b'z') {
        return Cow::Borrowed(&word[..n - 2]);
    }
    if n > 3 && word.ends_with('s') && !word.ends_with("ss") {
        return Cow::Borrowed(&word[..n - 1]);
    }
    Cow::Borrowed(word)
}

#[cfg(test)]
mod tests {
    use kartta_lang::{CallRef, Conventions, Extraction, Symbol, SymbolId, SymbolKind};

    use super::*;

    fn file(path: &str, names: &[&str], callees: &[&str]) -> Extraction {
        let mut extraction = Extraction::default();
        path.clone_into(&mut extraction.file);
        extraction.symbols = (names.iter())
            .map(|&name| Symbol::new(name, SymbolKind::Function, 1, 2))
            .collect();
        extraction.calls = (callees.iter())
            .map(|&callee| CallRef::new(SymbolId(0), callee.to_owned(), None, 2))
            .collect();
        extraction
    }

    fn graph(files: &[Extraction]) -> Graph {
        let mut graph = Graph::new(Conventions::default());
        for extraction in files {
            graph.insert(extraction);
        }
        graph
    }

    fn built<'g>(graph: &'g Graph, path: &str) -> Option<&'g FileTerms> {
        let slot = graph.slot_of(graph.strings.get(path)?)?;
        graph.task_terms.slots.get()?.get(slot as usize)?.get()
    }

    fn counts(terms: &FileTerms, word: &str) -> [u32; FIELDS] {
        std::array::from_fn(|field| terms.count(field, word_hash(word)))
    }

    #[test]
    fn a_graph_never_asked_a_task_with_a_word_holds_no_field() {
        let graph = graph(&[file("src/cache.go", &["LoadCache"], &[])]);

        drop(graph.search("cache", 10));
        drop(graph.task_files("the a of", 10));

        assert!(graph.task_terms.slots.get().is_none());
        assert_eq!(graph.task_terms.allocated_bytes(), 0);
    }

    #[test]
    fn the_first_task_search_builds_each_file_s_three_fields() {
        let graph = graph(&[
            file("src/cache/loader.go", &["LoadCache"], &[]),
            file(
                "src/net/client.go",
                &["Dial"],
                &["LoadCache", "LoadCache", "Dial"],
            ),
        ]);

        drop(graph.task_files("cache", 10));

        let loader = built(&graph, "src/cache/loader.go").expect("built");
        let client = built(&graph, "src/net/client.go").expect("built");
        assert_eq!(counts(loader, "cache"), [2, 1, 0]);
        assert_eq!(counts(loader, "loader"), [0, 1, 0]);
        assert_eq!(loader.lengths, [4, 3, 0]);
        assert_eq!(counts(client, "load"), [0, 0, 1]);
        assert_eq!(counts(client, "dial"), [2, 0, 1]);
        assert_eq!(client.lengths, [2, 3, 3]);
    }

    #[test]
    fn a_word_only_what_encloses_definitions_holds_counts_once_for_the_file() {
        let mut extraction = file("src/x/store.go", &["Purge", "Get", "Put"], &[]);
        extraction.symbols[0].qualified_name = "cache.Purge".to_owned();
        for symbol in &mut extraction.symbols[1..] {
            symbol.qualified_name = format!("cache.Store.{}", symbol.name);
            symbol.owner = Some("Store".to_owned());
        }
        let graph = graph(&[extraction]);

        drop(graph.task_files("cache", 10));

        let terms = built(&graph, "src/x/store.go").expect("built");
        assert_eq!(counts(terms, "cache"), [1, 0, 0]);
        assert_eq!(counts(terms, "store"), [2, 1, 0]);
        assert_eq!(counts(terms, "purge"), [2, 0, 0]);
        assert_eq!(counts(terms, "get"), [2, 0, 0]);
        assert_eq!(terms.lengths[NAMES], 9);
    }

    #[test]
    fn a_field_holds_its_words_stemmed() {
        let graph = graph(&[file("src/a.go", &["parsedEntries"], &[])]);

        drop(graph.task_files("entry", 10));

        let terms = built(&graph, "src/a.go").expect("built");
        assert_eq!(counts(terms, "pars"), [2, 0, 0]);
        assert_eq!(counts(terms, "entry"), [2, 0, 0]);
        assert_eq!(counts(terms, "entries"), [0, 0, 0]);
    }

    #[test]
    fn an_insert_or_a_remove_drops_the_fields_of_its_own_slot_alone() {
        let mut graph = graph(&[
            file("src/a.go", &["parse"], &[]),
            file("src/b.go", &["render"], &[]),
        ]);
        drop(graph.task_files("parse", 10));
        let block = |graph: &Graph| built(graph, "src/b.go").map(|terms| terms.held.as_ptr());
        let kept = block(&graph).expect("built");

        graph.insert(&file("src/a.go", &["write"], &[]));
        graph.insert(&file("src/c.go", &["read"], &[]));

        assert!(built(&graph, "src/a.go").is_none());
        assert!(built(&graph, "src/c.go").is_none());
        assert_eq!(block(&graph), Some(kept));

        drop(graph.task_files("parse", 10));

        assert_eq!(
            counts(built(&graph, "src/a.go").expect("rebuilt"), "write"),
            [2, 0, 0]
        );
        assert!(built(&graph, "src/c.go").is_some());
        assert_eq!(block(&graph), Some(kept));

        let slot = graph
            .slot_of(graph.strings.get("src/b.go").expect("interned"))
            .expect("held");
        assert!(graph.remove("src/b.go"));
        let held = graph.task_terms.slots.get().expect("built");
        assert!(held[slot as usize].get().is_none());
    }

    #[test]
    fn a_word_loses_one_english_ending_when_enough_of_it_stays() {
        let stems = [
            "entries", "parsing", "parsed", "boxes", "files", "class", "ring", "bed", "has",
        ]
        .map(stem);

        assert_eq!(
            stems,
            [
                "entry", "pars", "pars", "box", "file", "class", "ring", "bed", "has"
            ]
        );
    }
}
