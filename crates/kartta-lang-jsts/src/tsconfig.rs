use std::cmp::Reverse;
use std::slice;

use kartta_lang::Repository;
use kartta_lang::path::{child, forward_slashes, join};
use serde_json::Value;

use crate::config::{self, Aliases, PathsTarget, ScopedAliases, config_dir, is_json};

/// The aliases of every `tsconfig.json` and `jsconfig.json` and the bundler aliases, the most nested first, where a
/// `tsconfig.json` comes before a `jsconfig.json` of its directory and either before a bundler alias of it.
pub(crate) fn alias_configs(
    repository: &dyn Repository,
    bundler_aliases: Vec<ScopedAliases<PathsTarget>>,
) -> Vec<ScopedAliases<PathsTarget>> {
    let mut compiled: Vec<ScopedAliases<PathsTarget>> = config::named(repository, "tsconfig.json")
        .chain(config::named(repository, "jsconfig.json"))
        .filter_map(|(path, contents)| compile(&path, &contents, repository))
        .collect();
    compiled.extend(bundler_aliases);

    compiled.sort_by_key(|compiled| Reverse(compiled.dir.len()));
    compiled
}

fn compile(
    path: &str,
    contents: &str,
    repository: &dyn Repository,
) -> Option<ScopedAliases<PathsTarget>> {
    let dir = config_dir(path);
    let mut value = parse(contents)?;

    let (mut aliases, mut base_urls) = aliases_in(&mut value, path, repository).map_or_else(
        || aliases_via_references(&value, dir, repository),
        |(aliases, base_url)| (aliases, base_url.into_iter().collect()),
    );
    config::by_specificity(&mut aliases);
    aliases.dedup();
    base_urls.dedup();

    // constraint: the nearest config governs alone, so one that yields no aliases keeps an empty entry that stops the
    // lookup at it
    Some(ScopedAliases {
        dir: dir.to_owned(),
        aliases,
        base_urls,
    })
}

fn parse(contents: &str) -> Option<Value> {
    serde_json::from_str(&strip_jsonc(contents)).ok()
}

// constraint: a config that declares neither `paths` nor `baseUrl` takes those of the configs it references in its own
// directory, as the Vite scaffold splits them; a reference into a subdirectory is that subproject's
fn aliases_via_references(
    value: &Value,
    dir: &str,
    repository: &dyn Repository,
) -> (Aliases<PathsTarget>, Vec<String>) {
    let Some(references) = value.get("references").and_then(Value::as_array) else {
        return (Vec::new(), Vec::new());
    };

    let (mut merged, mut base_urls) = (Vec::new(), Vec::new());
    for reference in references
        .iter()
        .filter_map(|reference| reference.get("path")?.as_str())
    {
        if !is_json(reference) {
            continue;
        }
        let Some(target) = join(dir, reference).filter(|target| config_dir(target) == dir) else {
            continue;
        };
        let Some(mut sibling) = config::read(repository, &target).as_deref().and_then(parse) else {
            continue;
        };
        if let Some((aliases, base_url)) = aliases_in(&mut sibling, &target, repository) {
            merged.extend(aliases);
            base_urls.extend(base_url);
        }
    }
    (merged, base_urls)
}

fn aliases_in(
    config: &mut Value,
    path: &str,
    repository: &dyn Repository,
) -> Option<(Aliases<PathsTarget>, Option<String>)> {
    let dir = config_dir(path);
    let options = Options::of(config, path, repository);

    let paths = (options.paths.as_ref())
        .and_then(|(paths, declared_in)| Some((paths.as_object()?, declared_in.as_str())));
    let base_url = (options.base_url.as_ref()).and_then(|(base_url, declared_in)| {
        let PathsTarget { anchor, written } = anchored(base_url.as_str()?, Some(declared_in), dir)?;
        Some(if written.starts_with('/') {
            None
        } else {
            join(&anchor, &written)
        })
    });
    if paths.is_none() && base_url.is_none() {
        return None;
    }
    let anchor = base_url.as_ref().map_or_else(
        || paths.map(|(_, declared_in)| declared_in),
        Option::as_deref,
    );

    let mut aliases = Vec::new();
    for (pattern, targets) in paths.iter().flat_map(|(paths, _)| *paths) {
        let Some(targets) = targets.as_array() else {
            continue;
        };
        let targets: Vec<&str> = targets.iter().filter_map(Value::as_str).collect();
        if targets.is_empty() {
            continue;
        }
        let targets = (targets.iter())
            .filter_map(|target| anchored(target, anchor, dir))
            .collect();
        aliases.push((pattern.clone(), targets));
    }

    // constraint: TypeScript resolves a non-relative specifier that no `paths` pattern takes against an explicit
    // `baseUrl`, before it looks for a package; a `*` pattern takes every specifier, its targets usable or not
    let base_url = base_url
        .flatten()
        .filter(|_| !paths.is_some_and(|(paths, _)| paths.contains_key("*")));

    Some((aliases, base_url))
}

// constraint: TypeScript replaces a leading `${configDir}` with the directory of the config that governs, so such a
// path names a file even where the directory that other paths are relative to lies outside the repository
fn anchored(written: &str, relative_to: Option<&str>, governing: &str) -> Option<PathsTarget> {
    let written = forward_slashes(written);
    if let Some(rest) = written.strip_prefix("${configDir}") {
        return Some(PathsTarget {
            anchor: governing.to_owned(),
            written: format!("./{rest}"),
        });
    }
    Some(PathsTarget {
        anchor: relative_to?.to_owned(),
        written: written.into_owned(),
    })
}

/// The `paths` and `baseUrl` a config has, its own or inherited, each with the directory of the config declaring it.
#[derive(Default)]
struct Options {
    paths: Option<(Value, String)>,
    base_url: Option<(Value, String)>,
}

impl Options {
    // constraint: a config overrides each one it extends, and of a list a later one an earlier one with all it extends,
    // an option replaced whole and a `null` one unset, so the first config found to declare an option, the last of a
    // list first, gives it; a config that names no readable file loses that step alone
    fn of(config: &mut Value, path: &str, repository: &dyn Repository) -> Self {
        let mut options = Self::default();
        options.fill_from(config, config_dir(path));

        let mut unread = extended(config, config_dir(path), repository);
        let mut read = vec![path.to_owned()];
        while (options.paths.is_none() || options.base_url.is_none())
            && let Some(path) = unread.pop()
        {
            if read.contains(&path) {
                continue;
            }
            if let Some(mut config) = config::read(repository, &path).as_deref().and_then(parse) {
                options.fill_from(&mut config, config_dir(&path));
                unread.extend(extended(&config, config_dir(&path), repository));
            }
            read.push(path);
        }
        options
    }

    fn fill_from(&mut self, config: &mut Value, dir: &str) {
        let Some(declared) = config.get_mut("compilerOptions") else {
            return;
        };
        for (option, key) in [(&mut self.paths, "paths"), (&mut self.base_url, "baseUrl")] {
            if option.is_none() {
                *option = (declared.get_mut(key)).map(|value| (value.take(), dir.to_owned()));
            }
        }
    }
}

fn extended(config: &Value, dir: &str, repository: &dyn Repository) -> Vec<String> {
    let written = match config.get("extends") {
        Some(Value::Array(list)) => list.as_slice(),
        Some(one) => slice::from_ref(one),
        None => &[],
    };
    (written.iter())
        .filter_map(|written| extended_file(written.as_str()?, dir, repository))
        .collect()
}

// constraint: TypeScript reads an `extends` as a file only after `./` or `../`, by its exact name before its name with
// `.json`, and `.` and `..` as the `tsconfig.json` of that directory; any other one names a package
fn extended_file(written: &str, dir: &str, repository: &dyn Repository) -> Option<String> {
    let written = forward_slashes(written);
    if matches!(&*written, "." | "..") {
        return Some(child(&join(dir, &written)?, "tsconfig.json"));
    }
    if !written.starts_with("./") && !written.starts_with("../") {
        return None;
    }
    let path = join(dir, &written)?;
    Some(if is_json(&path) || repository.contains(&path) {
        path
    } else {
        format!("{path}.json")
    })
}

fn strip_jsonc(source: &str) -> String {
    let bytes = source.trim_start_matches('\u{feff}').as_bytes();
    let mut out = Vec::with_capacity(bytes.len());

    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        at = match byte {
            b'"' => copy_string(bytes, at, &mut out),
            b'/' if bytes.get(at + 1) == Some(&b'/') => (bytes[at..].iter())
                .position(|&byte| byte == b'\n')
                .map_or(bytes.len(), |offset| at + offset),
            b'/' if bytes.get(at + 1) == Some(&b'*') => (bytes[at + 2..].windows(2))
                .position(|pair| pair == b"*/")
                .map_or(bytes.len(), |offset| at + offset + 4),
            b',' if closes_after(bytes, at + 1) => at + 1,
            byte => {
                out.push(byte);
                at + 1
            }
        };
    }

    String::from_utf8(out).unwrap_or_default()
}

fn copy_string(bytes: &[u8], start: usize, out: &mut Vec<u8>) -> usize {
    out.push(b'"');

    let mut at = start + 1;
    while let Some(&byte) = bytes.get(at) {
        out.push(byte);
        at += 1;
        match byte {
            b'"' => return at,
            b'\\' => {
                if let Some(&escaped) = bytes.get(at) {
                    out.push(escaped);
                    at += 1;
                }
            }
            _ => {}
        }
    }
    at
}

fn closes_after(bytes: &[u8], mut at: usize) -> bool {
    loop {
        at = match bytes.get(at..) {
            Some([byte, ..]) if byte.is_ascii_whitespace() => at + 1,
            Some([b'/', b'/', ..]) => (bytes[at..].iter())
                .position(|&byte| byte == b'\n')
                .map_or(bytes.len(), |offset| at + offset),
            Some([b'/', b'*', rest @ ..]) => (rest.windows(2))
                .position(|pair| pair == b"*/")
                .map_or(bytes.len(), |offset| at + offset + 4),
            Some([b'}' | b']', ..]) => return true,
            _ => return false,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kartta_lang::MemoryRepository;

    fn compiled(files: &[(&str, &str)]) -> Vec<(String, Aliases<PathsTarget>, Vec<String>)> {
        (alias_configs(&MemoryRepository::new(files.iter().copied()), Vec::new()).into_iter())
            .map(|compiled| (compiled.dir, compiled.aliases, compiled.base_urls))
            .collect()
    }

    fn alias(pattern: &str, anchor: &str, written: &str) -> (String, Vec<PathsTarget>) {
        (
            pattern.to_owned(),
            vec![PathsTarget {
                anchor: anchor.to_owned(),
                written: written.to_owned(),
            }],
        )
    }

    const APP: &str =
        r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["./src/*"] } } }"#;

    #[test]
    fn comments_and_trailing_commas_are_stripped_outside_strings() {
        let commented = r#"{
  // line comment with "a quote"
  "compilerOptions": {
    /* block
       comment */
    "baseUrl": ".",
    "paths": { "@/*": ["./src/*"], },
  },
}"#;
        let with_comma_in_string = r#"{"a": "x,}", "b": 1}"#;

        let stripped = parse(commented).expect("valid after strip");
        let kept = parse(with_comma_in_string).expect("string commas intact");

        assert_eq!(stripped["compilerOptions"]["baseUrl"], ".");
        assert_eq!(kept["a"], "x,}");
    }

    #[test]
    fn paths_take_the_base_url_of_the_config_extended() {
        let got = compiled(&[
            (
                "web/tsconfig.json",
                r#"{ "extends": "./tsconfig.base", "compilerOptions": {} }"#,
            ),
            ("web/tsconfig.base.json", APP),
        ]);

        assert_eq!(
            got,
            [(
                "web".to_owned(),
                vec![alias("@/*", "web", "./src/*")],
                vec!["web".to_owned()]
            )]
        );
    }

    #[test]
    fn a_solution_style_config_takes_aliases_from_its_sibling_references() {
        let got = compiled(&[
            (
                "web/tsconfig.json",
                r#"{
                    "files": [],
                    "references": [
                        { "path": "./tsconfig.app.json" },
                        { "path": "./tsconfig.node.json" }
                    ]
                }"#,
            ),
            ("web/tsconfig.app.json", APP),
            (
                "web/tsconfig.node.json",
                r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "~/*": ["./tools/*"] } } }"#,
            ),
        ]);

        assert_eq!(
            got,
            [(
                "web".to_owned(),
                vec![
                    alias("@/*", "web", "./src/*"),
                    alias("~/*", "web", "./tools/*")
                ],
                vec!["web".to_owned()]
            )]
        );
    }

    #[test]
    fn a_root_solution_style_config_follows_its_siblings() {
        let got = compiled(&[
            (
                "tsconfig.json",
                r#"{ "files": [], "references": [{ "path": "./tsconfig.app.json" }] }"#,
            ),
            ("tsconfig.app.json", APP),
        ]);

        assert_eq!(
            got,
            [(
                String::new(),
                vec![alias("@/*", "", "./src/*")],
                vec![String::new()]
            )]
        );
    }

    #[test]
    fn a_sibling_that_fails_to_parse_contributes_nothing() {
        let got = compiled(&[
            (
                "web/tsconfig.json",
                r#"{ "files": [], "references": [
                    { "path": "./tsconfig.broken.json" },
                    { "path": "./tsconfig.app.json" }
                ] }"#,
            ),
            ("web/tsconfig.broken.json", "{ this is not json"),
            ("web/tsconfig.app.json", APP),
        ]);

        assert_eq!(
            got,
            [(
                "web".to_owned(),
                vec![alias("@/*", "web", "./src/*")],
                vec!["web".to_owned()]
            )]
        );
    }

    #[test]
    fn a_base_url_without_paths_keeps_the_aliases_of_the_references_out() {
        let got = compiled(&[
            (
                "web/tsconfig.json",
                r#"{
                    "compilerOptions": { "baseUrl": "./src" },
                    "references": [{ "path": "./tsconfig.app.json" }]
                }"#,
            ),
            ("web/tsconfig.app.json", APP),
        ]);

        assert_eq!(
            got,
            [("web".to_owned(), Vec::new(), vec!["web/src".to_owned()])]
        );
    }

    #[test]
    fn a_paths_wildcard_stands_in_for_the_base_url() {
        let got = compiled(&[
            (
                "tsconfig.json",
                r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "*": ["./types/*"] } } }"#,
            ),
            (
                "web/tsconfig.json",
                r#"{ "compilerOptions": { "baseUrl": ".", "paths": { "*": [] } } }"#,
            ),
        ]);

        assert_eq!(
            got,
            [
                ("web".to_owned(), Vec::new(), Vec::new()),
                (String::new(), vec![alias("*", "", "./types/*")], Vec::new())
            ]
        );
    }

    #[test]
    fn an_explicitly_empty_paths_declaration_suppresses_the_fallback() {
        let got = compiled(&[
            (
                "web/tsconfig.json",
                r#"{
                    "compilerOptions": { "paths": {} },
                    "references": [{ "path": "./tsconfig.app.json" }]
                }"#,
            ),
            ("web/tsconfig.app.json", APP),
        ]);

        assert_eq!(got, [("web".to_owned(), Vec::new(), Vec::new())]);
    }

    #[test]
    fn a_subproject_reference_does_not_hoist_its_aliases() {
        let got = compiled(&[
            (
                "tsconfig.json",
                r#"{ "files": [], "references": [{ "path": "./packages/ui" }] }"#,
            ),
            ("packages/ui/tsconfig.json", APP),
        ]);

        assert_eq!(
            got,
            [
                (
                    "packages/ui".to_owned(),
                    vec![alias("@/*", "packages/ui", "./src/*")],
                    vec!["packages/ui".to_owned()]
                ),
                (String::new(), Vec::new(), Vec::new()),
            ]
        );
    }

    #[test]
    fn a_trailing_comma_before_a_comment_still_parses() {
        let got = compiled(&[(
            "tsconfig.json",
            "{ \"compilerOptions\": { \"paths\": { \"@/*\": [\"./src/*\"], // the app\n } } }",
        )]);

        assert_eq!(
            got,
            [(String::new(), vec![alias("@/*", "", "./src/*")], Vec::new())]
        );
    }

    #[test]
    fn a_vendored_config_governs_nothing() {
        let got = compiled(&[
            ("node_modules/lib/tsconfig.json", APP),
            ("web/vendor/tsconfig.json", APP),
        ]);

        assert_eq!(got, []);
    }

    const LIB: &str = r#"{ "compilerOptions": { "paths": { "@lib/*": ["./lib/*"] } } }"#;
    const OTHER: &str = r#"{ "compilerOptions": { "paths": { "@lib/*": ["./other/*"] } } }"#;

    fn web_aliases(files: &[(&str, &str)]) -> Aliases<PathsTarget> {
        (compiled(files).into_iter())
            .find_map(|(dir, aliases, _)| (dir == "web").then_some(aliases))
            .expect("web/tsconfig.json governs")
    }

    #[test]
    fn paths_come_through_a_chain_of_ten_configs() {
        let mut files = vec![(
            "web/tsconfig.json".to_owned(),
            r#"{ "extends": "../step1.json" }"#.to_owned(),
        )];
        files.extend((1..10).map(|step| {
            let next = step + 1;
            (
                format!("step{step}.json"),
                format!(r#"{{ "extends": "./step{next}.json" }}"#),
            )
        }));
        files.push(("step10.json".to_owned(), LIB.to_owned()));
        let files: Vec<(&str, &str)> = (files.iter())
            .map(|(path, contents)| (path.as_str(), contents.as_str()))
            .collect();

        assert_eq!(web_aliases(&files), [alias("@lib/*", "", "./lib/*")]);
    }

    #[test]
    fn each_form_of_extends_that_names_a_file_is_followed() {
        for (extends, base) in [
            (r#""../tsconfig.base.json""#, "tsconfig.base.json"),
            (r#""../base.json""#, "base.json"),
            (r#""../base""#, "base.json"),
            (r#""../base""#, "base"),
            (r#""../base.jsonc""#, "base.jsonc"),
            (r#""..\\base.json""#, "base.json"),
            (r#""..""#, "tsconfig.json"),
            (r#"["../base.json"]"#, "base.json"),
            (r#"["../base.json", /* last */ ], // end"#, "base.json"),
            (r#"[1, "../base.json"]"#, "base.json"),
        ] {
            let config = format!("{{ \"extends\": {extends}\n }}");
            assert_eq!(
                web_aliases(&[("web/tsconfig.json", &config), (base, LIB)]),
                [alias("@lib/*", "", "./lib/*")],
                "{extends} beside {base}"
            );
        }
    }

    #[test]
    fn an_extends_without_json_names_the_file_of_that_name_first() {
        let got = web_aliases(&[
            ("web/tsconfig.json", r#"{ "extends": "../base" }"#),
            ("base", LIB),
            ("base.json", OTHER),
        ]);

        assert_eq!(got, [alias("@lib/*", "", "./lib/*")]);
    }

    #[test]
    fn an_extends_that_is_no_relative_path_names_no_file_beside_the_config() {
        for extends in [
            "base.json",
            "tsconfig.base",
            "@org/config/base.json",
            "/web/base.json",
            "${configDir}/base.json",
        ] {
            let config = format!(r#"{{ "extends": "{extends}" }}"#);
            let got = web_aliases(&[
                ("web/tsconfig.json", &config),
                ("web/base.json", LIB),
                ("web/tsconfig.base.json", LIB),
                ("web/@org/config/base.json", LIB),
                ("web/web/base.json", LIB),
            ]);

            assert_eq!(got, [], "{extends}");
        }
    }

    #[test]
    fn a_config_under_a_vendored_directory_is_read_where_another_extends_it() {
        let got = web_aliases(&[
            (
                "web/tsconfig.json",
                r#"{ "extends": "../vendor/base.json" }"#,
            ),
            ("vendor/base.json", LIB),
        ]);

        assert_eq!(got, [alias("@lib/*", "vendor", "./lib/*")]);
    }

    #[test]
    fn a_config_with_a_byte_order_mark_is_read() {
        let got = web_aliases(&[
            (
                "web/tsconfig.json",
                "\u{feff}{ \"extends\": \"../base.json\" }",
            ),
            ("base.json", &format!("\u{feff}{LIB}")),
        ]);

        assert_eq!(got, [alias("@lib/*", "", "./lib/*")]);
    }

    #[test]
    fn a_later_config_of_a_list_overrides_an_earlier_one_with_what_it_extends() {
        let list = r#"{ "extends": ["../first.json", "../last.json"] }"#;
        let aliases = |last| {
            web_aliases(&[
                ("web/tsconfig.json", list),
                ("first.json", LIB),
                ("last.json", last),
                ("deep.json", OTHER),
            ])
        };

        assert_eq!(aliases(OTHER), [alias("@lib/*", "", "./other/*")]);
        assert_eq!(
            aliases(r#"{ "extends": "./deep.json" }"#),
            [alias("@lib/*", "", "./other/*")]
        );
        assert_eq!(aliases("{}"), [alias("@lib/*", "", "./lib/*")]);
    }

    #[test]
    fn the_config_that_extends_overrides_every_config_of_its_list() {
        let aliases = |paths: &str| {
            let config = format!(
                r#"{{ "extends": ["../a.json", "../b.json"], "compilerOptions": {{ "paths": {paths} }} }}"#
            );
            web_aliases(&[
                ("web/tsconfig.json", &config),
                ("a.json", LIB),
                ("b.json", OTHER),
            ])
        };

        assert_eq!(
            aliases(r#"{ "~/*": ["./src/*"] }"#),
            [alias("~/*", "web", "./src/*")]
        );
        assert_eq!(aliases("{}"), []);
        assert_eq!(aliases("null"), []);
    }

    #[test]
    fn two_configs_that_extend_each_other_end_the_read() {
        let got = web_aliases(&[
            ("web/tsconfig.json", r#"{ "extends": "./other.json" }"#),
            (
                "web/other.json",
                r#"{ "extends": "./tsconfig.json", "compilerOptions": { "paths": { "@lib/*": ["./lib/*"] } } }"#,
            ),
        ]);

        assert_eq!(got, [alias("@lib/*", "web", "./lib/*")]);
    }

    #[test]
    fn a_missing_or_broken_config_loses_that_step_alone() {
        let got = web_aliases(&[
            ("web/tsconfig.json", r#"{ "extends": "../middle.json" }"#),
            (
                "middle.json",
                r#"{ "extends": ["./base.json", "./gone.json", "./broken.json"] }"#,
            ),
            ("base.json", LIB),
            ("broken.json", "{ this is not json"),
        ]);

        assert_eq!(got, [alias("@lib/*", "", "./lib/*")]);
    }

    #[test]
    fn config_dir_names_the_directory_of_the_config_that_governs() {
        let got = compiled(&[
            ("web/tsconfig.json", r#"{ "extends": "../cfg/paths.json" }"#),
            (
                "cfg/paths.json",
                r#"{ "extends": "./url.json", "compilerOptions": { "paths": {
                    "@/*": ["${configDir}/src/*"], "@lib/*": [".\\lib\\*"], "~/*": ["./${configDir}/*"]
                } } }"#,
            ),
            (
                "cfg/url.json",
                r#"{ "compilerOptions": { "baseUrl": "${configDir}/src" } }"#,
            ),
            (
                "rooted/tsconfig.json",
                r#"{ "compilerOptions": { "baseUrl": "/src", "paths": {
                    "@/*": ["./lib/*", "${configDir}/lib/*"]
                } } }"#,
            ),
            (
                "above/tsconfig.json",
                r#"{ "compilerOptions": { "baseUrl": "../..", "paths": {
                    "@/*": ["./lib/*", "${configDir}/lib/*"]
                } } }"#,
            ),
        ]);

        assert_eq!(
            got,
            [
                (
                    "rooted".to_owned(),
                    vec![alias("@/*", "rooted", ".//lib/*")],
                    Vec::new()
                ),
                (
                    "above".to_owned(),
                    vec![alias("@/*", "above", ".//lib/*")],
                    Vec::new()
                ),
                (
                    "web".to_owned(),
                    vec![
                        alias("@lib/*", "web/src", "./lib/*"),
                        alias("@/*", "web", ".//src/*"),
                        alias("~/*", "web/src", "./${configDir}/*"),
                    ],
                    vec!["web/src".to_owned()]
                )
            ]
        );
    }

    #[test]
    fn a_rooted_base_url_names_no_directory_of_the_repository() {
        let got = compiled(&[(
            "web/tsconfig.json",
            r#"{ "compilerOptions": { "baseUrl": "/src" } }"#,
        )]);

        assert_eq!(got, [("web".to_owned(), Vec::new(), Vec::new())]);
    }
}
