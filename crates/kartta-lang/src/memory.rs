use std::io;

use crate::language::Repository;
use crate::path::{base, dir, has_extension};

/// A [`Repository`] held in memory, as a test of a language's resolver builds one: files named by root-relative,
/// forward-slash paths, each with the content a read of it answers.
///
/// # Examples
///
/// ```
/// use kartta_lang::{MemoryRepository, Repository};
///
/// let repository = MemoryRepository::new([("go.mod", "module example.com/app\n"), ("cmd/main.go", "")]);
///
/// assert!(repository.contains("cmd/main.go"));
/// assert_eq!(repository.files_named("go.mod").collect::<Vec<_>>(), ["go.mod"]);
/// assert_eq!(repository.read("go.mod")?, b"module example.com/app\n");
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryRepository {
    files: Vec<(String, Option<Vec<u8>>)>,
}

impl MemoryRepository {
    /// A repository of `files`, each a path and its content.
    #[must_use]
    pub fn new<P: AsRef<str>, C: AsRef<[u8]>>(files: impl IntoIterator<Item = (P, C)>) -> Self {
        Self {
            files: (files.into_iter())
                .map(|(path, content)| (path.as_ref().to_owned(), Some(content.as_ref().to_vec())))
                .collect(),
        }
    }

    /// A repository of `paths` whose reads fail as for files deleted since they were indexed.
    #[must_use]
    pub fn of_paths<P: AsRef<str>>(paths: impl IntoIterator<Item = P>) -> Self {
        Self::default().with_paths(paths)
    }

    /// This repository with `paths` added after its files, each failing to read as [`MemoryRepository::of_paths`]
    /// makes them.
    #[must_use]
    pub fn with_paths<P: AsRef<str>>(mut self, paths: impl IntoIterator<Item = P>) -> Self {
        (self.files).extend(
            paths
                .into_iter()
                .map(|path| (path.as_ref().to_owned(), None)),
        );
        self
    }

    fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|(path, _)| path.as_str())
    }

    fn matching<'a>(
        &'a self,
        keep: impl Fn(&str) -> bool + 'a,
    ) -> Box<dyn Iterator<Item = String> + 'a> {
        Box::new(
            self.paths()
                .filter(move |path| keep(path))
                .map(str::to_owned),
        )
    }
}

impl Repository for MemoryRepository {
    fn contains(&self, path: &str) -> bool {
        self.paths().any(|file| file == path)
    }

    fn files_in_dir<'a>(&'a self, in_dir: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        let in_dir = if in_dir.is_empty() { "." } else { in_dir }.to_owned();
        self.matching(move |file| dir(file) == in_dir)
    }

    fn files_named<'a>(&'a self, name: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        let name = name.to_owned();
        self.matching(move |file| base(file) == name)
    }

    fn files_named_ignoring_case<'a>(
        &'a self,
        name: &str,
    ) -> Box<dyn Iterator<Item = String> + 'a> {
        let name = name.to_owned();
        self.matching(move |file| base(file).eq_ignore_ascii_case(&name))
    }

    fn files_ignoring_case<'a>(&'a self, path: &str) -> Box<dyn Iterator<Item = String> + 'a> {
        let path = path.to_owned();
        self.matching(move |file| file.eq_ignore_ascii_case(&path))
    }

    fn files_with_extension<'a>(
        &'a self,
        extension: &str,
    ) -> Box<dyn Iterator<Item = String> + 'a> {
        let extension = extension.to_owned();
        self.matching(move |file| has_extension(file, &[&extension]))
    }

    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        (self.files.iter())
            .find(|(file, _)| file == path)
            .and_then(|(_, content)| content.clone())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_lists_only_the_files_directly_in_it_and_both_spellings_name_the_root() {
        let repository = MemoryRepository::of_paths(["a.go", "src/b.go", "src/deep/c.go"]);

        assert_eq!(
            repository.files_in_dir("src").collect::<Vec<_>>(),
            ["src/b.go"]
        );
        assert_eq!(repository.files_in_dir(".").collect::<Vec<_>>(), ["a.go"]);
        assert_eq!(repository.files_in_dir("").collect::<Vec<_>>(), ["a.go"]);
    }

    #[test]
    fn a_file_is_found_by_the_name_of_its_directory_at_any_depth() {
        let repository = MemoryRepository::of_paths([
            "kit/__init__.py",
            "lib/kit/__init__.py",
            "lib/kit/deep/__init__.py",
            "lib/toolkit/__init__.py",
            "__init__.py",
        ]);

        assert_eq!(
            repository
                .files_in_dirs_named("kit", "__init__.py")
                .collect::<Vec<_>>(),
            ["kit/__init__.py", "lib/kit/__init__.py"]
        );
        for root in [".", ""] {
            assert_eq!(
                repository.files_in_dirs_named(root, "__init__.py").count(),
                0
            );
        }
    }

    #[test]
    fn an_extension_lists_the_files_whose_name_ends_in_it_in_any_case() {
        let repository =
            MemoryRepository::of_paths(["a.dshl", "game/B.DSHL", "game/dshl", "c.dshl/d.blk"]);

        assert_eq!(
            repository.files_with_extension("dshl").collect::<Vec<_>>(),
            ["a.dshl", "game/B.DSHL"]
        );
    }

    #[test]
    fn a_path_compared_without_case_finds_each_file_that_differs_only_in_ascii_case() {
        let repository = MemoryRepository::of_paths(["UI/Hud.nut", "ui/hud.nut", "ui/other.nut"]);

        assert_eq!(
            repository
                .files_ignoring_case("ui/HUD.nut")
                .collect::<Vec<_>>(),
            ["UI/Hud.nut", "ui/hud.nut"]
        );
    }

    #[test]
    fn a_name_compared_without_case_finds_each_file_whose_last_component_differs_only_in_ascii_case()
     {
        let repository =
            MemoryRepository::of_paths(["Math/SSE2NEON.h", "inc/sse2neon.h", "sse2neon/other.h"]);

        assert_eq!(
            repository
                .files_named_ignoring_case("Sse2Neon.h")
                .collect::<Vec<_>>(),
            ["Math/SSE2NEON.h", "inc/sse2neon.h"]
        );
        let outside_ascii = MemoryRepository::of_paths(["inc/Ä.h", "inc/ä.h"]);
        assert_eq!(
            outside_ascii
                .files_named_ignoring_case("ä.h")
                .collect::<Vec<_>>(),
            ["inc/ä.h"],
            "a byte outside ASCII matches only itself"
        );
    }

    #[test]
    fn a_file_without_content_and_a_missing_one_both_fail_to_read() {
        let repository = MemoryRepository::of_paths(["Cargo.toml"]);

        assert!(repository.contains("Cargo.toml"));
        assert_eq!(
            repository.read("Cargo.toml").map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound)
        );
        assert_eq!(
            repository.read("absent.toml").map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound)
        );
    }
}
