# kartta-lang-jvm

Java for the kartta code graph: the classes, interfaces, enums, records, annotation interfaces, methods and fields of
Java source.

`Java` implements the `kartta_lang::Language` contract over the `tree-sitter-java` grammar. It claims every file whose
extension is `java`, in any case. Its family is `jvm`, the languages that compile to one namespace of classes on the
Java virtual machine, so a language that joins it resolves against Java's files in one graph.

## What a file extracts to

A class, a record, an interface, an annotation interface, an enum, a method, a constructor, an annotation interface's
element, a field, a record component and an enum constant are symbols. A type is qualified by the package its file
declares, `fx.A`, a nested type by the types around it as well, `fx.A.Inner`, and a member by its type, `fx.A.twice`,
whose owner is the type's bare name, `A`. A constructor is a method named as its class. A member is exported when it is
`public` or `protected`, or declared in an interface and not `private`; a top-level type when it is `public`. A
declaration inside a body of code, a local class or an anonymous class's member, makes no symbol. A file whose leading
comments carry `@generated` or `DO NOT EDIT` is generated code.

## Resolution

An import of a type includes the file that declares it: the one its package and name place under the importing file's
source root, else the one file whose path ends in the type's package directories and name, the nearest of several,
else, where the importing file's own directories do not follow its package, the file of the type's name nearest it. A
static import includes the file of the type it names, and an import of a package the Java files of the package's
directory. An import that reaches no file of the repository is an import as written. A file under a `test` or
`androidTest` directory, or whose class name starts with `Test` or ends in `Test`, `Tests` or `TestCase`, is test code.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
