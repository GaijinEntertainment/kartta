# kartta-lang-jsts

TypeScript, TSX, JavaScript and the script of a Vue component for the kartta code graph.

The crate implements `kartta_lang::Language` for `TypeScript`, `Tsx` and `JavaScript`, one per tree-sitter grammar. The
three share one walk and one family, `jsts`, so the `.tsx` components of a frontend and the `.ts` modules they import
resolve against each other in one graph.

A fourth, `Vue`, joins the family with the `<script>` and `<script setup>` blocks of a `.vue` file. It parses them as
one program with the grammar their `lang` names, at their lines in the file. Beside a `<script setup>` block the
template records, at file scope, the script's names its expressions and component tags spell, so a handler only the
template calls is in use. A `v-for` alias or a slot's parameter that shadows such a name counts as the name.

## What a file extracts to

A file yields its functions, classes, interfaces, type aliases, enums and namespaces. Each member is qualified by the
chain of names around it, a variable or a constant a namespace declares included. A parameter that a class's constructor
declares with `public`, `private`, `protected`, `readonly` or `override` is a field of the class, as one the class's
body declares is.

A function bound to a name owns the calls in its body: an arrow in a `const`, a function wrapped in `memo` or
`useCallback`, an object property, a class field. So does a `describe`, `it` or `test` registration, named by its
description, and a bare lifecycle hook such as `beforeEach`, named by the hook. No call or use of either name binds
them.

A declared class owns the calls of its body outside those functions, in a field's initializer, a decorator or a static
block, where `this` names the class. A class expression's body makes them as the name that binds it, `Box` in
`const Box = class {}`.

A class records the base its `extends` names as written, in JavaScript as in TypeScript: `Base` for `extends Base` and
`ns.Base` for `extends ns.Base`. An expression that names no class, `mixin(Base)` or `null`, records nothing, and a
class expression a declarator binds records no base.

CommonJS export assignments are not modelled.

## Calls and uses

A capitalised JSX tag is a call of its component, and `new Foo()` is a call of `Foo`.

A call on `this` names the class as its receiver in a method, a function a class field holds and a class body outside
them. An arrow function keeps the `this` of the scope it is written in. Any other function gives a `this` of no known
type, so a call on it names none.

A call on a name that no declaration shows to be a value, as a class or an import, records the name with `.` at its
end, `Shape.` for `Shape.make()`, so it differs from a call on a value of type `Shape`. `this`, a value's type and a
name that `import * as` binds have no such ending. `ns.Shape.make()` records the whole name before the last dot,
`ns.Shape.`, where `ns` is a name that an import or a `require` binds, or a function or a class of the file's top level,
and none where `ns` is any other name, as an ordinary `const ns`. A call on a name that starts with an upper-case letter
and that neither the file nor its imports declare, as `JSON.parse()`, binds nothing, unless the repository holds a type
of that name, or a `parse` whose owner is a `JSON`.

A call on a value the file declares before it, a parameter or a variable, names none inside the scope that declares it,
because a value's name names no type. These values are the exceptions and name their type:

- A parameter or a variable written as one name with an annotation. It names the types of the annotation, one or those
  of a union. A parameter with no annotation takes one from its function's context, an annotation the file writes.
  `null`, `undefined`, a primitive, a literal, an array, a tuple, a function type and a constructor type are left out. A
  call binds the member that one of the types declares or inherits, and is ambiguous where several have different ones.
  A call on types the repository does not hold, `p: Buffer` or `p: string`, binds nothing.
- A type of the annotation can have no name to give: a type parameter, an object type, `any`, `unknown`, `object`, and
  an alias of the standard library that makes its type from its arguments, as `Readonly` and `ReturnType` do. An alias
  is told by its spelling, so a generic type of the same name that the repository declares counts as one. Where no other
  type declares or inherits the member, the call binds as one on a value that names no type.
- A variable written as one name whose `new` spells its type, as `new Shape()` does unless `Shape` is a parameter, or
  a variable of a function or of a block, and `new ns.Shape()` unless the file declares `ns` as a value, a parameter or
  a variable. A `new` or an object literal goes ahead of an annotation that spells no single name. Any annotation goes
  ahead of a call, an alias alone as `Readonly<Shape>` too, unless only types with no name to give are left of it.
- A variable written as one name that a call initializes. It names the types the call's return annotation names, one or
  those of a union, where the call's definition has one. An alias such as `Readonly` names itself there. Where the
  repository holds none of those types, a call on the variable binds nothing; a single type the repository holds keeps
  every tier.

A call on a `new`, `new Shape().area()`, names what one on a variable with no annotation that the `new` initializes
names, but in a generated file it names none.

A `!` asserts nothing of the type, so `p!` names what `p` names, and `opened()!` what `opened()` names.

A call on a field of `this`, `this.shape.area()`, names the types a parameter with the field's annotation names. The
class around the call declares the field, above the call or below it: a static property for a call in a static member,
and any other property or a parameter property of the constructor for a call in any other member. A field without an
annotation has a type where a `new` of a named class that the file declares or imports initializes it,
`shape = new Shape()`, or a call whose function has a return annotation; any other initializer gives no type. A field
declared under a computed name and one a base class declares name no type. A function that declares its own `this` reads
no field, nor does a function expression a field holds. A call in a class's `extends` clause, in a member's decorator or
in a member's computed name reads no field of that class.

A call on a value that names no type can mean the definition of its name in the file, or one the repository does not
hold: `$(el).contents()` beside a `contents` method. So it binds the file's definition as likely, or
as a guess where that definition is the function the call is made from or a member of its class.

As a receiver a `var` counts for the block that declares it only. So a call on it after that block keeps the name,
though a use of it is a use of a module-level value as below.

A variable, a constant or a function a function body declares by one name, unless a class is its value, is local to that
body. No use binds it. A call of its name inside the scope that declares it calls it. A read or a call of a namesake the
module declares never binds it.

A function an object literal holds as a property or a method is local to the code around it too. Outside its body such a
function is reached only by a call through a receiver or by a bare call of a parameter or of a name a pattern binds,
each of which calls a value. A call on the name an `import * as` binds names an export of the module, so it reaches such
a function only where no free definition answers, and only one of the caller's file or of what it imports.

Inside a definition, each read, write and update of a member or a module-level value is a data site. What a member binds
depends on what it is taken on:

- A member on `this` binds the class around the method, or a base found without a guess.
- A member on a value whose declaration spells one type binds a member of that type. Such a value is a parameter
  `p: Props`, a `const cfg: Config` or a `new Pool()`, or a parameter its context types. Where the declaration spells a
  union, `p: Props | undefined`, the member binds in the one type of the union that has it, or in the one type that
  several of them inherit it from. It binds nowhere where the types have different members of the name. A type the
  repository does not hold counts for none.
- A member on a field of `this` binds a member of the type that a call on the field is looked up in. A member on a cast,
  `(p as Props).name`, binds a member of the type the cast names. Parentheses around a value change neither rule.
- A member on a field of another value whose type the file shows, `holder.shape.name`, binds a member of the type that
  the field holds. The field can be a getter, and a base can declare it. A member on a field of a field, `a.b.c.name`,
  binds nothing.
- A member on the result of a call, `find(id).name`, or on a variable the call initializes, binds a member of the type
  the call's return annotation names. A call whose definition has no return annotation gives no type. In a generated
  file, a member on the result itself binds nothing.
- A member on a class or an import binds by its name.

A key of an object literal writes a field where the literal's type is written beside it, as an annotation, `as` or
`satisfies`. A member of a value of no known type is recorded and binds nothing, because a value built from a literal or
an inline type makes the file's one field of the name a namesake.

A use of a variable or a constant the file imports or declares at module level, before its declaration too, binds that
declaration, the one imported module that declares it, or a re-export of it. So does a function or a class the file
declares at its top level, taken as a value.

A `var` that a block outside every body declares is a module-level value, as ECMAScript scopes it. So is a function such
a block declares in a script that is not strict code, one with no `import`, no `export` and no `"use strict"`.

Outside every definition, at file scope, a use of those names is recorded too, keeping its name alone, and a member is
not.

The conventions name the methods that ECMAScript's built-in objects and the DOM give a value, so a member call of one,
`line.trim()` or `node.addEventListener()`, binds a member of the name and no free function of the repository.

## Resolution

The resolver reads the repository's `tsconfig.json`, `jsconfig.json` and `package.json` files, outside `node_modules`
and `vendor`, and the files those configs extend or reference. It resolves a specifier the way the TypeScript compiler
and bundlers do:

- Relative paths with their extensions and `index` files.
- The ESM `./m.js` spelling of a `.ts` source.
- `paths` and `baseUrl`, a config's own or inherited through any number of `extends` steps. A config inherits nothing
  from an `extends` that names a package or an absolute path.
- A root-relative `/scripts/m.js` that a config's `paths` roots at the directory a web server serves.
- `package.json` `imports` and the `exports` of the repository's own packages.
- Vue CLI's `@` alias.
- Vite's `?query` suffixes.

A re-export names the file its specifier resolves to.

A name that an `import` of a package outside the repository binds holds that package's code. So a member call through
it, `<Dialog.Footer>` with `Dialog` from `@chakra-ui/react` or `path.extname()` with `path` from `node:path`, binds no
definition of the repository outside the caller's file. Neither does a call of the name itself, `useState()` with
`useState` from `react`. Where the repository holds a `declare module` of that package, a class or a type imported from
it is the one declared there. `import { Shape as Own }` takes the module's export `Shape`, `import Own` its `default`,
or the module itself where it has none, and `import * as ns` the module. An export that the module takes from another
one gives no type, a default class with no name counts as no `default`, and an `import type Own` binds no name. A
specifier that starts with `.`, `/` or `#` names a file of the repository whether it resolves or not.

A name an import binds, `answer` in `import { answer }` or `direct` in `import { answer as direct }`, binds what the
file it imports exports as `answer`, through that file's re-exports too. A name a file exports under another,
`export { answer as reply }`, reaches `answer`.

A default import binds what the file exports as `default`: a definition, or the name that `export default` gives. Where
the default is an expression, it binds the file's value of the imported name.

A class or a type a file names, `Shape` or `ns.Shape`, is the one the file declares or imports, and an import gives only
what the imported file exports. Where the file neither declares nor imports the name, or the imported file shows no type
of it, a type of the name elsewhere answers as likely.

An alias is the types it names. An alias written exactly `any`, `type Loose = any`, or one that leads to such an alias,
is `any`: a call on a value of it, and a use of a property, go the way of one on a value written `any`. `(any)` and
`any | undefined` are no such alias.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
