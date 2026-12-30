//! Jam for the kartta code graph: the rules, actions and global variables of a Jam build file.
//!
//! [`Jam`] implements [`Language`] over a reader of its own, which follows the scanner and the grammar of Jam 2.5
//! (`jam_src/scan.c` and `jam_src/jamgram.yy`). It claims every file named `jamfile` and every file whose extension is
//! `jam`, in any case.
//!
//! # What a file extracts to
//!
//! Every `rule` definition and every `actions` definition is a function symbol spanning its body, signed by its head:
//! `rule BuildApp target : sources`. Every variable a file assigns outside every rule's body, with `=`, `+=`, `?=` or
//! `default =`, in an `if`, a loop or a `switch` too, is a variable symbol at its first such assignment in the file.
//! An assignment inside a rule's body, one of a name the file declared `local`, one on targets (`x on t = v`) and one
//! whose name is computed (`$(x) = v`) is no symbol. Jam has no namespaces, so a symbol's qualified name is its name,
//! and every symbol is exported. A file whose opening comments hold a [`Banner`](kartta_lang::Banner) is generated
//! code.
//!
//! A statement that starts with a word no assignment follows, `Main app : main.cpp ;`, invokes the rule it spells,
//! and so does the first word inside brackets, `[ GLOB $(dir) : *.cpp ]`, past `on target` too: each is a call from
//! the rule around it, or from file scope. A rule whose name holds an expansion, `$(rule) args ;`, is no call. Every
//! expansion `$(name)` in an argument, a condition or an action's body reads the global `name`, from the rule or the
//! actions around it; a rule's arguments, `$(1)` to `$(9)`, `$(<)` and `$(>)`, a rule's named parameters, a name a
//! block declared `local` and a `for` loop's variable are no globals.
//!
//! Jam reads an included file into the input stream and infers no scope from it, so a rule a file defines is
//! visible to every file read after it: a call binds a rule of its own file, else of the files its includes reach,
//! else the one rule of its name wherever it is, as [`IncludeReach::Script`] says. A read binds the variable of its
//! name its own file assigns, else that the files it includes assign, else, for a name few files assign, that the
//! files those reach assign, as [`ValueUses::Included`] says.
//!
//! # Resolution
//!
//! An `include` names the first file of its list, and only that one. A path that starts with expansions, as
//! `$(TOP)/rules.jam` does, names its literal tail from the root of the repository, or else the only file whose path
//! ends in it at a path segment; a literal path names a file beside the including one, or else one from the root. An
//! expansion after the literal part, `$(TOP)/$(Platform)/rules.jam`, names nothing, and so does a path that names no
//! file of the repository.
//!
//! A word of a list that the public Dagor Engine's build rules include a jamfile for is an include of that jamfile,
//! wherever a file assigns the list: a word of `UseProgLibs` or `ImportProgLibs`, `engine/kernel`, names what
//! `include $(Root)/prog/engine/kernel/jamfile` names, a word of `UseRootLibs` what `include $(Root)/<word>/jamfile`
//! names, and a word of `Dependencies` what an `include` of the path it spells names.
//!
//! A word of `Sources`, or of `Sources(<target>)`, is an include of the file the target builds, as the public Dagor
//! Engine's build rules compile it: the file below the directory the last `Location` assigned before it names, or,
//! where no `Location` the extraction can spell holds, the one beside the build file. A word that holds an expansion
//! names nothing. Such a file belongs to another
//! language, which the Jam graph does not hold, so the include binds no call and no read.
//!
//! # Fingerprint
//!
//! [`Jam::fingerprint`] identifies this crate's name and version and a digest of its manifest, of the versions its
//! build's lock resolves for its `[dependencies]` and of its source, which holds the reader. A change to `kartta-lang`
//! is covered by `kartta_lang::FINGERPRINT`, which a cache keys beside it.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::Language;
//! use kartta_lang_jam::Jam;
//!
//! let jam = Jam::new();
//! assert!(jam.claims("app/jamfile") && jam.claims("rules.jam"));
//!
//! let raw = jam.extract(b"rule BuildApp\n{\n  Main $(1) : $(2) ;\n}\n");
//! let names: Vec<&str> = raw.symbols.iter().map(|symbol| symbol.name.as_str()).collect();
//! assert_eq!(names, ["BuildApp"]);
//! ```

use kartta_lang::path::{base, has_extension};
use kartta_lang::{
    Conventions, DocComments, IncludeReach, Language, RawExtraction, Repository, Resolver,
    ValueUses,
};

use crate::resolve::Includes;

mod lex;
mod resolve;
mod walk;

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    conventions.values_are_call_targets = false;
    conventions.include_reach = IncludeReach::Script;
    conventions.value_uses = ValueUses::Included;
    conventions.includers = Some(
        "the Jam files whose include statement names this file first in its list, by a literal path beside the \
         including file or from the root, or by the literal tail after the expansions it starts with, as in \
         $(TOP)/rules.jam, from the root or as the one file whose path ends in it; and the Jam files that list it as \
         a dependency, which the build rules include at run time: a word of UseProgLibs or ImportProgLibs names \
         the file an include of $(Root)/prog/<word>/jamfile names, one of UseRootLibs that of \
         $(Root)/<word>/jamfile, and one of Dependencies that of the path it spells",
    );
    conventions.foreign_includers = Some(
        "the Jam files whose Sources list names this file, below the directory their Location names or beside \
         them where none holds, and those whose include statement or dependency list names it, listed with \
         lang=\"jam\"",
    );
    conventions.unrecorded_definitions =
        Some("variable set other than by a global assignment outside a rule's body");
    conventions
};

/// The Jam language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Jam;

impl Jam {
    /// The Jam language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Language for Jam {
    fn name(&self) -> &'static str {
        "jam"
    }

    fn claims(&self, path: &str) -> bool {
        base(path).eq_ignore_ascii_case("jamfile") || has_extension(path, &["jam"])
    }

    fn fingerprint(&self) -> &[u8] {
        env!("SOURCE_ID").as_bytes()
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::lines(&["#"])
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        walk::raw_walk(source)
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Includes)
    }
}
