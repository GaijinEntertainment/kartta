# kartta-lang-cpp

C and C++ for the kartta code graph: definitions, calls and includes extracted through tree-sitter.

`Cpp` implements the `kartta_lang::Language` contract over the tree-sitter C++ grammar, which reads C as well. It claims
`.cpp`, `.cc`, `.cxx`, `.h`, `.hpp`, `.hxx`, `.hh`, `.c`, `.inl` and `.inc` files, in any letter case.

`ObjC` reads Objective-C and Objective-C++ into the same graph: it claims `.m` and `.mm` files, in any letter case, and
`Cpp` reads a file it claims the same way where a line opens an `@interface` or an `@protocol`, an Objective-C header.
The tree-sitter Objective-C grammar locates what C++ cannot read. A copy of the file writes it as C++ on the same lines:
a class as a class, a method as a member named by its selector, `Widget::drawIn:`, and a property as the getter and the
setter it declares, beside a field where a class, not a category or an extension, declares it. The C++ walk reads the
copy. A message send is a member call of its selector, a property's dot syntax on `self` or on a pointer a call of its
getter to read and of its setter to write, `#import` an include, and a block a lambda.
`design-docs/adr/3.229-objc-extraction.md` records the reading and what it leaves out.

## What a file yields

From the bytes alone: functions and methods, classes, structs, unions and enums, type aliases, class data members, and
namespace-scope variables and constants, each qualified the way C++ names it — `ns::f` for a free function in a
namespace, `Widget::area` for a member.

A member call carries the class its operand holds as its receiver: the caller's own class on `this`, and on a local or a
parameter the class its declaration spells, with the scopes it writes, `b::Widget`, and with the template arguments it
writes, `Box<bool>`. In a member, a call on a name the body does not declare, `lock.unlockRead()` or
`this->lock.unlockRead()`, carries the name after its operator, `.lock`, a field's or a namespace's value's, for the
graph to bind through the class of a field it finds. A call on any other operand carries the empty receiver, because a
value's name names no type. A bare call of a name a local, a parameter or a capture of the body declares calls through
the value it holds, a function pointer or a callable, and is not recorded.

Callables carry an identity of scope, parameter types and member qualifiers wherever the walk can establish one without
guessing, so a declaration and its definition meet in the graph and two overloads stay apart.

Function-like macros, trailing annotation macros included, are never mistaken for definitions of their names: a body a
macro's call heads outside every function, a test harness's `TEST(Suite, Case) {` or `SYSCALL_DEFINE3(read, ...) {`, is
a label named by the call as written, which makes the calls and the reads of its body at their lines, which no call
binds and which runs as an entry point, and one whose body holds another such body and no statement,
`TEST_SUITE("s") {`, names a namespace instead, which owns what it holds and makes no call. A declaration's signature
keeps the macros after its parameters, and a definition keeps the body the parser reads apart from it after such a
macro.

A class specialization keeps its head as its signature, `template <> struct Box<bool>`, which tells it from its primary
template. A field of a class type, or a reference or pointer to one, keeps that class, and a type alias of a class keeps
the class it names.

Inside a function's body and its initializer list, each read, write and update of a value is a use: `x.f` and `x->f`
outside a call's callee, `this->f`, a member a constructor's initializer list or a designated initializer sets, and a
bare name that no local, parameter, capture or enclosing template parameter of the body declares before it. A bare name
stays bare, since C++ looks it up in the enclosing class before the namespaces. A member on `this` or in an initializer
list is on the own receiver, and one on a local or a parameter names the type its declaration spells, a pointer's for
`->`, as a member call's receiver names it; any other operand names no type. A qualified name that names a value,
`Config::kLimit` or `&Widget::draw`, uses its last name on the path of its scope, and one written from the root alone,
`::limit`, is bare. A name the walk cannot place — an enumerator, a macro, a value of another file — is kept, for the
graph to bind or leave unbound. A name in an initializer outside every body and lambda, a table of handlers' most
often, is a use at file scope that keeps only the name it spells.

From the path and the repository: each `#include` resolved to the file of the repository it names — the path relative to
the including file, the exact path, the one file whose path ends in it, else of the copies that end in it the one that
holds the including file or shares the most directories with it — with no compiler search path, or kept as an unresolved
import when no file matches or two match equally well, and for a bare name in angle brackets, the spelling of a system
header, that several copies end in and none holds the including file; where no file matches in the specifier's letter
case, the one file that matches it in another ASCII case, by the same paths without ranking copies; and test or
generated code marked by the file's name.

## Parse repairs

Four constructs the grammar cannot reduce take the declarations around them down with them: an empty trailing macro
argument (`CHECK(ptr, )`), an export, `final` or alignment macro beside the class name or around its key
(`class TORRENT_EXPORT torrent : base`, `class Builder FINAL_CLASS {`, `ATTRIBUTE_ALIGNED16(class) btX {`), a macro
alone on its line above a class, a template or a namespace (`JPH_NAMESPACE_BEGIN`) or at a namespace's edges
(`ABSL_NAMESPACE_BEGIN` after `namespace absl {` where a blank or a comment line sets it apart from the code below,
`ABSL_NAMESPACE_END` before its `}`), and a function-like macro where a declaration belongs. So does a conditional whose
first branch leaves a brace open or closes one it did not open, `#ifdef A` `if (x) {` `#else` `if (y) {` `#endif`. Where
the parser reads such an `#else` inside the block the first branch opened, every conditional of that shape in the file
is read with its first branch taken, whatever its condition; where it holds the `#else` inside a larger error, so is
every conditional whose first branch leaves a brace open.

A label right before an `#endif`, `skip:`, takes the directive for its statement; where the parser misreads one, the
label is blanked. A macro that opens a class member, `PX_FORCE_INLINE const Gu::GeometryUnion& get()`, reads as the
member's type and can close the class at that member; where the parser misreads one, the members of that class lose the
macros the parser cannot read past. The entries of a large table, its numbers or, in a parser tree-sitter generates, its
macro calls and enumerators, cost far more tree than the file, so a table's data is blanked too. A file is read as such
a parser when its text before its first brace includes `tree_sitter/parser.h` and defines `LANGUAGE_VERSION`.

The parser reads a repaired copy of the file, the same length as the original, while every name and signature comes from
the original bytes. `design-docs/adr/3.3-cpp-parse-repair.md` records the repairs before the first parse, the grammar
gap left open, and why the extensions claimed are the ones they are; `design-docs/adr/3.169-cpp-second-parse-repairs.md`
and ADR 3.71 record the repairs the first tree's errors call for, and ADRs 3.70 and 3.72 to 3.76 the rules the walk
keeps over the parse; the issues they cite lead to the PRs that measured what each recovers;
`design-docs/adr/3.31-cpp-numeric-tables.md` records the tables.
