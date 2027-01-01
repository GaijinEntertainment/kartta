# kartta-lang-php

PHP for the kartta code graph: the classes, interfaces, traits, enums, functions and methods of PHP source, the calls
between them, and the files a file includes or names in a `use`.

`Php` implements the `kartta_lang::Language` contract over the `tree-sitter-php` grammar. It claims every file whose
extension is `php` or `phtml`, in any case.

## What a file extracts to

A function, a method, a type, a property, a constant, a promoted constructor parameter, an enum case and a closure
assigned to a variable are symbols. Each is qualified by the namespace in effect: `App\Service` for a class and
`App\Service::greet` for its method, whose owner is `Service`.

An anonymous class is a class named by the callable that creates it and the variable or property it is assigned to,
`{testRun·job}`. It owns its members.

A class takes the class it extends, the interfaces it implements and the traits it `use`s as parents. A member is
exported unless it is `private`.

## Calls and uses

A call records its receiver. For a member call that is the variable, or the anonymous class the caller assigned to that
variable. For a static call it is the scope, by the name PHP compiles a qualified one to. For a call on a value that
another call returned, `$this->pool()->get()`, it is the path of calls to the value, and the call binds the method of
the class that `pool` declares as its return type. A variable that such a call set does the same up to its next write.
Where the receiver is any other expression, the call records the empty receiver. A member or a static call binds a
member and never a free function.

A closure assigned to a variable makes the calls in its body. PHP finds it through the variable alone, so no call and no
callable string of its name binds it. `$f()` calls the closure that its function assigned to `$f`, or that a closure
around it took from there by value, up to the next write that the walk reads, and is no recorded call for any other
value. Two writes stay unseen, and past them the call can name a closure that does not run: a function writes the `$f`
it takes by reference, or a closure that takes its own variable by reference runs after a later write of it.

A static call's scope that names one class ends in `::`, `Logger::` for `Logger::log()` and `self::` for `self::log()`,
so `self::log()` differs from a call on a value typed `self`. A value's type, `static`, `parent` and a trait's `self`
have no such ending.

A construction of a named class, however spelled, calls that class and `__construct` on the name PHP compiles it to. It
binds the class and the constructor it holds or inherits, or nothing for a class outside the tree. A construction of an
anonymous class calls that class.

A static call's scope written as a bare name other than `self`, `static` and `parent` names a class. So a static call on
a class the graph does not hold, `Mockery::mock()`, binds only through the file's `use` imports and includes, never a
namesake method found by its name alone. A variable or an expression scope is not read so.

A function call binds a function by its full name, as PHP does. `\App\run()` and a name that a `use function` imports
mean one function. A plain `run()` means the one of the caller's namespace, or else the one outside every namespace. A
function of the same last name in another namespace binds no such call.

A callable named by a string or an array is a use of what it names: a string in the callable argument of a builtin or
a WordPress hook that takes one, `usort($a, 'cmp')` or `add_action('init', 'boot')`, and an array of a class and a
method, `[$this, 'render']` or `[Cache::class, 'flush']`.

PHP reads a callable string as fully qualified: `'helper'` names the global `helper` and `'App\helper'` the one of
`App`. So a string is a use only where the namespace it spells is the file's own. A bare use binds the function its own
file declares.

## Resolution

An `include` or `require` whose path folds to a constant, from strings, `__DIR__`, `__FILE__`, `.` and `dirname`,
includes the file it names.

A `use` includes the file that the PSR-4 autoload of the repository's `composer.json` files maps it to, or else, for a
`use function` or a `use const`, the file it maps the namespace to. Any other `use` is an import as written.

A file whose name ends in `Test.php`, or one under `test` or `tests` in any case, is test code. A `*.generated.php` or
`*_pb.php` file, or one whose opening comments say that a tool generated it, is generated code.

## Fingerprint

The fingerprint covers the crate's version and source and the grammar's version, node types and table sizes, so a cache
keeps the extractions of each build of this crate apart.
