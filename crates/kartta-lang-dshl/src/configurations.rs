use std::collections::{BTreeSet, HashMap};
use std::iter;

use kartta_lang::Repository;
use kartta_lang::path::{dir, forward_slashes, has_extension, join};
use kartta_lang::tree::{self, named_child_nodes, text};
use tree_sitter::Node;

/// The directories each shader build configuration of `repository` has the compiler search, in the order it searches
/// them, once for the configurations that search the same.
///
/// A configuration is a `.blk` file that states such a directory and lies in a directory above a DSHL file.
pub(crate) fn searched_dirs(repository: &dyn Repository) -> BTreeSet<Vec<String>> {
    let mut above_shaders = BTreeSet::new();
    for shader in repository.files_with_extension("dshl") {
        let mut above = dir(&shader);
        while above_shaders.insert(above.to_owned()) {
            above = dir(above);
        }
    }

    let mut files = Files {
        repository,
        read: HashMap::new(),
    };
    above_shaders
        .iter()
        .flat_map(|dir| repository.files_in_dir(dir))
        .filter(|path| has_extension(path, &["blk"]))
        .filter_map(|path| {
            let mut configuration = Configuration::default();
            configuration.paste(&mut files, &path, false);
            configuration.searched_from(dir(&path))
        })
        .collect()
}

struct Files<'r> {
    repository: &'r dyn Repository,
    read: HashMap<String, Vec<Statement>>,
}

struct Statement {
    kind: Kind,
    path: String,
    in_source: bool,
}

#[derive(Clone, Copy)]
enum Kind {
    Include,
    MountPoint,
    IncDir,
    IncludePath,
}

impl Files<'_> {
    fn statements(&self, path: &str) -> Vec<Statement> {
        let mut statements = Vec::new();
        if let Ok(content) = self.repository.read(path)
            && let Some(tree) = tree::parse(&tree_sitter_blk::LANGUAGE.into(), &content)
        {
            read_block(tree.root_node(), &content, false, &mut statements);
        }
        statements
    }
}

fn read_block(block: Node<'_>, content: &[u8], in_source: bool, statements: &mut Vec<Statement>) {
    for node in named_child_nodes(block) {
        let field = |name| {
            let written = text(node.child_by_field_name(name)?, content);
            let written = written.trim().trim_matches(['"', '\'']);
            Some(forward_slashes(written).into_owned())
        };
        let kind = match (node.kind(), field("name").as_deref()) {
            ("include", _) => Kind::Include,
            ("parameter", Some("mountPoint")) => Kind::MountPoint,
            ("parameter", Some("incDir")) => Kind::IncDir,
            ("parameter", Some("includePath")) => Kind::IncludePath,
            ("block", Some("source")) if !in_source => {
                read_block(node, content, true, statements);
                continue;
            }
            _ => continue,
        };
        statements.extend(
            field("file")
                .or_else(|| field("value"))
                .map(|path| Statement {
                    kind,
                    path,
                    in_source,
                }),
        );
    }
}

/// What a configuration states with the files it includes.
#[derive(Default)]
struct Configuration {
    mount_points: Vec<String>,
    inc_dirs: Vec<String>,
    include_paths: Vec<String>,
}

impl Configuration {
    // constraint: an include pastes its file's statements in place (`blk_parser.cpp:1467-1580`), and the shader
    // compiler reads `mountPoint` and `incDir` at the root and `includePath` in `source` (`main.cpp:1695-1725`)
    fn paste(&mut self, files: &mut Files<'_>, path: &str, in_source: bool) {
        let statements = files
            .read
            .insert(path.to_owned(), Vec::new())
            .unwrap_or_else(|| files.statements(path));
        for statement in &statements {
            let in_source = in_source || statement.in_source;
            match (statement.kind, in_source) {
                (Kind::Include, _) => join(dir(path), &statement.path)
                    .iter()
                    .for_each(|included| self.paste(files, included, in_source)),
                (Kind::MountPoint, false) => self.mount_points.push(statement.path.clone()),
                (Kind::IncDir, false) => self.inc_dirs.push(statement.path.clone()),
                (Kind::IncludePath, true) => self.include_paths.push(statement.path.clone()),
                _ => {}
            }
        }
        files.read.insert(path.to_owned(), statements);
    }

    // constraint: the shader compiler searches its working directory, where the configuration it is handed lies, then
    // each directory the configuration states, all of them below the working directory and then below each mount point
    // (`main.cpp:1696-1745`)
    fn searched_from(self, working_dir: &str) -> Option<Vec<String>> {
        let stated = [self.inc_dirs, self.include_paths].concat();
        if stated.is_empty() {
            return None;
        }

        let searched = iter::once(".")
            .chain(self.mount_points.iter().map(String::as_str))
            .flat_map(|mount_point| {
                iter::once(".")
                    .chain(stated.iter().map(String::as_str))
                    .map(move |stated_dir| format!("{mount_point}/{stated_dir}"))
            })
            .filter_map(|searched| join(working_dir, &searched))
            .collect();
        Some(searched)
    }
}
