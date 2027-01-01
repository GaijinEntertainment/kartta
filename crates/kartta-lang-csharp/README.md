# kartta-lang-csharp

C# for the kartta code graph: the classes, structs, interfaces, enums, records, delegates, methods, properties, events
and fields of C# source.

`CSharp` implements the `kartta_lang::Language` contract over the `tree-sitter-c-sharp` grammar. It claims every file
whose extension is `cs`, in any case. Its family is `csharp`, which no other language joins.

## What a file extracts to

A class, a struct, an interface, an enum, a record, a delegate, a method, a constructor, a finalizer, an operator, an
indexer, a property, an event, a field, a constant, an enum member and a record's positional parameter are symbols.

A type is qualified by the namespaces around it, `Fx.App.C`. A nested type is qualified by the types around it as well,
`Fx.App.C.Inner`. A member is qualified by its type, `Fx.App.C.Twice`, and its owner is the type's bare name, `C`. A
namespace qualifies what it declares and makes no symbol of its own. Each part of a `partial` type is a symbol of the
type's one qualified name.

A name is recorded without the prefix `@`, `class` for `@class`, in a definition and in each call and use. The names
`@_`, `@this`, `@base` and `@nameof` keep it, since each means something else without it. A signature keeps the prefix
as the source writes it.

A member is exported when it is `public` or `protected`, declared in an interface and not `private`, an enum member, or
an explicit implementation of an interface's member. A top-level type is exported when it is `public`.

A declaration inside a body of code, a local function among them, makes no symbol.

## Calls and uses

A method invocation is a call of its method's name. An object creation, `new User()`, is a call of the class it names,
and so is a base class written with arguments after a primary constructor. `base(...)` and `this(...)` call a
constructor of the base class or of the caller's own class.

A registration with Microsoft.Extensions.DependencyInjection that names its implementation by type is a call of that
class, as `new Foo()` is. A registration is a call of `AddSingleton`, `AddScoped` or `AddTransient`, with `Try`
before it, `Keyed` after `Add`, both or neither, read by its name alone, whatever its receiver. Its implementation is
the last type argument of the generic form that passes no argument, `services.AddScoped<IFoo, Foo>()`, or the last
`typeof` of the form whose every argument is a `typeof`; a keyed method's key counts as no argument in either. A
registration that passes a factory or an instance records nothing.

A call written on a type, `Strings.Join(a)`, or on a local, a parameter, a field or a property the file declares with
its type, `user.Save()`, binds a member of that type or one it inherits. A call written on `this` or `base` binds a
member of the caller's class or of its base. A base is the type that the innermost namespace or type around the class
declares by that name, or that a using directive brings there. A bare name binds the member that the class around it
declares in any of its parts, else the one that the nearest base declares, wherever its file sits. A call on a field or
a property of another name, written in lower case or after `_`, binds a member of the type a base class declares it as.
A capitalized name that no local and no member of a type of the file takes reads as a type, an inherited property's
among them.

A call on any other value, a call's result among them, binds only the one method of its name, as a guess where the
caller shares that name, or the one method of the name that the files its using directives import declare. So does a
call of a method the class of its receiver neither declares nor inherits. That is how an extension method of an imported
namespace binds.

A value of a predefined type, `string` or `int`, or of an array is of a class outside the repository. A call that no
member answers on a value of such a class binds the extension method of its name whose `this` parameter's type names
that class: `s.Twice()` binds `Twice(this string s)`, and `s.StartsWith(p)` binds no method of the repository. Where the
class is a .NET library type the crate lists, an extension of a type it converts to answers too. An extension method
called through its class, `Strings.Twice(s)`, binds too, and takes its `this` parameter's value as an argument.

A call that several overloads of a method in one declaration of its type take by its count of arguments binds the one
that the types of its arguments select, as the implicit conversions of C# tell. The file states the type of a literal, a
creation, a cast, `typeof`, `nameof`, `this`, a comparison, a string concatenation or a negation of values whose types
keywords name, and a local, a parameter, a field or a property declared with its type; of a lambda it states the count
of its parameters and whether it gives a value. The graph reads the type of an inherited member and of a member of a
typed value through the members it holds. An argument of no known type, or of one the graph cannot tell to convert,
rules no overload out, and a constant that may be zero rules out no enumeration. Where the arguments leave several and
none is better than each other, where they leave none, and where one names its parameter, the call binds the first
overload that takes its count, as likely.

A construction that names its type reaches, beside its class, the constructor that the types of its arguments select in
the same way. The class stands for its primary constructor. Where the types select none, the construction reaches each
constructor that takes its count of arguments, as likely where several do. A `new()` that names no type reaches nothing
([#2587](https://github.com/GaijinEntertainment/kartta/issues/2587)).

A `this(...)` or a `base(...)` reaches the written constructor that the types of its arguments select, and not the
class. It reaches no primary constructor ([#2585](https://github.com/GaijinEntertainment/kartta/issues/2585)).

The comparison leaves out some rules of the language, so a call can bind the wrong method with no mark:

- An overload that stands in a branch of an `#if` which the build leaves out counts as any other
  ([#2606](https://github.com/GaijinEntertainment/kartta/issues/2606)).
- The constraint `new()` rules no overload out ([#2607](https://github.com/GaijinEntertainment/kartta/issues/2607)).
- Of a class in several parts, the overloads of one part are compared
  ([#2584](https://github.com/GaijinEntertainment/kartta/issues/2584)).
- A method that the caller cannot call counts as any other
  ([#2579](https://github.com/GaijinEntertainment/kartta/issues/2579)).
- `Span<T>` ranks level with `ReadOnlySpan<T>`, and an overload that is not generic ranks ahead of one that needs no
  default ([#2577](https://github.com/GaijinEntertainment/kartta/issues/2577)).
- A call on another value can bind a method of the caller's own file
  ([#2583](https://github.com/GaijinEntertainment/kartta/issues/2583)).
- A member that does not take the arguments stands ahead of the extension that runs
  ([#2581](https://github.com/GaijinEntertainment/kartta/issues/2581)).

A call bound to a method reaches each method of a class below that overrides or implements it. That is a method whose
parameters take the same types. A name that reads as a type parameter of the base, `T` or `T` and a word, `TKey`, takes
any type. A method implements an interface's only where it is `public` or an explicit implementation, the latter of the
interface it names alone. A bare name binds no explicit implementation, as C# reaches one only through its interface. An
override has the access of the member it overrides, or is `protected` where that one is `protected internal`. Below a
method or a property that a class declares anew with such an access, `new virtual`, it overrides none above that class.
Where the two write a parameter's type differently, `int?` and `int` or `Fx.Key` and `Key`, they may be two methods, and
the override keeps both. A use bound to a property reaches in the same way each property that overrides it, or
implements it with the same type, and gives the accessor the use runs a body. A use keeps no type arguments, so one on a
`Context<Order>` reaches an implementation of `Context<Invoice>` too. A use on `base` reaches none of them.

A property is one symbol that holds the code of its accessors. A walk goes on from a reader to what the get accessor
calls, from a writer to what the set or init accessor calls, and from `+=` or `++` to both. What the property's
initializer calls runs with the constructor, so a walk reaches it from the property and from no use.

A call of a local, of a field or a property of a type around the call, which holds a delegate, or of a local function
records no call, and neither does `nameof`.

A type names a class by its last name, `User` for `Fx.Models.User`. A using alias names it by the type it stands for.
Only the receiver of a use keeps the namespaces and the types that qualify it, which tell the class from its namesakes.

A field or a property is a use when it is read or written by its simple name, through `this` or `base`, or on a value
whose type the file names. A type is a use when it is named in a declaration, a base list, a type argument, a cast,
`as`, `typeof` or an attribute. An attribute names its class with the `Attribute` suffix, and one written `[@Note]` the
class `Note`.

An assignment in an object initializer, `new User { Name = n }`, writes the member of the class created. A type whose
name a type around it gives a field or a property, `Color` beside `public Color Color`, records no use.

A member read or written on any other value, a lambda's parameter or a call's result among them, binds only the one
field or property of its name its own file declares. That binding is likely where the repository holds no other of the
name, and else a guess.

## Resolution

A using directive of a namespace, `using Fx.Core.Models;`, includes the C# files of the directories that hold the
namespace:

- Those under the directory of the project file its leading segments name, `src/Fx.Core` for `Fx.Core.csproj`, the
  longest such name first.
- Those under the importing file's namespace root, the directory its own path and namespace leave, `src` for
  `src/Fx/Web/App.cs` in `Fx.Web`.

Each remaining segment names a directory or a dotted part of one. The types of those directories are in the file's
scope, as those of its own directory are.

A static using directive and an alias include the file of the type's name in a directory of its namespace. A type of the
global namespace is looked for in the importing file's directory and in each one above it. An alias of a namespace
includes the namespace's files.

A directive inside a namespace names what the innermost namespace around it holds under that name: `using Models;` in
`Fx.Core` names `Fx.Core.Models`, else `Fx.Models`, else `Models`. A directive written with `global::` names what the
global namespace holds. A directive that reaches no file of the repository is an import as written.

A file is test code when it lies under a `test` or `tests` directory, or under one whose name ends in `Test` or `Tests`,
or when its own name ends so. A file whose opening comments say that a tool generated it is
generated code.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
