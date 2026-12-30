use std::collections::HashMap;

use foldhash::fast::FixedState;
use kartta::{Definition, Engine, Graph};
use rayon::prelude::*;

use crate::documentation::summary;
use crate::score::{FileMatch, Ranked};
use crate::usable::{is_compiled_alone, is_vendored};

/// How many definitions of a place an answer lists, and count for its rank, each half as much as the one before.
const DEFINITIONS: usize = 3;

/// The code of a tree that may already serve a need, as [`find_existing`](crate::find_existing) ranks it.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Existing<'e> {
    /// The best places, the best first.
    pub places: Vec<Place<'e>>,
    /// How many other places define something that shares a word with the phrasings or that one names. A header that
    /// does so only through the C or C++ files that define what it declares counts when one of those definitions
    /// competed for a place.
    pub more_places: usize,
    /// How many other definitions share a word with the phrasings or are named by one, in these places and in the
    /// others. In a C or C++ file that no other includes, only those that competed for a place count.
    pub more_definitions: usize,
}

/// A package or a file, and its definitions that answer best.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Place<'e> {
    /// The root-relative path: the directory of a package in a language whose packages are directories, such as Go,
    /// and the file elsewhere.
    pub path: &'e str,
    /// Whether what answers is vendored code, which goes after the tree's own.
    pub vendored: bool,
    /// The definitions, the best first.
    pub definitions: Vec<Documented<'e>>,
    score: f64,
}

/// A definition, and what its documentation starts with.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Documented<'e> {
    /// The definition.
    pub definition: Definition<'e>,
    /// The first line of its documentation, read from its file now, where it has one and the file still has the size
    /// the index read. A declaration in a header that gives none shows that of the definition it stands for.
    pub summary: Option<String>,
}

/// Each definition an answer took, by its file and its position there, and for a declaration in a header the best match
/// of those it stands for.
type Taken<'m, 'e> = HashMap<(&'e str, u32), Option<&'m Definition<'e>>, FixedState>;

impl<'e> Existing<'e> {
    /// The best `limit` places of the definitions in `best`, which come the best first, and how much of `best` and of
    /// `matches` they leave out.
    pub(crate) fn of(
        engine: &Engine,
        (best, matches): (&[Ranked<'_, 'e>], &[FileMatch<'e>]),
        limit: usize,
    ) -> Self {
        let mut places: Vec<Place<'e>> = Vec::new();
        let mut listed: HashMap<&str, usize, FixedState> = HashMap::default();
        let mut taken = Taken::default();
        for Ranked {
            graph,
            definition,
            matched,
            score,
            ..
        } in best
        {
            let stands_for = (definition != *matched).then_some(*matched);
            let at = (definition.file, definition.position);
            if let Some(known) = taken.get_mut(&at) {
                *known = known.or(stands_for);
                continue;
            }
            taken.insert(at, stands_for);
            let path = place_of(graph, definition.file);
            let at = *listed.entry(path).or_insert(places.len());
            if at == places.len() {
                places.push(Place {
                    path,
                    vendored: is_vendored(engine.index(), definition),
                    definitions: Vec::new(),
                    score: 0.0,
                });
            }
            places[at].add(*definition, *score);
        }
        places.sort_by(|left, right| {
            left.vendored
                .cmp(&right.vendored)
                .then(right.score.total_cmp(&left.score))
        });
        places.truncate(limit);

        let shown: usize = places.iter().map(|place| place.definitions.len()).sum();
        let mut more_definitions = taken.len() - shown;
        for file in matches {
            let path = file.definitions[0].definition.file;
            if is_compiled_alone(file.graph, path) {
                continue;
            }
            listed.entry(place_of(file.graph, path)).or_default();
            let others = (file.definitions.iter())
                .filter(|matched| !taken.contains_key(&(path, matched.definition.position)));
            more_definitions += others.count();
        }
        document(&mut places, engine, &taken);
        Self {
            more_places: listed.len() - places.len(),
            more_definitions,
            places,
        }
    }
}

/// Adds what documents each definition of `places`.
fn document(places: &mut [Place<'_>], engine: &Engine, taken: &Taken<'_, '_>) {
    places.par_iter_mut().for_each(|place| {
        for Documented {
            definition,
            summary: shown,
        } in &mut place.definitions
        {
            let stands_for = taken.get(&(definition.file, definition.position));
            *shown = summary(engine, definition)
                .or_else(|| summary(engine, stands_for.copied().flatten()?));
        }
    });
}

impl<'e> Place<'e> {
    fn add(&mut self, definition: Definition<'e>, score: f64) {
        if self.definitions.len() == DEFINITIONS {
            return;
        }
        let share = 0.5_f64.powi(i32::try_from(self.definitions.len()).unwrap_or(i32::MAX));
        self.score = share.mul_add(score, self.score);
        self.definitions.push(Documented {
            definition,
            summary: None,
        });
    }
}

/// The package of the file at `path`, or the file itself.
fn place_of<'p>(graph: &Graph, path: &'p str) -> &'p str {
    if graph.conventions().directory_packages {
        directory(path)
    } else {
        path
    }
}

pub(crate) fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}
