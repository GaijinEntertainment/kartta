use std::collections::HashMap;
use std::io;

use foldhash::fast::FixedState;
use kartta::{Definition, Engine, SymbolKind};
use kartta_graph::{path_words, words};
use rayon::prelude::*;

use crate::documentation::{Documentation, is_readme};
use crate::place::{Existing, directory};
use crate::record::{FileRecords, Record, WHOLE, files};
use crate::score::{DefinitionMatch, FileMatch, Totals, best, is_name_of, name_parts};
use crate::terms::{Asked, Bag, QUALIFIER_SEPARATORS, term};
use crate::usable::{is_vendored, usable};

/// How many words the documentation of a directory counts.
const DIRECTORY_WORDS: usize = 30;

/// The definitions of `engine`'s tree that other code can use and that answer best the need `phrasings` describe, in
/// their `limit` best places.
///
/// `documentation` is the reader the engine was built with. Each definition is scored by the words the phrasings share
/// with its qualified name, its signature and its documentation, and with the path of its file, the summary the file
/// opens with and the documentation of its directory. A word counts more the more phrasings hold it and the fewer
/// definitions do, and a definition that more files name goes before its equals, the files that use one name being
/// shared out among its definitions. A phrasing that is a name, alone or as `Owner.method`, puts the best of the
/// definitions of that name first. Code vendored into the tree comes after all others, and generated code answers
/// nothing. The same phrasings over the same tree give the same answer.
///
/// # Errors
///
/// The error of writing the documentation to disk while the engine was built or refreshed, or of reading it back.
pub fn find_existing<'e>(
    engine: &'e Engine,
    documentation: &Documentation,
    phrasings: &[&str],
    limit: usize,
) -> io::Result<Existing<'e>> {
    engine.index().on_threads(|| {
        let asked = Asked::new(phrasings);
        let search = Search {
            engine,
            names: (phrasings.iter())
                .map(|phrasing| name_parts(phrasing).collect())
                .filter(|name: &Vec<&str>| !name.is_empty())
                .collect(),
            directories: directories(engine, documentation, &asked)?,
            asked,
        };
        let (matches, totals) = search.matches(documentation)?;
        let best = best(&matches, &totals, &search.asked, &search.names);
        Ok(Existing::of(engine, (&best, &matches), limit))
    })
}

/// The words that document each directory: those of its README, then those of its files' package comments.
fn directories(
    engine: &Engine,
    documentation: &Documentation,
    asked: &Asked,
) -> io::Result<HashMap<String, Bag, FixedState>> {
    let mut paths = engine.index().paths();
    let mut texts: Vec<(String, Vec<u32>)> = Vec::new();
    for segment in documentation.directories.segments()? {
        for file in files(&segment?) {
            if let Some(position) = engine.index().content_position(file.id) {
                let terms = file.records().flat_map(Record::terms).collect();
                texts.push((paths.get(position).to_owned(), terms));
            }
        }
    }
    texts.sort_unstable_by(|(left, _), (right, _)| {
        (!is_readme(left), left).cmp(&(!is_readme(right), right))
    });
    let mut directories: HashMap<String, Bag, FixedState> = HashMap::default();
    for (path, terms) in texts {
        let bag = directories.entry(directory(&path).to_owned()).or_default();
        for term in terms.into_iter().take(DIRECTORY_WORDS - bag.words) {
            bag.add(term, asked);
        }
    }
    Ok(directories)
}

struct Search<'e, 'p> {
    engine: &'e Engine,
    /// The phrasings as names, each by its parts, the last first.
    names: Vec<Vec<&'p str>>,
    asked: Asked,
    directories: HashMap<String, Bag, FixedState>,
}

impl<'e> Search<'e, '_> {
    fn matches(&self, documentation: &Documentation) -> io::Result<(Vec<FileMatch<'e>>, Totals)> {
        let segments: Vec<(Vec<FileMatch<'e>>, Totals)> = documentation
            .files
            .segments()?
            .par_bridge()
            .map(|segment| Ok(self.segment_matches(&segment?)))
            .collect::<io::Result<_>>()?;
        let mut matches = Vec::new();
        let mut totals = Totals::default();
        for (found, held) in segments {
            matches.extend(found);
            totals.add(&held);
        }
        Ok((matches, totals))
    }

    fn segment_matches(&self, segment: &[u8]) -> (Vec<FileMatch<'e>>, Totals) {
        let index = self.engine.index();
        let mut paths = index.paths();
        let mut totals = Totals::default();
        let matches = files(segment)
            .filter_map(|file| {
                let path = paths.get(index.content_position(file.id)?);
                self.file_match(path, file, &mut totals)
            })
            .collect();
        (matches, totals)
    }

    fn file_match(
        &self,
        path: &str,
        file: FileRecords<'_>,
        totals: &mut Totals,
    ) -> Option<FileMatch<'e>> {
        let (_, graph) = self.engine.graph_of(path)?;
        let usable = usable(graph, path);
        if usable.is_empty() {
            return None;
        }
        let records: Vec<Record<'_>> = file.records().collect();
        let documentation = |position: u32| {
            let found = records.binary_search_by_key(&position, |record| record.position());
            let terms = found.ok().map(|at| records[at].terms());
            terms.into_iter().flatten()
        };
        let mut word = String::new();

        let mut place = Bag::default();
        path_words(path, &mut word, &mut |word| {
            place.add(term(word), &self.asked);
        });
        if let Some(directory) = self.directories.get(directory(path)) {
            place.join(directory);
        }
        totals.places.count(&place);
        let summary = Bag::of(documentation(WHOLE), &self.asked);
        totals.summaries.count(&summary);
        let matches_file = !(place.asked.is_empty() && summary.asked.is_empty());

        let mut terms_of = |text: &str, terms: &mut Vec<u32>| {
            terms.clear();
            words(text, &mut word, &mut |word| terms.push(term(word)));
        };
        let (mut name, mut signature) = (Vec::new(), Vec::new());
        let mut definitions = Vec::new();
        for definition in usable {
            terms_of(definition.name, &mut name);
            terms_of(definition.signature.unwrap_or(""), &mut signature);
            signature.retain(|term| !name.contains(term));
            terms_of(definition.qualified_name, &mut name);
            name.extend(documentation(definition.position));
            let own = Bag::of(name.iter().copied(), &self.asked);
            let signature = Bag::of(signature.iter().copied(), &self.asked);
            totals.definitions += 1;
            totals.own.count(&own);
            totals.signatures.count(&signature);
            if matches_file
                || !(own.asked.is_empty() && signature.asked.is_empty())
                || (self.names.iter()).any(|name| is_name_of(name, &definition))
            {
                definitions.push(DefinitionMatch {
                    files_per_definition: graph.files_per_definition(name_in_use(&definition)),
                    definition,
                    own,
                    signature,
                });
            }
        }
        let is_vendored = is_vendored(self.engine.index(), &definitions.first()?.definition);
        Some(FileMatch {
            graph,
            is_vendored,
            place,
            summary,
            definitions,
        })
    }
}

/// The name a file that uses `definition` spells: a method's type, whose methods share common names with others.
fn name_in_use<'e>(definition: &Definition<'e>) -> &'e str {
    definition
        .owner
        .filter(|_| definition.kind == SymbolKind::Method)
        .and_then(|owner| owner.rsplit(QUALIFIER_SEPARATORS).next())
        .unwrap_or(definition.name)
}
