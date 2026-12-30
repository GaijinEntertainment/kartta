use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::BTreeSet;

use kartta::{Definition, Graph};
use rayon::prelude::*;

use crate::terms::{Asked, Bag, QUALIFIER_SEPARATORS};
use crate::usable::declaration;

/// How fast a repeated term stops adding, and how much a long text pays for its length: the values `task_files` ranks
/// under.
const SATURATION: f64 = 1.2;
const LENGTH_SHARE: f64 = 0.3;

/// What a word counts in the summary of a file and in a signature, beside one in a name, a path or a documentation.
const PART_SHARE: f64 = 0.5;

/// What each doubling of the files that name a definition adds to its score.
const USE_SHARE: f64 = 0.05;

/// What the best of the definitions that a phrasing names adds to its score: more than the words of all phrasings can.
const NAMED: f64 = 1e6;

/// How many definitions compete for the places of an answer, or up to twice as many. Each of them in C and C++ may have
/// to look for its header, among all the definitions of its name.
const BEST: usize = 1500;

/// A file, and those of its definitions that share a word with the phrasings, through the file or by themselves, or
/// that a phrasing names.
pub(crate) struct FileMatch<'e> {
    pub(crate) graph: &'e Graph,
    pub(crate) is_vendored: bool,
    /// The words of its path and of its directory's documentation.
    pub(crate) place: Bag,
    /// The words of the summary it opens with.
    pub(crate) summary: Bag,
    pub(crate) definitions: Vec<DefinitionMatch<'e>>,
}

pub(crate) struct DefinitionMatch<'e> {
    pub(crate) definition: Definition<'e>,
    /// The words of its qualified name and of its documentation.
    pub(crate) own: Bag,
    /// The words of its signature that its name does not hold.
    pub(crate) signature: Bag,
    pub(crate) files_per_definition: usize,
}

/// What the tree holds, matched or not, which a text's length and a word's rarity are measured against.
#[derive(Default)]
pub(crate) struct Totals {
    pub(crate) definitions: usize,
    pub(crate) places: Texts,
    pub(crate) summaries: Texts,
    pub(crate) own: Texts,
    pub(crate) signatures: Texts,
}

/// The texts of one kind, those that hold a word.
#[derive(Default)]
pub(crate) struct Texts {
    count: usize,
    words: usize,
}

impl Totals {
    pub(crate) const fn add(&mut self, other: &Self) {
        self.definitions += other.definitions;
        self.places.add(&other.places);
        self.summaries.add(&other.summaries);
        self.own.add(&other.own);
        self.signatures.add(&other.signatures);
    }
}

impl Texts {
    pub(crate) fn count(&mut self, text: &Bag) {
        self.count += usize::from(text.words > 0);
        self.words += text.words;
    }

    const fn add(&mut self, other: &Self) {
        self.count += other.count;
        self.words += other.words;
    }

    /// What a word of `text` counts: less than one where the text is longer than the mean, and more where it is
    /// shorter.
    fn word_share(&self, text: &Bag) -> f64 {
        let length = real(text.words) * real(self.count) / real(self.words);
        LENGTH_SHARE.mul_add(length - 1.0, 1.0).recip()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Ranked<'m, 'e> {
    pub(crate) graph: &'e Graph,
    /// The definition as other code includes it, and as it matched: the same, but for a declaration in a header and the
    /// definition in a source that it stands for.
    pub(crate) definition: Definition<'e>,
    pub(crate) matched: &'m Definition<'e>,
    pub(crate) is_vendored: bool,
    pub(crate) score: f64,
}

/// The [`BEST`] of the definitions in `matches`, the best first, each as other code includes it. One that no other code
/// can include leaves its room to the next. The best of those that go by one of `names` comes before all that go by
/// none.
pub(crate) fn best<'m, 'e>(
    matches: &'m [FileMatch<'e>],
    totals: &Totals,
    asked: &Asked,
    names: &[Vec<&str>],
) -> Vec<Ranked<'m, 'e>> {
    let scoring = Scoring {
        weights: weights(matches, totals, asked),
        totals,
    };
    let mut ranked: Vec<Ranked<'m, 'e>> = matches
        .par_iter()
        .flat_map_iter(|file| {
            let scoring = &scoring;
            file.definitions.iter().map(move |matched| Ranked {
                graph: file.graph,
                definition: matched.definition,
                matched: &matched.definition,
                is_vendored: file.is_vendored,
                score: scoring.score(file, matched),
            })
        })
        .collect();
    ranked.par_sort_unstable_by(order);
    put_named_first(&mut ranked, names);
    let mut best = Vec::new();
    for next in ranked.chunks_mut(BEST) {
        next.sort_unstable_by_key(|ranked| ranked.definition.qualified_name);
        best.par_extend(
            next.par_chunk_by(|left, right| {
                left.definition.qualified_name == right.definition.qualified_name
            })
            .flat_map_iter(|same_name| {
                let namesakes = OnceCell::new();
                same_name.iter().filter_map(move |ranked| {
                    let definition = declaration(ranked.graph, ranked.definition, &namesakes)?;
                    Some(Ranked {
                        definition,
                        ..*ranked
                    })
                })
            }),
        );
        if best.len() >= BEST {
            break;
        }
    }
    best.sort_unstable_by(order);
    best
}

/// Of the definitions in `ranked` that each of `names` names and other code can include, puts the best before all
/// others.
fn put_named_first(ranked: &mut [Ranked<'_, '_>], names: &[Vec<&str>]) {
    let best_named = |name: &Vec<&str>| {
        ranked.par_iter().position_first(|ranked| {
            is_name_of(name, &ranked.definition)
                && declaration(ranked.graph, ranked.definition, &OnceCell::new()).is_some()
        })
    };
    let winners: BTreeSet<usize> = names.iter().filter_map(best_named).collect();
    for (place, at) in winners.into_iter().enumerate() {
        ranked[at].score += NAMED;
        ranked[place..=at].rotate_right(1);
    }
}

/// Whether the parts of `name` are those of the name of `definition`, alone or after the names of what holds it. A
/// generic type goes by its name without the count of type parameters, which follows a backtick, too.
pub(crate) fn is_name_of(name: &[&str], definition: &Definition<'_>) -> bool {
    let mut own = name_parts(definition.qualified_name);
    name.iter().all(|part| {
        let count = own.next().and_then(|own| own.strip_prefix(part));
        count.is_some_and(|count| count.is_empty() || count.starts_with('`'))
    })
}

/// The parts of a qualified name of any language, the last first.
pub(crate) fn name_parts(name: &str) -> impl Iterator<Item = &str> {
    name.rsplit(QUALIFIER_SEPARATORS)
        .filter(|part| !part.is_empty())
}

fn order(left: &Ranked<'_, '_>, right: &Ranked<'_, '_>) -> Ordering {
    let (left_at, right_at) = (&left.definition, &right.definition);
    left.is_vendored
        .cmp(&right.is_vendored)
        .then(right.score.total_cmp(&left.score))
        .then_with(|| left_at.file.cmp(right_at.file))
        .then(left_at.line.cmp(&right_at.line))
        .then(left_at.position.cmp(&right_at.position))
}

struct Scoring<'t> {
    weights: Vec<f64>,
    totals: &'t Totals,
}

impl Scoring<'_> {
    fn score(&self, file: &FileMatch<'_>, matched: &DefinitionMatch<'_>) -> f64 {
        let mut counts = vec![0.0; self.weights.len()];
        for (text, texts, share) in [
            (&file.place, &self.totals.places, 1.0),
            (&file.summary, &self.totals.summaries, PART_SHARE),
            (&matched.own, &self.totals.own, 1.0),
            (&matched.signature, &self.totals.signatures, PART_SHARE),
        ] {
            let word = share * texts.word_share(text);
            for &asked in &text.asked {
                counts[asked] += word;
            }
        }
        let words: f64 = counts
            .iter()
            .zip(&self.weights)
            .map(|(count, weight)| weight * count / (SATURATION + count))
            .sum();
        words * USE_SHARE.mul_add(real(1 + matched.files_per_definition).log2(), 1.0)
    }
}

/// What each asked term adds at most: more the more phrasings hold it, each adding less than the one before, and less
/// the more definitions do.
fn weights(matches: &[FileMatch<'_>], totals: &Totals, asked: &Asked) -> Vec<f64> {
    let none = || vec![0_usize; asked.phrasings.len()];
    let holders = matches
        .par_iter()
        .fold(none, |mut holders, file| {
            for (term, holders) in holders.iter_mut().enumerate() {
                let holds = |text: &Bag| text.asked.contains(&term);
                let through_file = holds(&file.place) || holds(&file.summary);
                *holders += file
                    .definitions
                    .iter()
                    .filter(|matched| {
                        through_file || holds(&matched.own) || holds(&matched.signature)
                    })
                    .count();
            }
            holders
        })
        .reduce(none, |left, right| {
            left.iter()
                .zip(right)
                .map(|(left, right)| left + right)
                .collect()
        });
    asked
        .phrasings
        .iter()
        .zip(holders)
        .map(|(phrasings, holders)| {
            let others = real(totals.definitions - holders);
            (1.0 + phrasings.ln()) * ((others + 0.5) / (real(holders) + 0.5)).ln_1p()
        })
        .collect()
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a tree's counts are far below 2^52"
)]
const fn real(count: usize) -> f64 {
    count as f64
}
