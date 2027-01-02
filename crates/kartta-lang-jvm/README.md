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
element, a field, a record component and an enum constant are symbols.

A type is qualified by the package its file declares, `fx.A`. A nested type is qualified by the types around it as well,
`fx.A.Inner`. A member is qualified by its type, `fx.A.twice`, and its owner is the type's bare name, `A`. A constructor
is a method named as its class.

A member is exported when it is `public` or `protected`, or declared in an interface and not `private`. A top-level type
is exported when it is `public`.

A declaration inside a body of code, a local class or an anonymous class's member, makes no symbol.

A Kotlin file's class, interface, object, enum class, annotation class, function, secondary constructor, property,
property a primary constructor declares with `val` or `var`, enum entry and type alias are symbols. They are qualified
as a Java file's are, and a top-level function or property by its package alone, `fx.kotlinTwice`.

A companion object's members are its class's, as code reaches them through the class's name. The members of an
interface's companion are qualified through the companion as well, `fx.Channel.Factory.BUFFERED`, and so is an extension
function that any companion declares, `fx.Media.Companion.toMedia`, as an import names it through the companion.

An object is a class symbol, an enum class an enum and an annotation class an interface. A top-level `const val` is a
constant, and another top-level property is a variable. A Kotlin declaration is exported unless it is `private` or
`internal`.

## Calls and uses

A method invocation is a call of its method's name. A class instance creation, `new User()`, is a call of the class it
names. `super(...)` and `this(...)` call a constructor of the base class and of the caller's own class.

A call binds a member of a type, or one that type inherits, when it is written on the type, `Strings.join(a)`, or on a
local, a parameter or a field the file declares with its type, `user.save()`. So does a bare call of a name a
single-static import takes from a type, `join(a)`. A call written on `this` or `super` binds a member of the caller's
class or of its base.

A call on a field a base class declares `public` or `protected` in another file binds through the type that field is
declared as. The exception is a call through `super` where the caller's class declares a field of that name: that field
hides the base's and leaves the call no class.

A call on a type outside the repository binds nothing. A call on any other value, a call's result among them, binds only
the one method of its name, as a guess where the caller shares that name, and none where several classes declare it. A
name that single-static imports take from two types records no call, since the arguments' types pick the method.

A call bound to a method reaches each method of a class below that overrides it. Such a method is neither `private` nor
`static`, is marked `override` in Kotlin, and has parameters that take the same types by their simple names. In that
comparison a Kotlin name of a Java class reads as the Java one, a Kotlin primitive type as a Java primitive or its box,
and a Kotlin function type as `FunctionN` of its count of parameters, a receiver counted.

A parent's type named with no lower case letter reads as a type variable of its class. It takes a type of as many array
dimensions or more, but no Java primitive type of as many. A type variable a method declares reads as its erasure, its
first bound or `Object`.

A field is a use when it is read or written by its bare name, through `this` or `super`, or on a value whose type the
file names. A type is a use when it is named in a declaration, a cast, an `instanceof`, a class literal or an
annotation. A use binds by its simple name, so a type written from its package, `okhttp3.Call`, is one only where the
file's package holds it or a single-type import names it.

A Kotlin call reads as a Java one, with what Kotlin writes in place of Java's forms:

- A call of a name in upper case, `User()`, constructs the class of that name, as Kotlin writes no `new`.
- A supertype written with arguments, `: Base(name)`, calls a constructor of the base class.
- An infix call, `owner to user`, calls its function on its left side.

A call that passes one type argument, `check<User>(owner)`, is a call though the grammar reads it as two comparisons. A
call of a local function records nothing, and neither does a read of a local, a parameter or a lambda's `it`. A property
read or written and a type named are uses, as a Java field and type are.

A read of a Kotlin property whose getter has a body calls that getter, and a write calls a setter with a body. Both are
calls of the property, whose signature ends in its accessors, `var index: Int get() = … private set`. A use that runs an
accessor with no body, or a delegate, stays a use. Java code's `box.getIndex()` names no symbol, so it binds nothing. A
walk goes on from a reader to what the getter calls, from a writer to what the setter calls, and from `+=` or `++` to
both, though one symbol holds the two. What the property's initializer calls runs once, when the property is created, so
a walk reaches it from no use.

A Kotlin extension function or property, `fun String.shout()`, names the type it extends as its parent, and after a type
parameter its bound, which a bare call alone reads. A Kotlin call on a value that no member of the value's type answers,
`s.shout()`, binds the top-level extension function of its name that the file sees nearest: its own, its package's or
one it imports, one marked `private` in its own file alone, whose type is the value's or one above it. On a value whose
type the walk cannot name, it binds one of any type, as a guess. On a value of a library's type, which no indexed file
declares, it binds one of another library type of the same package, as a guess: `file.name()` on a `KtFile` binds
`fun KtElement.name()`. Where the file sees only ones of library types of other packages, the call binds nothing, and
the usages of each count it as one that may run it.

An extension function that a class, an interface or an object declares as its member comes ahead of those, where a value
in scope declares or inherits it: an instance of a class around the call, which a nested class has of the class around
it only as an `inner` one, or of an object, a companion object of such a class, or the value that the caller extends.
One that the call's file imports by its path, `import fx.Media.Companion.toMedia`, comes next. An import that renames
it, `import p.Tools.cut as snip`, is not followed: `text.snip()` binds nothing or a namesake. One that no value in scope
offers and the call's file does not import binds only where a value that the walk does not record may be in scope, as in
a lambda, an object expression or a declaration local to a body, and only where it is exported or in the call's own
file. One marked `private` answers only a call in the code of the class that declares it, which includes its nested
classes and its companion object. A companion object's answers in the class around it too.

A bare Kotlin call, `shout()`, binds an extension function only of a type that a class around it, or the type
its own function or property extends, is or derives from, and one of a type no indexed file declares in any class and
any extension. It binds one of any type in a script, and where it may run on a value no declaration around it names, as
in a lambda, an object expression or an extension local to a body.

In Kotlin, a `this` with a label is the value of the class, the object, the companion object, the extension or the
anonymous function that the label names. One without a label in an extension, or in an anonymous function with a
receiver type, is a value of the type it extends. So a call, a read or a write on it binds as one on a value of that
type. A value of a type parameter binds by its first bound alone, by `Any` where it has none, and a bound that names
another type parameter is followed.

In Kotlin, a type alias stands for the type it names, through each alias on the way. So a call, a read or a write on a
value of the alias, or on the alias itself, `Lens.make()`, binds what one on that type binds, and an extension of either
is one of both. An alias of a function type names no class.

A call written with its package, `fx.util.twice(a)`, binds a function at the top level of that package alone. The names
before the function are a package's where the file's package, an import or the standard library is that package or
directly under it. For several names it is enough that one of these starts with the first. No local, property or import
may have the first name. A call on the name of a class, `Media.parse(s)`, binds a member of the class's companion object
first, then an extension function of the companion object, and then one of the class.

## Resolution

An import of a type includes the file that declares it. That file is the first of these:

1. The one its package and name place under the importing file's source root.
2. The one file whose path ends in the type's package directories and name, the nearest of several.
3. Where the importing file's own directories do not follow its package, the file of the type's name nearest it.

A static import includes the file of the type it names. An import of a package includes the Java and Kotlin files of the
package's directory. An import that reaches no file of the repository is an import as written.

A Kotlin import is read by the naming convention:

- One whose last name starts in upper case, `import fx.model.User`, names a type and includes its file, a `.kt` file of
  its name as well as a `.java` one. Where no file has the type's name, it includes the nearest one that declares the
  type under the package of its header.
- One whose last name starts in lower case after a type, `import fx.util.Strings.join`, names an object's member and
  includes the type's file.
- One whose last name starts in lower case after a package, `import fx.util.twice`, names a top-level function or
  property. It includes, as `import fx.util.*` does, the Kotlin and Java files of the package's directory under the
  source root.

A call binds a function that an import brings in from any file whose header names the package, in whatever directory:
one that the import names ahead of one of a package imported whole. One of the file's own package comes first where it
stands in the file's directory or the call is on a value; elsewhere a bare call that a package imported whole offers a
function too binds neither. Of several files that offer an imported one, or a call on a value an extension of its own
package, those that the calling file includes come first, and of files of one package the one that shares the most
directories with the calling file answers. Where several are as near, or files of two packages offer it and the calling
file does not include exactly one of them, the call binds nothing. On a value of a library's type, an extension of
another library type that an import names and one of the value's type in a package imported whole leave the call unbound
too, whichever file the calling file includes. An import by name offers the class of the name beside the function, where
a constructor of it takes the call's count of arguments, and the type alias of the name where no function has it. A call
outside test code passes over a function of test code.

A renaming import, `import fx.model.Account as Profile`, binds the type under its new name. A Java import of a type
includes the type's `.kt` file where no `.java` one declares it.

A file under a `test` or `androidTest` directory, or whose class name starts with `Test` or ends in `Test`, `Tests` or
`TestCase`, is test code. A file whose opening comments say that a tool generated it is generated code.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
