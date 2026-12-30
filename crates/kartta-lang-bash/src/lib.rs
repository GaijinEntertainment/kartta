//! Bash for the kartta code graph: the functions, aliases, globals and commands of a shell script, and the files it
//! sources.
//!
//! [`Bash`] implements [`Language`] over the `tree-sitter-bash` grammar. It claims every file whose extension is `sh`
//! or `bash`, in any case.
//!
//! # What a file extracts to
//!
//! Every function definition is a function symbol, and so is every name an `alias name=value` defines; every variable
//! assigned outside every function, alone on its line or beside others, bare or behind `export`, `declare`, `readonly`
//! or `typeset`, in an `if` or a loop too, is a variable symbol. An assignment that prefixes a command, `LANG=C sort`,
//! or one inside a function, which runs only with the function, is no symbol, and neither is one on a line that ends in
//! a redirect, which the grammar reads as a prefix of the command below it. Bash has no namespaces, so a symbol's
//! qualified name is its name, and every symbol is exported.
//!
//! An alias takes its name without its quoting too, `drm!` of `alias 'drm!'='docker rm'`. A name computed at run
//! time, `alias "$name=ls"`, and one no command can spell, zsh's `alias -g '${1+"$@"}'='"$@"'`, are no symbols.
//!
//! A zsh script is read as Bash. Where its parse holds an error, an expansion that only zsh reads, `${(k)map}` or
//! `${+name}`, is read as a plain one, so it takes no function around it, and the commands it substitutes are calls.
//!
//! Every command is a call of its name, attributed to the function around it — a subshell, a loop, a `case` arm or a
//! command substitution opens no scope of its own. A command outside every function is a call from file scope, before
//! the script's first definition too. A name counts without the quotes around it and the backslashes that quote its
//! characters, so `"deploy" prod` and `\deploy prod` call `deploy`, and a name computed at run time,
//! `"${DOCKER[@]}" run`, is a call of `${DOCKER[@]}`, which binds nothing. `alias` with definitions, `source` and `.`
//! are no calls. A command binds a function or an alias of its name and never a
//! variable, which no command name reaches.
//!
//! A function the shell runs later, named as one word, is a use of it: the handler of `trap cleanup EXIT`, of
//! `trap 'cleanup' INT` or of `trap "cleanup" HUP`, and the completer of `complete -F _tool tool`. A quoted handler
//! that holds more than a name, `trap 'rm -f "$tmp"' EXIT` or `trap "$on_exit" USR1`, is a command line and names
//! nothing.
//!
//! A `source` or `.` whose argument is literal — a word, a quoted string, or the literal tail after the expansions it
//! starts with, as in `"$DIR/lib/x.sh"` or `"$DIR"/lib/x.sh` — is a directive for the resolver; an argument computed
//! at run time alone, or one with an expansion after a literal part, names nothing.
//!
//! # Resolution
//!
//! A sourced path that starts with `./` or `../` names a file relative to the sourcing script, and any other names one
//! from the root of the repository, or else the only file whose path ends in it at a path segment; each is probed
//! as written, then with `.sh` and with `.bash`, and a suffix that two files match under any of those spellings names
//! none. A path that names no file of the repository adds no include.
//!
//! A file named `*_test.sh`, `*_test.bash` or `test_*`, or below a `test` or `tests` directory in any case, is test
//! code. A file whose opening comments hold a [`Banner`](kartta_lang::Banner) is generated code. A function named
//! `main` at the top of the script is its entry point.
//!
//! # Fingerprint
//!
//! [`Bash::fingerprint`] identifies this crate's name and version, a digest of its manifest, of the versions its
//! build's lock resolves for its `[dependencies]` and of its source, and the grammar: its version, ABI version, node
//! types, and the counts of its node kinds, parse states and fields. A change to `kartta-lang` is covered by
//! `kartta_lang::FINGERPRINT`, which a cache keys beside it. It cannot see a grammar built from changed sources that
//! keep its version and tables, nor a change to the tree-sitter runtime that keeps its version.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::Language;
//! use kartta_lang_bash::Bash;
//!
//! let bash = Bash::new();
//! assert!(bash.claims("scripts/deploy.sh"));
//!
//! let raw = bash.extract(b"deploy() {\n    rsync -a src/ dst/\n}\n");
//! let names: Vec<&str> = raw.symbols.iter().map(|symbol| symbol.name.as_str()).collect();
//! assert_eq!(names, ["deploy"]);
//! assert_eq!(raw.calls[0].callee, "rsync");
//! ```

use kartta_lang::path::has_extension;
use kartta_lang::tree::parse;
use kartta_lang::{
    Conventions, DocComments, Language, RawExtraction, Repository, Resolver, SymbolKind,
};

use crate::resolve::BashResolver;

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    conventions.values_are_call_targets = false;
    conventions.unrecorded_data = &[SymbolKind::Variable];
    conventions.includers = Some(
        "the scripts whose source or . command names this file by a literal path, or by the literal tail after the \
         expansions it starts with, as in \"$DIR/lib/x.sh\"",
    );
    conventions.unrecorded_definitions = Some(
        "variable set or declared inside a function, for one command, or other than by name=value",
    );
    conventions
};

mod resolve;
mod walk;
mod zsh;

/// The Bash language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Bash;

impl Bash {
    /// The Bash language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Language for Bash {
    fn name(&self) -> &'static str {
        "bash"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["sh", "bash"])
    }

    fn fingerprint(&self) -> &[u8] {
        kartta_lang::tree_sitter_fingerprint!(grammar(), tree_sitter_bash::NODE_TYPES)
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::lines(&["#"])
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        let grammar = grammar();
        let Some(mut tree) = parse(&grammar, source) else {
            return RawExtraction::default();
        };
        let readable = tree
            .root_node()
            .has_error()
            .then(|| zsh::readable_expansions(source))
            .flatten();
        let text = readable.as_deref().unwrap_or(source);
        if readable.is_some()
            && let Some(again) = parse(&grammar, text)
        {
            tree = again;
        }
        let (raw, misread) = walk::raw_walk(&tree, source);
        if misread.is_empty() {
            return raw;
        }

        let mut copy = readable.unwrap_or_else(|| source.to_vec());
        for rewrite in misread {
            copy[rewrite.at] = rewrite.byte;
        }
        parse(&grammar, &copy).map_or(raw, |tree| walk::raw_walk(&tree, source).0)
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(BashResolver)
    }
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_bash::LANGUAGE.into()
}
