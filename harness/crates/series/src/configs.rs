//! The configuration edits of the series: one lane for each kind of configuration the trees hold, each lane a run of
//! steps that one batch carries apiece, each step the lane's file as a function of its original bytes and the round.
//! A step that restores a file writes the original bytes back.

use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::Path;

/// One kind of configuration, named by the file it lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    PackageJson,
    Tsconfig,
    Sqconfig,
    Blk,
    GoMod,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::PackageJson,
        Self::Tsconfig,
        Self::Sqconfig,
        Self::Blk,
        Self::GoMod,
    ];

    pub const fn file(self) -> &'static str {
        match self {
            Self::PackageJson => "package.json",
            Self::Tsconfig => "tsconfig.json",
            Self::Sqconfig => ".sqconfig",
            Self::Blk => "settings.blk",
            Self::GoMod => "go.mod",
        }
    }

    /// The name of a language of the family that reads this configuration.
    const fn language(self) -> &'static str {
        match self {
            Self::PackageJson | Self::Tsconfig => "typescript",
            Self::Sqconfig => "quirrel",
            Self::Blk => "blk",
            Self::GoMod => "go",
        }
    }

    pub const fn steps(self) -> &'static [&'static str] {
        match self {
            Self::PackageJson => &["dependency-bump", "name-change"],
            Self::Tsconfig => &["paths-added", "paths-removed"],
            Self::Sqconfig => &["mount-added", "mount-removed"],
            Self::Blk => &["mount-added", "mount-removed", "outside-edit"],
            Self::GoMod => &[
                "require-bump",
                "replace-added",
                "replace-removed",
                "module-changed",
                "module-restored",
            ],
        }
    }

    pub fn named(file: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.file() == file)
    }
}

/// A language's name and the name of its family, as `Engine::languages` answers them.
pub type Languages<'l> = [(&'l str, &'l str)];

/// A kind's files in the tree and the family that reads them.
struct Lane {
    kind: Kind,
    /// The files the lane edits, each with its original text. The first takes every step of its kind; a `go.mod`
    /// lane's others are the modules whose `module` line changes and is restored.
    files: Vec<(String, String)>,
    family: String,
    /// What `EngineRefresh::reconfigured` may call the family: its name and the name of each language in it.
    names: Vec<String>,
}

/// What one step wrote.
pub struct Applied {
    pub kind: Kind,
    pub step: &'static str,
    pub paths: Vec<String>,
    pub family: String,
    names: Vec<String>,
}

impl Applied {
    /// Whether `reconfigured` names the family.
    pub fn reconfigures(&self, reconfigured: &[String]) -> bool {
        reconfigured.iter().any(|name| self.names.contains(name))
    }

    /// What `reconfigured` names beside the family.
    pub fn others<'r>(&self, reconfigured: &'r [String]) -> Vec<&'r str> {
        let own = |name: &&str| self.names.iter().any(|own| own == name);
        reconfigured
            .iter()
            .map(String::as_str)
            .filter(|name| !own(name))
            .collect()
    }
}

/// The lanes a tree has, and the order their steps take through a round's batches.
pub struct Schedule {
    lanes: Vec<Lane>,
    order: Vec<(usize, usize)>,
}

impl Schedule {
    /// The lanes of `kinds` that the files `paths` of the tree at `root` can carry, and for each kind left out the
    /// reason.
    pub fn find(
        paths: &[String],
        root: &Path,
        kinds: &[Kind],
        languages: &Languages<'_>,
    ) -> (Self, Vec<(Kind, String)>) {
        let mut schedule = Self {
            lanes: Vec::new(),
            order: Vec::new(),
        };
        let mut left_out = Vec::new();
        for &kind in kinds {
            match Lane::new(kind, paths, root, languages) {
                Ok(lane) => {
                    let at = schedule.lanes.len();
                    schedule.order.extend((0..lane.step_count()).map(|step| (at, step)));
                    schedule.lanes.push(lane);
                }
                Err(reason) => left_out.push((kind, reason)),
            }
        }
        (schedule, left_out)
    }

    /// The steps one round takes.
    pub const fn len(&self) -> usize {
        self.order.len()
    }

    /// The lane and step of `batch` of `batches` in `round`: the steps keep their order and take one batch each, and
    /// each pair of rounds starts them one batch later, while they fit. A pair's two rounds put a step in the same
    /// batch, whose mode the second flips, so a step meets both modes within any two rounds.
    fn at(&self, round: usize, batch: usize, batches: usize) -> Option<(usize, usize)> {
        let shift = round / 2 % (batches - self.len() + 1);
        self.order.get(batch.checked_sub(shift)?).copied()
    }

    /// Writes the step `batch` of `batches` carries in `round` under `root`; `None` for a batch with no step.
    ///
    /// # Panics
    ///
    /// Panics when the step would leave a file as it is, or when `root` cannot be read or written.
    pub fn apply(&self, root: &Path, round: usize, batch: usize, batches: usize) -> Option<Applied> {
        let (at, step) = self.at(round, batch, batches)?;
        let lane = &self.lanes[at];
        let mut paths = Vec::new();
        for (path, text) in lane.changes(step, round) {
            let native = root.join(path);
            let before = fs::read_to_string(&native).expect("read the configuration");
            assert!(
                before != text,
                "{} {} left {path} as it is",
                lane.kind.file(),
                lane.kind.steps()[step]
            );
            fs::write(&native, text).expect("write the configuration");
            paths.push(path.to_owned());
        }
        Some(Applied {
            kind: lane.kind,
            step: lane.kind.steps()[step],
            paths,
            family: lane.family.clone(),
            names: lane.names.clone(),
        })
    }

    /// Prints each step of each round with the batch it lands in, and the files it edits.
    pub fn print(&self, rounds: usize, batches: usize, mode: impl Fn(usize, usize) -> &'static str) {
        for round in 0..rounds {
            for batch in 0..batches {
                let Some((at, step)) = self.at(round, batch, batches) else {
                    continue;
                };
                let lane = &self.lanes[at];
                let files: Vec<&str> = lane.changes(step, round).into_iter().map(|(path, _)| path).collect();
                eprintln!(
                    "SCHEDULE round={round} batch={batch} mode={} kind={} step={} family={} files={files:?}",
                    mode(round, batch),
                    lane.kind.file(),
                    lane.kind.steps()[step],
                    lane.family,
                );
            }
        }
    }

    /// Prints what each step of `round` changes in each file it writes, as the lines it takes out and puts in of the
    /// file as the step before left it.
    pub fn show(&self, round: usize) {
        let mut current: HashMap<String, String> = (self.lanes.iter())
            .flat_map(|lane| lane.files.iter().cloned())
            .collect();
        for &(at, step) in &self.order {
            let lane = &self.lanes[at];
            for (path, text) in lane.changes(step, round) {
                eprintln!(
                    "STEP kind={} step={} path={path}",
                    lane.kind.file(),
                    lane.kind.steps()[step]
                );
                show_difference(&current[path], &text);
                current.insert(path.to_owned(), text);
            }
        }
    }
}

/// Prints the lines of `before` and of `after` between their common first and last lines.
fn show_difference(before: &str, after: &str) {
    let (before, after): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let first = before.iter().zip(&after).take_while(|(old, new)| old == new).count();
    let last = (before[first..].iter().rev().zip(after[first..].iter().rev()))
        .take_while(|(old, new)| old == new)
        .count();
    if before == after {
        eprintln!("  (the original)");
    }
    let shorten = |line: &str| line.chars().take(150).collect::<String>();
    for line in &before[first..before.len() - last] {
        eprintln!("  - {}", shorten(line));
    }
    for line in &after[first..after.len() - last] {
        eprintln!("  + {}", shorten(line));
    }
}

const GO_REPLACE: &str = "replace github.com/kartta-series/dep => ./kartta-series-dep";
const SQ_MOUNT: &str = "mount = %kartta_series=./kartta_series";

impl Lane {
    fn new(kind: Kind, paths: &[String], root: &Path, languages: &Languages<'_>) -> Result<Self, String> {
        let family = (languages.iter())
            .find(|(name, _)| *name == kind.language())
            .map(|&(_, family)| family)
            .ok_or_else(|| format!("the engine has no language {}", kind.language()))?;
        let own = languages.iter().filter(|(_, own)| *own == family);
        Ok(Self {
            kind,
            files: files_of(kind, paths, root)?,
            family: family.to_owned(),
            names: own
                .map(|&(name, _)| name.to_owned())
                .chain([family.to_owned()])
                .collect(),
        })
    }

    const fn step_count(&self) -> usize {
        if matches!(self.kind, Kind::GoMod) && self.files.len() == 1 {
            3
        } else {
            self.kind.steps().len()
        }
    }

    /// What `step` writes in `round`: each file's path and its whole new text.
    fn changes(&self, step: usize, round: usize) -> Vec<(&str, String)> {
        const CHOSEN: &str = "a file is chosen for the edits it takes";
        let serial = round + 1;
        let (path, original) = (self.files[0].0.as_str(), self.files[0].1.as_str());
        let one = |text: Option<String>| vec![(path, text.expect(CHOSEN))];
        let modules = |edit: fn(&str) -> Option<String>| {
            (self.files[1..].iter())
                .map(|(path, text)| (path.as_str(), edit(text).expect(CHOSEN)))
                .collect::<Vec<_>>()
        };
        match (self.kind, step) {
            (Kind::PackageJson, 0) => one(bump_dependency(original, serial)),
            (Kind::PackageJson, 1) => one(bump_dependency(original, serial).and_then(|text| rename(&text, serial))),
            (Kind::Tsconfig, 0) => one(with_alias(original)),
            (Kind::Sqconfig, 0) => one(Some(append_line(original, SQ_MOUNT))),
            (Kind::Blk, 0) => one(with_mount(original)),
            (Kind::Blk, 2) => one(Some(append_line(original, &format!("kartta_series:i={serial}")))),
            (Kind::Tsconfig | Kind::Sqconfig | Kind::Blk, 1) => one(Some(original.to_owned())),
            (Kind::GoMod, 0 | 2) => one(bump_require(original, serial)),
            (Kind::GoMod, 1) => one(bump_require(original, serial).map(|text| append_line(&text, GO_REPLACE))),
            (Kind::GoMod, 3) => modules(module_changed),
            (Kind::GoMod, 4) => modules(|text| Some(text.to_owned())),
            _ => unreachable!("{} has no step {step}", self.kind.file()),
        }
    }
}

/// The files a lane of `kind` edits in the tree at `root`, among `paths`: the shallowest that takes the edits, and for
/// `go.mod` the modules after it, those under `ext/` when there are any. Or why there are none.
fn files_of(kind: Kind, paths: &[String], root: &Path) -> Result<Vec<(String, String)>, String> {
    let mut named: Vec<&String> = paths
        .iter()
        .filter(|path| path.rsplit('/').next() == Some(kind.file()) && !vendored(path))
        .collect();
    named.sort_by_key(|path| (path.matches('/').count(), (*path).clone()));
    let mut named: Vec<(String, String)> = (named.into_iter())
        .filter_map(|path| Some((path.clone(), fs::read_to_string(root.join(path)).ok()?)))
        .collect();
    let suits: fn(&str) -> bool = match kind {
        Kind::PackageJson => |text| bump_dependency(text, 1).is_some() && rename(text, 1).is_some(),
        Kind::Tsconfig => |text| with_alias(text).is_some(),
        Kind::Sqconfig => |_| true,
        Kind::Blk => |text| with_mount(text).is_some(),
        Kind::GoMod => |text| bump_require(text, 1).is_some(),
    };
    let prefers: fn(&str) -> bool = if kind == Kind::Tsconfig { has_paths } else { |_| true };
    let chosen = (named.iter().position(|(_, text)| suits(text) && prefers(text)))
        .or_else(|| named.iter().position(|(_, text)| suits(text)))
        .ok_or_else(|| {
            format!(
                "none of the {} {} files outside vendor and node_modules takes the edits",
                named.len(),
                kind.file()
            )
        })?;
    let first = named.remove(chosen);
    if kind != Kind::GoMod {
        return Ok(vec![first]);
    }
    named.retain(|(_, text)| module_changed(text).is_some());
    let under_ext: Vec<(String, String)> = named
        .iter()
        .filter(|(path, _)| path.starts_with("ext/"))
        .cloned()
        .collect();
    let modules = if under_ext.is_empty() { named } else { under_ext };
    Ok(std::iter::once(first).chain(modules).collect())
}

fn vendored(path: &str) -> bool {
    path.split('/').any(|part| part == "vendor" || part == "node_modules")
}

// --- JSON and JSONC --------------------------------------------------------------------------------------------------

/// A string of a JSON text: the bytes between its quotes, how deeply it is nested, and whether it is a member's name.
struct Str {
    contents: Range<usize>,
    depth: usize,
    key: bool,
}

impl Str {
    fn is_key(&self, text: &str, depth: usize, name: &str) -> bool {
        self.key && self.depth == depth && &text[self.contents.clone()] == name
    }
}

/// The strings of a JSON text that may hold `//` and `/* */` comments, in order.
/// Where the `//` or `/* */` comment that starts at `at` ends, when one starts there.
fn comment_end(text: &str, at: usize) -> Option<usize> {
    let rest = text.as_bytes().get(at..)?;
    match rest {
        [b'/', b'/', ..] => Some(at + text[at..].find('\n').unwrap_or(rest.len())),
        [b'/', b'*', ..] => Some(at + text[at..].find("*/").map_or(rest.len(), |end| end + 2)),
        _ => None,
    }
}

/// The offset just past the root object's `{`, past any comment before it.
fn root_open(text: &str) -> Option<usize> {
    let mut at = 0;
    while at < text.len() {
        if let Some(end) = comment_end(text, at) {
            at = end;
        } else if text.as_bytes()[at] == b'{' {
            return Some(at + 1);
        } else {
            at += 1;
        }
    }
    None
}

fn strings(text: &str) -> Vec<Str> {
    let bytes = text.as_bytes();
    let (mut found, mut at, mut depth) = (Vec::new(), 0, 0_usize);
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                let start = at + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                let end = end.min(bytes.len());
                let key = text[(end + 1).min(bytes.len())..].trim_start().starts_with(':');
                found.push(Str {
                    contents: start..end,
                    depth,
                    key,
                });
                at = end + 1;
            }
            b'/' => match comment_end(text, at) {
                Some(end) => at = end,
                None => at += 1,
            },
            b'{' | b'[' => {
                depth += 1;
                at += 1;
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                at += 1;
            }
            _ => at += 1,
        }
    }
    found
}

/// The contents of the string that is the value of the member `strs[key]` names, when the value is a string.
fn value_of(text: &str, strs: &[Str], key: usize) -> Option<Range<usize>> {
    let (name, value) = (strs.get(key)?, strs.get(key + 1)?);
    let between = text.get(name.contents.end + 1..value.contents.start.checked_sub(1)?)?;
    (name.key && !value.key && value.depth == name.depth && between.trim() == ":").then(|| value.contents.clone())
}

/// The offset just past the `{` that the value of the member `name` opens.
fn opening_after(text: &str, name: &Str) -> Option<usize> {
    let value = text
        .get(name.contents.end + 1..)?
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    value.starts_with('{').then(|| text.len() - value.len() + 1)
}

fn spliced(text: &str, at: Range<usize>, with: &str) -> String {
    format!("{}{with}{}", &text[..at.start], &text[at.end..])
}

/// A version `major.minor.patch...` as a function of the number of patch versions to add.
fn raise_patch(version: &str) -> Option<impl Fn(usize) -> String + '_> {
    let mut parts = version.splitn(3, '.');
    let (major, minor, rest) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = rest.find(|digit: char| !digit.is_ascii_digit()).unwrap_or(rest.len());
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let patch: usize = rest[..digits].parse().ok()?;
    (numeric(major) && numeric(minor))
        .then_some(move |by: usize| format!("{major}.{minor}.{}{}", patch + by, &rest[digits..]))
}

const SECTIONS: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "optionalDependencies",
];

/// `text` with the first dependency whose version reads `major.minor.patch` raised `serial` patch versions.
fn bump_dependency(text: &str, serial: usize) -> Option<String> {
    let strs = strings(text);
    for (section, name) in strs.iter().enumerate() {
        if !SECTIONS.iter().any(|sections| name.is_key(text, 1, sections)) {
            continue;
        }
        for version in (section + 1..strs.len()).take_while(|&at| strs[at].depth >= 2) {
            let Some(range) = value_of(text, &strs, version - 1).filter(|_| strs[version].depth == 2) else {
                continue;
            };
            let current = &text[range.clone()];
            let number = current.trim_start_matches(['^', '~']);
            if let Some(raised) = raise_patch(number) {
                return Some(spliced(
                    text,
                    range,
                    &format!("{}{}", &current[..current.len() - number.len()], raised(serial)),
                ));
            }
        }
    }
    None
}

/// `text` with `-series<serial>` after its own `name`.
fn rename(text: &str, serial: usize) -> Option<String> {
    let strs = strings(text);
    let name = strs.iter().position(|name| name.is_key(text, 1, "name"))?;
    let value = value_of(text, &strs, name)?;
    Some(spliced(text, value.end..value.end, &format!("-series{serial}")))
}

const ALIAS: &str = r#""@kartta-series/*": ["./kartta-series/*"],"#;

fn has_paths(text: &str) -> bool {
    strings(text).iter().any(|name| name.is_key(text, 2, "paths"))
}

/// `text` with an alias in its `paths`, or in a `paths` made in its `compilerOptions`, or in a `compilerOptions` made
/// in the object it opens with.
fn with_alias(text: &str) -> Option<String> {
    let strs = strings(text);
    let inside = |depth: usize, name: &str| {
        strs.iter()
            .find(|candidate| candidate.is_key(text, depth, name))
            .and_then(|found| opening_after(text, found))
    };
    if let Some(at) = inside(2, "paths") {
        return Some(spliced(text, at..at, &format!(" {ALIAS}")));
    }
    let paths = format!(r#" "paths": {{ {ALIAS} }},"#);
    if let Some(at) = inside(1, "compilerOptions") {
        return Some(spliced(text, at..at, &paths));
    }
    let at = root_open(text)?;
    Some(spliced(text, at..at, &format!(r#" "compilerOptions": {{{paths} }},"#)))
}

// --- text configurations ---------------------------------------------------------------------------------------------

fn append_line(text: &str, line: &str) -> String {
    let separator = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{text}{separator}{line}\n")
}

/// `text` with a block opening the first `mountPoints` block that no `//` comments out.
fn with_mount(text: &str) -> Option<String> {
    text.match_indices("mountPoints").find_map(|(at, name)| {
        let line = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
        let after = at + name.len();
        let open = after + (text[after..].len() - text[after..].trim_start().len());
        (!text[line..at].contains("//") && text[open..].starts_with('{')).then(|| {
            spliced(
                text,
                open + 1..open + 1,
                "\n  \"%kartta_series\" { forSource:t=\"../kartta_series\"; }",
            )
        })
    })
}

/// `text` with the version of its first direct requirement, or else of its first requirement, raised `serial` patch
/// versions.
fn bump_require(text: &str, serial: usize) -> Option<String> {
    let mut in_block = false;
    let mut found: Vec<(Range<usize>, String, bool)> = Vec::new();
    for line in text.split_inclusive('\n') {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let version = match fields.as_slice() {
            ["require", "(", ..] => {
                in_block = true;
                continue;
            }
            [")", ..] => {
                in_block = false;
                continue;
            }
            ["require", _, version, ..] => version,
            [_, version, ..] if in_block => version,
            _ => continue,
        };
        let Some(number) = version.strip_prefix('v') else {
            continue;
        };
        if let Some(raised) = raise_patch(number) {
            let start = offset_in(text, number);
            found.push((
                start..start + number.len(),
                raised(serial),
                fields.contains(&"indirect"),
            ));
        }
    }
    let (at, raised, _) = found
        .iter()
        .find(|(_, _, indirect)| !indirect)
        .or_else(|| found.first())?;
    Some(spliced(text, at.clone(), raised))
}

fn offset_in(whole: &str, part: &str) -> usize {
    part.as_ptr() as usize - whole.as_ptr() as usize
}

/// `text` with `-series` after the path on its `module` line.
fn module_changed(text: &str) -> Option<String> {
    let line = text
        .split_inclusive('\n')
        .find(|line| line.trim_start().starts_with("module "))?;
    let fields = line.trim_start().strip_prefix("module ")?;
    let path = fields.split_whitespace().next().filter(|path| !path.starts_with('"'))?;
    let end = offset_in(text, path) + path.len();
    Some(spliced(text, end..end, "-series"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE: &str = r#"{
  "name": "ui",
  "scripts": { "dev": "next dev" },
  "dependencies": {
    "@scope/local": "workspace:*",
    "next": "13.3.0",
    "react": "^18.2.0"
  },
  "devDependencies": { "eslint": "8.38.0" }
}
"#;

    #[test]
    fn a_dependency_bump_raises_the_first_version_that_reads_as_one() {
        assert_eq!(bump_dependency(PACKAGE, 2), Some(PACKAGE.replace("13.3.0", "13.3.2")));
    }

    #[test]
    fn a_dependency_bump_keeps_the_range_prefix() {
        let text = r#"{ "dependencies": { "react": "~18.2.0-rc.1" } }"#;

        assert_eq!(bump_dependency(text, 1), Some(text.replace("18.2.0", "18.2.1")));
    }

    #[test]
    fn a_dependency_bump_reads_no_member_of_another_object() {
        assert_eq!(
            bump_dependency(r#"{ "scripts": { "build": "1.2.3" }, "dependencies": [ "1.2.3" ] }"#, 1),
            None
        );
        assert_eq!(
            bump_dependency(r#"{ "dependencies": { "a": { "version": "1.2.3" } } }"#, 1),
            None
        );
    }

    #[test]
    fn a_rename_changes_the_name_of_the_package_alone() {
        let text = r#"{ "contributes": { "name": "x" }, "name": "ui", "version": "1.0.0" }"#;

        assert_eq!(rename(text, 3), Some(text.replace(r#""ui""#, r#""ui-series3""#)));
        assert_eq!(rename(r#"{ "version": "1.0.0" }"#, 1), None);
    }

    #[test]
    fn an_alias_joins_the_paths_a_tsconfig_has() {
        let text = r#"{
  // paths { "x"
  "compilerOptions": {
    "paths": {
      "@/*": ["./src/*"],
    }
  }
}
"#;

        let added = with_alias(text).expect("an alias");

        assert!(has_paths(text) && has_paths(&added));
        assert_eq!(added, text.replace("\"paths\": {", &format!("\"paths\": {{ {ALIAS}")));
    }

    #[test]
    fn an_alias_makes_the_paths_a_tsconfig_lacks() {
        let with_options = r#"{ "compilerOptions": { "strict": true } }"#;
        let without = r#"{ "include": ["src"] }"#;

        let added = with_alias(with_options).expect("an alias");
        assert!(has_paths(&added) && added.contains(r#""strict": true"#));
        let added = with_alias(without).expect("an alias");
        assert!(has_paths(&added) && added.contains(r#""include""#));
        let commented = "/* { */ // {\n{ \"include\": [\"src\"] }";
        let added = with_alias(commented).expect("an alias");
        assert!(has_paths(&added) && added.starts_with("/* { */ // {\n{ \"compilerOptions\""));
        assert_eq!(with_alias("// nothing"), None);
    }

    #[test]
    fn a_mount_joins_the_block_a_settings_file_has() {
        let text = "mountPoints {\n  \"%darg\"{ forSource:t=\"..\\..\"; }\n}\ndrawFps:b=no\n";

        let added = with_mount(text).expect("a mount");

        let mount = "\n  \"%kartta_series\" { forSource:t=\"../kartta_series\"; }";
        assert_eq!(added, text.replace("mountPoints {", &format!("mountPoints {{{mount}")));
        assert_eq!(with_mount("// mountPoints {\n}\n"), None);
        assert_eq!(with_mount("drawFps:b=no\n"), None);
    }

    #[test]
    fn a_line_appended_starts_on_a_line_of_its_own() {
        assert_eq!(append_line("a", "b"), "a\nb\n");
        assert_eq!(append_line("a\n", "b"), "a\nb\n");
        assert_eq!(append_line("", "b"), "b\n");
    }

    #[test]
    fn a_requirement_bump_raises_the_first_direct_version() {
        let block = "module m\n\ngo 1.22\n\nrequire (\n\ta.b/c v1.0.0 // indirect\n\td.e/f v1.4.5-0.20260825-abc\n)\n";
        let single = "module m\nrequire a.b/c v2.0.9 // indirect\n";

        assert_eq!(bump_require(block, 1), Some(block.replace("v1.4.5-0", "v1.4.6-0")));
        assert_eq!(bump_require(single, 1), Some(single.replace("v2.0.9", "v2.0.10")));
        assert_eq!(bump_require("module m\n\ngo 1.18\n", 1), None);
    }

    #[test]
    fn a_module_change_suffixes_the_module_path() {
        let text = "module a.b/c // note\n\ngo 1.18\n";

        assert_eq!(module_changed(text), Some(text.replace("a.b/c", "a.b/c-series")));
        assert_eq!(module_changed("module \"a.b/c\"\n"), None);
        assert_eq!(module_changed("go 1.18\n"), None);
    }

    #[test]
    fn a_vendored_path_has_a_vendor_or_node_modules_component() {
        assert!(vendored("vendor/x/go.mod") && vendored("a/node_modules/b/package.json"));
        assert!(!vendored("a/vendors/go.mod"));
    }
}
