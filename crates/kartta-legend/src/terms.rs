use std::collections::HashMap;
use std::hash::BuildHasher;

use foldhash::fast::FixedState;
use kartta_graph::{stem, words};

/// How many letters of a word's stem count, so `normalize`, `normalization` and `normalizer` are one term.
const LETTERS: usize = 6;

/// What the languages write between the parts of a qualified name.
pub(crate) const QUALIFIER_SEPARATORS: [char; 5] = ['.', ':', '\\', '#', '/'];

const STOP_WORDS: &[&str] = &[
    "a", "all", "also", "an", "and", "any", "are", "as", "at", "be", "but", "by", "can", "do",
    "each", "for", "from", "has", "have", "how", "i", "if", "in", "into", "is", "it", "its",
    "more", "most", "no", "not", "of", "off", "on", "one", "only", "onto", "or", "out", "own",
    "per", "so", "than", "that", "the", "them", "then", "they", "this", "to", "too", "via", "was",
    "we", "what", "when", "where", "which", "who", "with", "you",
];

/// The number a word goes by, the same for every form of it that shares a stem.
pub(crate) fn term(word: &str) -> u32 {
    let stem = stem(word);
    let end = stem
        .char_indices()
        .nth(LETTERS)
        .map_or(stem.len(), |(end, _)| end);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "half of a hash is still a hash"
    )]
    let term = FixedState::default().hash_one(&stem[..end]) as u32;
    term
}

/// The terms the phrasings of one need ask for, and how many phrasings hold each.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    pub(crate) phrasings: Vec<f64>,
    places: HashMap<u32, usize, FixedState>,
}

impl Asked {
    pub(crate) fn new(phrasings: &[&str]) -> Self {
        let mut asked = Self::default();
        for phrasing in phrasings {
            let mut terms = phrasing_terms(phrasing);
            terms.sort_unstable();
            terms.dedup();
            for term in terms {
                asked.add(term);
            }
        }
        asked
    }

    fn add(&mut self, term: u32) {
        let place = *self.places.entry(term).or_insert_with(|| {
            self.phrasings.push(0.0);
            self.phrasings.len() - 1
        });
        self.phrasings[place] += 1.0;
    }
}

/// The terms of a phrasing's words, and of each two that are neighbors once the common words are out, written as one,
/// since a name writes `free port` as `freeport` too, and `wait for the group` as `waitgroup`.
fn phrasing_terms(phrasing: &str) -> Vec<u32> {
    let mut terms = Vec::new();
    let mut previous = String::new();
    words(phrasing, &mut String::new(), &mut |word| {
        if STOP_WORDS.contains(&word) {
            return;
        }
        terms.push(term(word));
        if !previous.is_empty() {
            previous.push_str(word);
            terms.push(term(&previous));
        }
        word.clone_into(&mut previous);
    });
    terms
}

/// The words of one text: how many it has, and which asked terms they are.
#[derive(Debug, Clone, Default)]
pub(crate) struct Bag {
    pub(crate) words: usize,
    pub(crate) asked: Vec<usize>,
}

impl Bag {
    pub(crate) fn add(&mut self, term: u32, asked: &Asked) {
        self.words += 1;
        self.asked.extend(asked.places.get(&term));
    }

    pub(crate) fn of(terms: impl Iterator<Item = u32>, asked: &Asked) -> Self {
        let mut bag = Self::default();
        terms.for_each(|term| bag.add(term, asked));
        bag
    }

    pub(crate) fn join(&mut self, other: &Self) {
        self.words += other.words;
        self.asked.extend(&other.asked);
    }
}
