use std::io;
use std::path::Path;

use kartta::{
    Content, Definition, DocComments, Engine, FileReader, Language, SourceOptions, Symbol,
};

use crate::record::{Records, WHOLE};
use crate::scratch::Scratch;
use crate::source::Source;

/// The documentation of a tree's definitions, files and directories, recorded as an engine reads them and searched by
/// [`find_existing`](crate::find_existing).
///
/// An engine built with one as its [reader](kartta::EngineOptions::reader) hands it every file of its languages and
/// every README, at the build and at each refresh. It keeps a record for each definition that has documentation, for
/// each file that opens with a summary and for each directory with a README or a package comment: the first words as
/// hashes. The records are on disk, in files that go with it, and nothing stays in memory. The records of a file read
/// again replace the ones it had, and a file its graph [flags as generated](kartta::Graph::is_generated) has none.
#[derive(Debug)]
pub struct Documentation {
    pub(crate) files: Scratch,
    pub(crate) directories: Scratch,
}

impl Documentation {
    /// Records on disk in `directory`.
    ///
    /// # Errors
    ///
    /// The error of creating a file in `directory`.
    pub fn new(directory: &Path) -> io::Result<Self> {
        Ok(Self {
            files: Scratch::new(directory)?,
            directories: Scratch::new(directory)?,
        })
    }
}

impl FileReader for Documentation {
    fn wants(&self, path: &str) -> bool {
        is_readme(path)
    }

    fn read(&self, content: &Content<'_>, language: Option<&dyn Language>, definitions: &[Symbol]) {
        let comments = language.map_or(DocComments::NONE, Language::doc_comments);
        let source = Source::new(content.path(), content.bytes(), comments);

        let is_package = language.is_some_and(|language| language.conventions().directory_packages);
        let of_directory = if is_package {
            source.package()
        } else {
            language.is_none().then(|| source.whole())
        };
        if let Some(text) = of_directory {
            let mut directory = Records::new(content.id());
            directory.push(WHOLE, &source.terms(text));
            self.directories.append(&directory.numbers());
        }
        if language.is_none() {
            return;
        }

        let mut file = Records::new(content.id());
        for (position, definition) in (0..).zip(definitions) {
            if let Some(text) = source.documentation(definition.line) {
                file.push(position, &source.terms(text));
            }
        }
        let first = definitions.iter().map(|definition| definition.line).min();
        if !is_package && let Some(text) = source.opening(first) {
            file.push(WHOLE, &source.terms(text));
        }
        self.files.append(&file.numbers());
    }

    fn settle(&self, engine: &Engine) {
        let index = engine.index();
        let mut paths = index.paths();
        let mut is_held = |id| {
            index.content_position(id).is_some_and(|position| {
                let path = paths.get(position);
                (engine.graph_of(path)).is_none_or(|(_, graph)| !graph.is_generated(path))
            })
        };
        self.files.settle(&mut is_held);
        self.directories.settle(is_held);
    }
}

/// The first line of what documents `definition`, read from its file now, and none where the size of the file changed
/// since the index read it.
pub(crate) fn summary(engine: &Engine, definition: &Definition<'_>) -> Option<String> {
    let mut from_first_line = *definition;
    from_first_line.line = 1;
    let read = engine.sources(&[from_first_line], SourceOptions::default());
    let read = read.into_iter().next()?.ok().filter(|read| !read.resized)?;
    let source = Source::new(
        definition.file,
        read.text.as_bytes(),
        engine.doc_comments(definition.file),
    );
    source.first_sentence(source.documentation(definition.line)?)
}

/// Whether the file at `path` is what a directory's readers are told to read first.
pub(crate) fn is_readme(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    stem.eq_ignore_ascii_case("readme")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use kartta::{BuildOptions, EngineOptions};

    use super::*;
    use crate::record::{FileRecords, Record, files};
    use crate::terms::term;

    /// The records of `pot.rs`, the only file of `engine`'s tree: the definition each belongs to, and its terms.
    fn records(engine: &Engine, documentation: &Documentation) -> Vec<(String, Vec<u32>)> {
        let (_, graph) = engine.graph_of("pot.rs").unwrap();
        let outline = graph.outline("pot.rs").unwrap();
        let said = |record: Record<'_>| {
            let mut documented = outline.iter();
            let documented = documented.find(|found| found.position == record.position());
            let name = documented.map_or("the file", |found| found.qualified_name);
            (name.to_owned(), record.terms().collect())
        };
        let segments = documentation.files.segments().unwrap();
        let segments: Vec<Vec<u8>> = segments.map(Result::unwrap).collect();
        segments
            .iter()
            .flat_map(|segment| files(segment))
            .filter(|file| engine.index().content_position(file.id).is_some())
            .flat_map(FileRecords::records)
            .map(said)
            .collect()
    }

    fn record((name, words): (&str, &str)) -> (String, Vec<u32>) {
        (name.to_owned(), words.split(' ').map(term).collect())
    }

    fn built(root: &Path) -> (Arc<Documentation>, Engine) {
        let documentation = Arc::new(Documentation::new(&std::env::temp_dir()).unwrap());
        let mut index = BuildOptions::default();
        index.stamps = true;
        let mut options = EngineOptions::from(&index);
        options.reader = Some(Arc::clone(&documentation) as Arc<dyn FileReader>);
        let built = Engine::build(root, options, kartta_languages::all(), None);
        (documentation, built.unwrap().engine)
    }

    #[test]
    fn a_generated_file_has_no_record_after_a_build_and_after_a_refresh() {
        let root = tempfile::tempdir().unwrap();
        let generated = [
            ("pan.rs", "// @generated\n\n/// Fries.\npub struct Pan;\n"),
            ("wok.gen.rs", "/// Fries.\npub struct Wok;\n"),
            (
                "wok.pb.go",
                "// Package wok fries.\npackage wok\n\nfunc Fry() {}\n",
            ),
        ];
        let is_empty = |documentation: &Documentation| {
            [&documentation.files, &documentation.directories]
                .iter()
                .all(|records| records.segments().unwrap().next().is_none())
        };

        let (documentation, mut engine) = built(root.path());
        for (path, text) in generated {
            fs::write(root.path().join(path), text).unwrap();
        }
        engine.refresh(None).unwrap();
        let (_, graph) = engine.graph_of("wok.gen.rs").unwrap();
        assert!(graph.is_generated("wok.gen.rs"));
        assert!(is_empty(&documentation));
        assert!(is_empty(&built(root.path()).0));
    }

    #[test]
    fn an_edit_replaces_the_record_of_each_symbol_of_the_file_and_of_the_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("pot.rs");
        let pot = "//! What stands on a stove.\n\n/// Holds water.\npub struct Pot {\n    /// Up to the brim.\n    \
                   pub level: u8,\n    pub lid: bool,\n}\n";
        fs::write(&path, pot).unwrap();
        let (documentation, mut engine) = built(root.path());
        assert_eq!(
            records(&engine, &documentation),
            [
                ("Pot", "holds water"),
                ("Pot::level", "up to the brim"),
                ("the file", "what stands on a stove"),
            ]
            .map(record)
        );

        let ladle =
            "pub struct Pot {}\n\n/// Pours.\npub enum Ladle {\n    /// For soup.\n    Deep,\n}\n";
        fs::write(&path, ladle).unwrap();
        engine.refresh_paths(["pot.rs"], None).unwrap();
        assert_eq!(
            records(&engine, &documentation),
            [("Ladle", "pours"), ("Ladle::Deep", "for soup")].map(record)
        );
    }
}
