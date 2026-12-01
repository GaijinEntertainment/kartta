//! Java for the kartta code graph: the classes, interfaces, enums, records, annotation interfaces, methods and fields
//! of Java source.
//!
//! [`Java`] implements [`Language`] over the `tree-sitter-java` grammar. It claims every file whose extension is
//! `java`, in any case. Its family is `jvm`, the languages that compile to one namespace of classes on the Java
//! virtual machine, so that a language which joins it resolves against Java's files in one graph.
//!
//! # What a file extracts to
//!
//! A class, a record, an interface, an annotation interface, an enum, a method, a constructor, an annotation
//! interface's element, a field, a record component and an enum constant are symbols. A type is qualified by the
//! package its file declares, `fx.A`, a nested type by the types around it as well, `fx.A.Inner`, and a member by its
//! type, `fx.A.twice`, whose owner is the type's bare name, `A`. A constructor is a method named as its class. A
//! class, an interface or an enum is a class, an interface or an enum symbol, a record a class and an annotation
//! interface an interface. A member is exported when it is `public` or `protected`, or declared in an interface and
//! not `private`; a top-level type when it is `public`. A declaration inside a body of code, a local class or an
//! anonymous class's member, makes no symbol. A file whose leading comments carry `@generated` or `DO NOT EDIT` is
//! generated code.
//!
//! # Resolution
//!
//! An import of a type, `import fx.model.User;`, includes the file that declares the type: the one its package and
//! name place under the importing file's source root, the directory its own path and package leave, `src/main/java`
//! for `src/main/java/fx/app/App.java` in `fx.app`; else the one file whose path ends in the type's package directories
//! and name, the nearest the importing file of several; else, where the importing file's own directories do not follow
//! its package, the file of the type's name nearest it. A nested type's file is its top-level type's. A static import,
//! `import static fx.util.Strings.join;` or `import static fx.util.Strings.*;`, includes the file of the type it names,
//! and an import of a package, `import fx.service.*;`, the Java files of the package's directory under the source
//! root. An import that reaches no file of the repository is an import as written. A file under a `test` or
//! `androidTest` directory, or whose class name starts with `Test` or ends in `Test`, `Tests` or `TestCase`, is test
//! code.
//!
//! # Fingerprint
//!
//! [`Java::fingerprint`] identifies this crate's name and version, a digest of its source, and the grammar: its
//! version, ABI version, node types, and the counts of its node kinds, parse states and fields. A change to
//! `kartta-lang` is covered by `kartta_lang::FINGERPRINT`, which a cache keys beside it.
//!
//! # Examples
//!
//! ```
//! use kartta_lang::Language;
//! use kartta_lang_jvm::Java;
//!
//! let java = Java::new();
//! assert!(java.claims("src/main/java/fx/A.java"));
//!
//! let raw = java.extract(b"package fx;\n\npublic class A {\n    public int twice(int x) { return x * 2; }\n}\n");
//! let names: Vec<&str> = raw.symbols.iter().map(|symbol| symbol.qualified_name.as_str()).collect();
//! assert_eq!(names, ["fx.A", "fx.A.twice"]);
//! ```

use kartta_lang::path::has_extension;
use kartta_lang::{Conventions, DocComments, Language, RawExtraction, Repository, Resolver};

use crate::resolve::Packages;

mod resolve;
mod walk;

const CONVENTIONS: Conventions = {
    let mut conventions = Conventions::DEFAULT;
    conventions.includers = Some(
        "the files whose import names a type this file declares, or a static member of one, and those whose \
         import of a package names the package of this file's directory",
    );
    conventions
};

/// The Java language.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Java;

impl Java {
    /// The Java language.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Language for Java {
    fn name(&self) -> &'static str {
        "java"
    }

    fn family(&self) -> &'static str {
        "jvm"
    }

    fn claims(&self, path: &str) -> bool {
        has_extension(path, &["java"])
    }

    fn fingerprint(&self) -> &[u8] {
        kartta_lang::tree_sitter_fingerprint!(grammar(), tree_sitter_java::NODE_TYPES)
    }

    fn conventions(&self) -> Conventions {
        CONVENTIONS
    }

    fn doc_comments(&self) -> DocComments {
        DocComments::C_LIKE
    }

    fn extract(&self, source: &[u8]) -> RawExtraction {
        kartta_lang::tree::extract(&grammar(), source, walk::raw_walk)
    }

    fn resolver(&self, _repository: &dyn Repository) -> Box<dyn Resolver> {
        Box::new(Packages)
    }
}

fn grammar() -> tree_sitter::Language {
    tree_sitter_java::LANGUAGE.into()
}
