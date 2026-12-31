//! What git itself states about the repository a checkout belongs to: the gitfile a linked worktree's `.git` is, and
//! the `commondir` its git directory holds (`gitrepository-layout(5)`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::rules::DOT_GIT;
use crate::tracked::Tracked;

const GITFILE_PREFIX: &str = "gitdir: ";
const COMMONDIR: &str = "commondir";

/// What a walk learned of the checkout its root is in, which the index keeps.
#[derive(Debug, Clone, Default)]
pub(crate) struct Checkout {
    /// The linked worktrees of the root's repository the index holds empty.
    pub(crate) worktrees: Vec<Box<str>>,
    /// The directories an ignore rule hides that the index holds for the tracked files below them.
    pub(crate) ignored_dirs: Vec<Box<str>>,
    /// The files git tracks, once a walk met an entry a rule hides.
    pub(crate) tracked: Option<Arc<Tracked>>,
}

/// The `.git` of the repository `dir` belongs to: the nearest one, in `dir` or a directory above it on `dir`'s
/// filesystem, one `stat` and one `lstat` a directory. `None` where no such directory holds one.
// constraint: git's discovery stops at the first directory, going up, whose `.git` is a gitfile or a directory (git
// v2.56.1 `setup.c:1626-1662`)
pub(crate) fn enclosing_dot_git(dir: &Path) -> Option<PathBuf> {
    discovery_dirs(dir)
        .map(|dir| dir.join(DOT_GIT))
        .find(|dot_git| fs::symlink_metadata(dot_git).is_ok())
}

/// `dir` and the directories above it up to the last on `dir`'s filesystem, where git's discovery stops.
// constraint: git's discovery stops before the first directory, going up, on another device than the one it started
// in, unless `GIT_DISCOVERY_ACROSS_FILESYSTEM` is set (git v2.56.1 `setup.c:1623-1625`, `:1720-1722`)
fn discovery_dirs(dir: &Path) -> impl Iterator<Item = &Path> {
    let start = device(dir);
    dir.ancestors()
        .take_while(move |above| device(above) == start)
}

#[cfg(unix)]
fn device(dir: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;

    fs::metadata(dir).ok().map(|metadata| metadata.dev())
}

// constraint: git for Windows gives every path the device 0, so its discovery crosses every mount (git v2.56.1
// `compat/mingw.c:1275`, `:1324`)
#[cfg(not(unix))]
const fn device(_dir: &Path) -> Option<u64> {
    None
}

/// The git directory of the checkout whose `.git` is `dot_git`: that directory itself, or the one its gitfile names.
/// `None` where `dot_git` is neither a directory, itself or through a link, nor a gitfile.
pub(crate) fn git_dir(dot_git: &Path) -> Option<PathBuf> {
    gitfile_target(dot_git).or_else(|| dot_git.is_dir().then(|| dot_git.to_path_buf()))
}

/// The common git directory of the repository whose checkout's `.git` is `dot_git`, canonical: its git directory,
/// unless that holds a `commondir`, whose directory it is then. `None` where `dot_git` has no git directory, or names
/// a path that does not resolve.
pub(crate) fn common_dir(dot_git: &Path) -> Option<PathBuf> {
    let git_dir = git_dir(dot_git)?;
    let common = trimmed_text(&git_dir.join(COMMONDIR))
        .map_or_else(|| git_dir.clone(), |common| git_dir.join(common));

    fs::canonicalize(common).ok()
}

/// The common git directory, canonical, of the linked worktree whose `.git` is `dot_git`: `None` unless `dot_git` is a
/// gitfile and the git directory it names holds a `commondir` that resolves.
pub(crate) fn linked_common_dir(dot_git: &Path) -> Option<PathBuf> {
    let git_dir = gitfile_target(dot_git)?;
    let common = trimmed_text(&git_dir.join(COMMONDIR))?;

    fs::canonicalize(git_dir.join(common)).ok()
}

// constraint: git reads a gitfile whole, takes what follows `gitdir: ` up to the line ends it strips, and resolves a
// relative path against the directory holding the file (git v2.56.1 `setup.c:975`, `:1045-1055`)
fn gitfile_target(dot_git: &Path) -> Option<PathBuf> {
    let text = trimmed_text(dot_git)?;
    let target = text.strip_prefix(GITFILE_PREFIX)?;

    Some(dot_git.parent()?.join(target))
}

// constraint: git strips every trailing `\n` and `\r` of a gitfile and of a `commondir`, and refuses one left empty
// (git v2.56.1 `setup.c:331-333`, `:1049-1053`)
fn trimmed_text(path: &Path) -> Option<String> {
    let mut text = fs::read_to_string(path).ok()?;
    let kept = text.trim_end_matches(['\n', '\r']).len();
    text.truncate(kept);

    (!text.is_empty()).then_some(text)
}

#[cfg(all(test, unix))]
mod tests {
    use std::assert_matches;

    use super::*;

    #[test]
    fn the_look_for_a_repository_stops_at_the_mount_point_of_the_directory_it_starts_in() {
        let dev = Path::new("/dev");

        assert_matches!(
            (device(dev), device(Path::new("/"))),
            (Some(below), Some(top)) if below != top,
            "/dev is a filesystem of its own"
        );
        assert_eq!(discovery_dirs(dev).collect::<Vec<_>>(), [dev]);
    }
}
