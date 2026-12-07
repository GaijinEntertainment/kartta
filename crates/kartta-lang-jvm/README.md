# kartta-lang-jvm

Java and Kotlin for the kartta code graph: the classes, interfaces, objects, enums, records, annotation interfaces,
functions, methods, properties and fields of their source, and the calls and uses between them.

`Java` implements the `kartta_lang::Language` contract over the `tree-sitter-java` grammar, and claims every file whose
extension is `java`, in any case. `Kotlin` implements it over the `tree-sitter-kotlin-ng` grammar, and claims every
file whose extension is `kt` or `kts`. Their family is `jvm`, the languages that compile to one namespace of classes on
the Java virtual machine, so their files resolve against each other in one graph. Java is the family's first language,
whose resolver and conventions serve Kotlin's files too.

## What a file extracts to

A class, a record, an interface, an annotation interface, an enum, a method, a constructor, an annotation interface's
element, a field, a record component and an enum constant are symbols. A type is qualified by the package its file
declares, `fx.A`, a nested type by the types around it as well, `fx.A.Inner`, and a member by its type, `fx.A.twice`,
whose owner is the type's bare name, `A`. A constructor is a method named as its class. A member is exported when it is
`public` or `protected`, or declared in an interface and not `private`; a top-level type when it is `public`. A
declaration inside a body of code, a local class or an anonymous class's member, makes no symbol. A file whose leading
comments carry `@generated` or `DO NOT EDIT` is generated code.

A Kotlin file's class, interface, object, enum class, annotation class, function, secondary constructor, property,
property a primary constructor declares with `val` or `var`, enum entry and type alias are symbols, qualified as a
Java file's are, and a top-level function or property by its package alone, `fx.kotlinTwice`. A companion object's
members are its class's, as code reaches them through the class's name, and an interface's are qualified through the
companion as well, `fx.Channel.Factory.BUFFERED`. An object is a class symbol, an enum class an
enum and an annotation class an interface; a top-level `const val` is a constant and another top-level property a
variable. A Kotlin declaration is exported unless it is `private` or `internal`.

## Resolution

An import of a type includes the file that declares it: the one its package and name place under the importing file's
source root, else the one file whose path ends in the type's package directories and name, the nearest of several,
else, where the importing file's own directories do not follow its package, the file of the type's name nearest it. A
static import includes the file of the type it names, and an import of a package the Java and Kotlin files of the
package's directory. An import that reaches no file of the repository is an import as written. A file under a `test` or
`androidTest` directory, or whose class name starts with `Test` or ends in `Test`, `Tests` or `TestCase`, is test code.

A Kotlin import is read by the naming convention: one whose last name starts in upper case, `import fx.model.User`,
names a type and includes its file, a `.kt` file of its name as well as a `.java` one; one whose last name starts in
lower case after a type, `import fx.util.Strings.join`, names an object's member and includes the type's file; and one
whose last name starts in lower case after a package, `import fx.util.twice`, names a top-level function or property
and includes, as `import fx.util.*` does, the Kotlin and Java files of the package's directory under the source root. A
renaming import, `import fx.model.Account as Profile`, binds the type under its new name. A Java import of a type
includes the type's `.kt` file where no `.java` one declares it.

## Calls and uses

A method invocation is a call of its method's name, a class instance creation, `new User()`, one of the class it names,
and `super(...)` and `this(...)` one of a constructor of the base class and of the caller's own class. A call written on
a type, `Strings.join(a)`, on a local, a parameter or a field the file declares with its type, `user.save()`, or a bare
call of a name a single-static import takes from a type, `join(a)`, binds a member of that type or one it inherits, and
one written on `this` or `super` a member of the caller's class or of its base. A call on a field a base class declares
`public` or `protected` in another file binds through the type that field is declared as, except through `super` where
the caller's class declares a field of that name, which hides the base's and leaves the call no class. A call on a type
outside the repository binds nothing, and one on any other value, a call's result among them, binds only the one method
of its name, as a guess where the caller shares that name, and none where several classes declare it. A name that
single-static imports take from two types records no call, since the arguments' types pick the method.

A call bound to a method reaches each method of a class below that overrides it: one neither `private` nor `static`,
marked `override` in Kotlin, whose parameters take the same types by their simple names, a Kotlin name of a Java class
read as the Java one, a Kotlin primitive type as a Java primitive or its box and a Kotlin function type as `FunctionN`
of its count of parameters, a receiver counted. A parent's type named with no lower case letter reads as a type variable
of its class and takes a type of as many array dimensions or more, but no Java primitive type of as many, and a type
variable a method declares reads as its erasure, its first bound or `Object`.

A field read or written by its bare name, through `this` or `super`, or on a value whose type the file names, and a
type named in a declaration, a cast, an `instanceof`, a class literal or an annotation, are uses. A use binds by its
simple name, so a type written from its package, `okhttp3.Call`, is one only where the file's package holds it or a
single-type import names it.

A Kotlin call reads as a Java one, with what Kotlin writes in place of Java's forms: a call of a name in upper case,
`User()`, constructs the class of that name, as Kotlin writes no `new`; a supertype written with arguments,
`: Base(name)`, calls a constructor of the base class; and an infix call, `owner to user`, calls its function on its
left side. A call that passes one type argument, `check<User>(owner)`, is a call though the grammar reads it as two
comparisons. A call of a local function, and a read of a local, a parameter or a lambda's `it`, record nothing; a
property read or written and a type named are uses, as a Java field and type are.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
