"""usage: probe.py <tree> < <questions>

A question is a line [file, line, name]; its answer the line [[file, line, name], [definition, ...], reason], as
harness/lib/judge.py reads it. A definition is [file, first line, line of its name]. A question at line 0 asks for the
files that the imports of its file lead to.

It reads names as the language binds them, from the syntax alone: a name by its scope, an import by the finders of
importlib, a member of a class by the __mro__ that the interpreter gives a class on the same bases. No module of the
tree runs. `sys.path` is the directory of the file where that is no package, the standard library, the directories above
that are no package, and the one directory of the tree that holds a package of the name. A tree that holds the standard
library is read with its own.
"""
import ast
import builtins
import functools
import importlib
import json
import os
import sys
import sysconfig
import warnings
from collections import defaultdict
from importlib.machinery import FileFinder, SourceFileLoader
from pathlib import Path
from typing import NamedTuple

ROOT = Path(sys.argv[1]).resolve()
STDLIB = ROOT / "Lib" if (ROOT / "Lib" / "os.py").exists() else Path(sysconfig.get_path("stdlib"))
FUNCTIONS = (ast.FunctionDef, ast.AsyncFunctionDef)
BY_TYPE = "only the type of its value tells"
MAY_BRING = "a star import that leads out of the tree may bring the name"


class Binding(NamedTuple):
    name: str
    node: ast.AST
    statement: ast.stmt
    scope: "Scope"

    def is_sure(self):
        """Whether the scope always runs it, and it takes nothing of an earlier binding, as @size.setter does."""
        parts = getattr(self.statement, "decorator_list", None) or [getattr(self.statement, "value", None)]
        body = getattr(self.scope.node, "body", None)
        return isinstance(body, list) and self.statement in body and not any(
            isinstance(node, ast.Name) and node.id == self.name for part in parts if part for node in ast.walk(part))


class Scope:
    def __init__(self, node, parent, module):
        self.node, self.parent, self.module = node, parent, module
        self.names, self.given, self.elsewhere = defaultdict(list), defaultdict(list), {}

    def is_class(self):
        return isinstance(self.node, ast.ClassDef)


class Definition(NamedTuple):
    """What a name leads to in a source. An instance and a `super()` have the scope of their class."""
    kind: str
    binding: Binding
    scope: Scope = None


class Package(NamedTuple):
    """A module by its file, None for a namespace package, with the directories of its submodules."""
    path: str
    locations: list


class Native(NamedTuple):
    """What a name leads to in the interpreter: an object of it, or NOT_INSTALLED."""
    value: object


NOT_INSTALLED = object()


class Module(ast.NodeVisitor):
    """The scopes of a file, and the names that each line writes."""

    def __init__(self, path):
        self.path, self.stars, self.imports, self.written, self.inner = path, [], [], defaultdict(list), {}
        with warnings.catch_warnings(action="ignore"):
            tree = ast.parse(Path(path).read_bytes())
        self.scope = self.top = Scope(tree, None, self)
        self.statement = None
        self.visit_all(tree.body)

    def visit(self, node):
        outer = self.statement
        if isinstance(node, ast.stmt):
            self.statement = node
        super().visit(node)
        self.statement = outer

    def visit_all(self, nodes):
        for node in nodes:
            if node:
                self.visit(node)

    def bind(self, name, node):
        scope = self.scope
        while name in scope.elsewhere:
            scope = self.top if scope.elsewhere[name] is ast.Global else scope.parent
        scope.names[name].append(Binding(name, node, self.statement, scope))

    def visit_inside(self, node, parameters, body):
        self.scope = self.inner[node] = Scope(node, self.scope, self)
        for parameter in parameters:
            self.bind(parameter.arg, parameter)
        self.visit_all(body)
        self.scope = self.scope.parent

    def visit_function(self, node):
        args = node.args
        parameters = [*args.posonlyargs, *args.args, *args.kwonlyargs, *filter(None, (args.vararg, args.kwarg))]
        self.visit_all([*getattr(node, "decorator_list", ()), *args.defaults, *args.kw_defaults,
                        *(parameter.annotation for parameter in parameters), getattr(node, "returns", None)])
        if isinstance(node, FUNCTIONS):
            self.bind(node.name, node)
        self.visit_inside(node, parameters, node.body if isinstance(node, FUNCTIONS) else [node.body])

    visit_FunctionDef = visit_AsyncFunctionDef = visit_Lambda = visit_function

    def visit_ClassDef(self, node):
        self.visit_all([*node.decorator_list, *node.bases, *node.keywords])
        self.bind(node.name, node)
        self.visit_inside(node, (), node.body)

    def visit_comprehension_of(self, node):
        first, *rest = node.generators
        self.visit(first.iter)
        results = (node.key, node.value) if isinstance(node, ast.DictComp) else (node.elt,)
        self.visit_inside(node, (), [first.target, *first.ifs, *rest, *results])

    visit_ListComp = visit_SetComp = visit_DictComp = visit_GeneratorExp = visit_comprehension_of

    def visit_Import(self, node):
        self.imports.append(node)
        for alias in node.names:
            self.written[alias.lineno].append((alias, node))
            if alias.name == "*":
                self.stars.append(node)
            else:
                self.bind(alias.asname or alias.name.split(".")[0], alias)

    visit_ImportFrom = visit_Import

    def visit_Global(self, node):
        if self.scope is not self.top:
            self.scope.elsewhere.update(dict.fromkeys(node.names, type(node)))

    visit_Nonlocal = visit_Global

    def visit_Name(self, node):
        self.written[node.lineno].append((node, self.scope))
        if isinstance(node.ctx, ast.Store):
            self.bind(node.id, node)

    def visit_Attribute(self, node):
        self.written[node.end_lineno].append((node, self.scope))
        self.visit(node.value)
        if isinstance(node.ctx, ast.Store) and isinstance(node.value, ast.Name):
            held = holder(node.value.id, self.scope)
            if held and (owner := class_of_first_parameter(held.names[node.value.id][0])):
                owner.given[node.attr].append(Binding(node.attr, node, self.statement, held))

    def visit_named(self, node):
        if name := getattr(node, "name", None) or getattr(node, "rest", None):
            self.bind(name, node)
        self.generic_visit(node)

    visit_ExceptHandler = visit_MatchAs = visit_MatchStar = visit_MatchMapping = visit_named


def holder(name, scope):
    """The scope whose binding of the name a read in `scope` takes."""
    at = scope
    while at:
        if name in at.elsewhere:
            at = at.module.top if at.elsewhere[name] is ast.Global else at.parent
            continue
        if name in at.names and (at is scope or not at.is_class()):
            return at
        at = at.parent
    return None


def class_of_first_parameter(binding):
    """The class whose instance, or which itself, a method's first parameter holds."""
    method = binding.scope
    if not isinstance(method.node, FUNCTIONS) or not method.parent.is_class():
        return None
    args = [*method.node.args.posonlyargs, *method.node.args.args]
    is_static = any(isinstance(each, ast.Name) and each.id == "staticmethod" for each in method.node.decorator_list)
    return method.parent if args and binding.node is args[0] and not is_static else None


def latest(bindings):
    """The bindings that can hold once their scope has run: the last one that it always runs, and those after it."""
    for at in range(len(bindings) - 1, -1, -1):
        if bindings[at].is_sure():
            return bindings[at:]
    return bindings


@functools.cache
def load(path):
    """The module of a file, None for one that this Python cannot parse."""
    try:
        return Module(path)
    except (SyntaxError, ValueError):
        return None


@functools.cache
def finder(directory):
    return FileFinder(directory, (SourceFileLoader, [".py", ".pyi"]))


def locate(locations, parts):
    for part in parts:
        specs = [spec for at in locations if (spec := finder(str(at)).find_spec(part))]
        whole = next((spec for spec in specs if spec.loader), None)
        if not specs:
            return None
        locations = (whole.submodule_search_locations or []) if whole else [
            at for spec in specs for at in spec.submodule_search_locations]
    return Package(whole.origin if whole else None, locations)


@functools.cache
def package_parents():
    """The directories that hold a module of each name, and whether it is a package."""
    found = defaultdict(set)
    for at, directories, files in os.walk(ROOT):
        directories[:] = [name for name in directories if not name.startswith(".")]
        if "__init__.py" in files:
            found[Path(at).name, True].add(Path(at).parent)
        else:
            for name in files:
                if name.endswith(".py"):
                    found[name[:-3], False].add(Path(at))
    return {key: [at for at in held if not (at / "__init__.py").exists()] for key, held in found.items()}


@functools.cache
def search_path(directory):
    above = [at for at in (directory, *directory.parents) if at.is_relative_to(ROOT)]
    roots = [at for at in above if not (at / "__init__.py").exists()]
    own = roots[:1] if roots[:1] == [directory] else []
    return [*own, STDLIB, *roots[len(own):]]


def imported(path, name):
    """The module that an absolute import of a dotted name in the file at `path` leads to."""
    parts = name.split(".")
    found = [hit for at in search_path(Path(path).parent) if (hit := locate([at], parts))]
    if found:
        return next((hit for hit in found if hit.path), found[0])
    if parts[0] in sys.stdlib_module_names:
        try:
            return Native(importlib.import_module(name))
        except ImportError:
            return Native(NOT_INSTALLED)
    packages = package_parents().get((parts[0], True), [])
    if len(packages) == 1:
        return locate(packages, parts) or "the package holds no such module"
    if packages or (parts[0], False) in package_parents():
        return "the tree holds the module in a directory that may not be on sys.path"
    return Native(NOT_INSTALLED)


def source_of(path, statement):
    """The module that a from-import in the file at `path` takes names from."""
    if not statement.level:
        return imported(path, statement.module)
    parts = statement.module.split(".") if statement.module else []
    package = Path(path).parents[statement.level - 1]
    if parts:
        return locate([package], parts) or "the package holds no such module"
    own = package / "__init__.py"
    return Package(str(own) if own.exists() else None, [package])


def leads_to(binding, seen=()):
    """What a binding holds: a Definition, a Package, a Native, or a reason why no syntax tells."""
    path, node = binding.scope.module.path, binding.node
    if isinstance(node, ast.alias):
        if isinstance(binding.statement, ast.ImportFrom):
            yield from taken(source_of(path, binding.statement), node.name, seen)
        else:
            yield imported(path, node.name if node.asname else node.name.split(".")[0])
    elif isinstance(node, ast.ClassDef):
        yield Definition("class", binding, binding.scope.module.inner[node])
    else:
        yield Definition("name", binding)
        yield from assigned(binding)


ASSIGNED = {}


def assigned(binding):
    """What `name = other` and `name = module.other` give the name; nothing where a chain of them leads back here."""
    statement = binding.statement
    if binding.node not in ASSIGNED and isinstance(statement, ast.Assign) and binding.node in statement.targets:
        ASSIGNED[binding.node] = []
        given = value_of(statement.value, binding.scope)
        ASSIGNED[binding.node] = [each for each in given if not isinstance(each, str)]
    return ASSIGNED.get(binding.node, [])


def taken(source, name, seen=()):
    """What a module holds under a name."""
    if isinstance(source, str):
        yield source
    elif isinstance(source, Native):
        yield attribute_of(source, name)
    elif (source.path, name) in seen:
        yield locate(source.locations, [name]) or "the imports of the name lead back to themselves"
    else:
        seen = (*seen, (source.path, name))
        module = load(source.path) if source.path else None
        if source.path and not module:
            yield "its module does not parse"
        elif module and name in module.top.names:
            for binding in latest(module.top.names[name]):
                yield from leads_to(binding, seen)
        else:
            starred = by_star(module, name, seen) if module else ["its module writes no such name"]
            submodule = isinstance(starred[0], str) and locate(source.locations, [name])
            yield from [submodule] if submodule else starred


def is_taken_by_star(source, name):
    """Whether `import *` takes a name of a module; a computed __all__ is read as holding each name."""
    module = load(source.path) if isinstance(source, Package) and source.path else None
    listed = module.top.names.get("__all__") if module else None
    if not listed:
        return not name.startswith("_")
    try:
        return len(listed) > 1 or name in ast.literal_eval(getattr(listed[0].statement, "value", None))
    except ValueError:
        return True


def by_star(module, name, seen=()):
    """What a name leads to through the star imports of a module, the last one that holds it, or why none does."""
    reason = "its module writes no such name"
    for star in reversed(module.stars):
        source = source_of(module.path, star)
        if not is_taken_by_star(source, name):
            continue
        found = list(taken(source, name, seen))
        if not any(isinstance(each, str) or each == Native(NOT_INSTALLED) for each in found):
            return found
        if MAY_BRING in found or isinstance(source, str) or source == Native(NOT_INSTALLED):
            reason = MAY_BRING
    return [reason]


def attribute_of(native, name):
    if native.value is NOT_INSTALLED:
        return native
    return Native(getattr(native.value, name)) if hasattr(native.value, name) else "its type has no such member"


def name_leads_to(node, scope):
    held = holder(node.id, scope)
    if held:
        bindings = held.names[node.id]
        read_at = node.lineno, node.col_offset
        before = [each for each in bindings if (each.node.lineno, each.node.col_offset) <= read_at]
        for binding in latest(before if held is scope and before else bindings):
            yield from leads_to(binding)
    else:
        starred = by_star(scope.module, node.id)
        is_builtin = isinstance(starred[0], str) and hasattr(builtins, node.id)
        yield from [Native(getattr(builtins, node.id))] if is_builtin else starred


def value_of(node, scope):
    """What an expression in front of a dot, a base class or the value of an assignment holds."""
    if isinstance(node, (ast.Name, ast.Attribute)):
        for found in name_leads_to(node, scope) if isinstance(node, ast.Name) else member(node, scope):
            if not isinstance(found, Definition) or found.kind == "super":
                yield found
            elif owner := class_of_first_parameter(found.binding):
                yield Definition("instance", found.binding, owner)
            elif not assigned(found.binding):
                yield found
    elif isinstance(node, ast.Subscript):
        yield from value_of(node.value, scope)
    elif isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id == "super" and not node.args:
        while scope and not (isinstance(scope.node, FUNCTIONS) and scope.parent.is_class()):
            scope = scope.parent
        yield Definition("super", None, scope.parent) if scope else BY_TYPE
    else:
        yield BY_TYPE


def member(node, scope):
    for value in value_of(node.value, scope):
        if isinstance(value, Package):
            yield from taken(value, node.attr)
        elif isinstance(value, Native):
            yield attribute_of(value, node.attr)
        elif isinstance(value, Definition) and value.scope:
            yield from inherited(value, node.attr)
        else:
            yield value if isinstance(value, str) else BY_TYPE


def inherited(value, name):
    order = built(value.scope)
    if not order:
        yield "its bases have no consistent order"
        return
    for each in order.__mro__[value.kind == "super":]:
        source = vars(each).get("source", each)
        if source is NOT_INSTALLED:
            yield "a base class is not found, as where a package is not installed"
            return
        if not isinstance(source, Scope):
            if name in vars(source):
                yield Native(vars(source)[name])
                return
        elif found := [*latest(source.names.get(name, [])), *source.given.get(name, [])]:
            for binding in found:
                yield from leads_to(binding)
            return
    yield "no class of its order writes the name"


@functools.cache
def mirrored(native):
    """A plain class in the place of one of the interpreter, whose metaclass and __init_subclass__ would run."""
    bases = tuple(map(mirrored, native.__bases__))
    return type(native.__name__, bases, {"source": native}) if bases else native


@functools.cache
def built(scope):
    """A class of the interpreter on the bases that a class statement writes, for its __mro__ alone."""
    bases = []
    for node in scope.node.bases:
        found = list(value_of(node, scope.parent))
        base = found[0] if len(found) == 1 else None
        if isinstance(base, Definition) and base.kind == "class" and base.scope is not scope:
            bases.append(built(base.scope))
        elif isinstance(base, Native) and isinstance(base.value, type):
            bases.append(mirrored(base.value))
        else:
            bases.append(type("unknown", (), {"source": NOT_INSTALLED}))
    try:
        return type(scope.node.name, tuple(bases), {"source": scope})
    except TypeError:
        return None


def place_of(found):
    """Where a source writes what a name leads to; nowhere for a parameter, which can share the line of its function."""
    if isinstance(found, Package):
        return found.path and (found.path, 0, 1)
    if not isinstance(found, Definition) or found.kind == "super" or isinstance(found.binding.node, ast.arg):
        return None
    node = found.binding.node
    first = min(each.lineno for each in (found.binding.statement, *getattr(node, "decorator_list", [])))
    return found.binding.scope.module.path, first, node.end_lineno if isinstance(node, ast.Attribute) else node.lineno


def spells(node, name):
    return name in (getattr(node, "id", None), getattr(node, "attr", None), getattr(node, "name", None),
                    getattr(node, "asname", None))


def answer(path, line, name):
    module = load(str(ROOT / path)) if (ROOT / path).is_file() else None
    if not module:
        return [], "the tree holds no such file that parses"
    if line == 0:
        found = [each for statement in module.imports for each in files_of(module.path, statement)]
    else:
        here = module.written.get(line, [])
        found = []
        for node, scope in [each for each in here if spells(each[0], name)] or here:
            if isinstance(node, ast.alias):
                found += leads_to(Binding(name, node, scope, module.top))
            else:
                found += name_leads_to(node, scope) if isinstance(node, ast.Name) else member(node, scope)
        if not here:
            found.append("the line writes no name")
    places = {(os.path.relpath(at, ROOT).replace(os.sep, "/"), first, last)
              for at, first, last in filter(None, map(place_of, found))}
    return sorted(places), next((each for each in found if isinstance(each, str)), None)


def files_of(path, statement):
    """The modules that an import statement runs: each package on the way to a module, and a submodule it takes."""
    if isinstance(statement, ast.Import):
        for alias in statement.names:
            parts = alias.name.split(".")
            yield from (imported(path, ".".join(parts[:count])) for count in range(1, len(parts) + 1))
        return
    source = source_of(path, statement)
    yield source
    for alias in statement.names:
        if isinstance(source, Package) and (submodule := locate(source.locations, [alias.name])):
            yield submodule


def main():
    sys.setrecursionlimit(20000)
    for question in sys.stdin:
        place = json.loads(question)
        print(json.dumps([place, *answer(*place)]))


if __name__ == "__main__":
    main()
