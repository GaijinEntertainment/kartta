#!/usr/bin/env python3
"""Read C# pre-processing directives line by line in three-valued logic: in one build a symbol is defined, undefined
or unknown, and each line is selected, not selected, or unknown; and read the builds a C# project configures.

A project's builds are each configuration times each target framework it may build. A build's symbols are those its
`DefineConstants` lists and, in a project that names a `Microsoft.NET.Sdk` SDK, the framework and platform symbols of
its target framework; what the evaluation of its files cannot read is unknown, and counted.

Sources: C# standard `standard/lexical-structure.md` §6.5.1-§6.5.5 (a directive's line, symbols, expressions,
`#define` and `#undef`, the section a group selects); Roslyn
`CSharpCommandLineParser.ParseConditionalCompilationSymbols` (a define list splits at `;` and `,`, each name trimmed);
.NET docs `docs/standard/frameworks.md` "Preprocessor symbols" with `includes/preprocessor-symbols.md` (the framework
and platform symbols),
`docs/core/project-sdk/msbuild-props.md` "DisableImplicitFrameworkDefines" (the switch, and the earlier frameworks a
framework implies), `docs/csharp/language-reference/preprocessor-directives.md` (`DEBUG` and `TRACE`); MSBuild docs
"MSBuild conditions" (the operators, a comparison ignores case, `And` binds before `Or`, an undefined property is
empty), "Conditional constructs",
"Import element" (a path is relative to the importing file), "Customize your build by folder" (the two directory
files), "MSBuild properties" (properties apply in order, a global property overrides the project's), "Common MSBuild
project properties" (`Configuration`); MSBuild `Scanner.cs` (`and` and `or` in any case).
"""

import functools
import re
import xml.etree.ElementTree as ET
from itertools import product


def t_and(a, b):
    if a is False or b is False:
        return False
    return True if a is True and b is True else None


def t_or(a, b):
    if a is True or b is True:
        return True
    return False if a is False and b is False else None


def t_not(a):
    return None if a is None else not a


def agree(values):
    """The one value every possibility gives, or None where they differ or there is none."""
    values = set(values)
    return values.pop() if len(values) == 1 else None


PP_TOKEN = re.compile(r"\s*(\|\||&&|==|!=|!|\(|\)|[^\W\d]\w*)")
PP_SYMBOL = re.compile(r"[^\W\d]\w*")
DIRECTIVE = re.compile(r"[^\S\r\n]*#[^\S\r\n]*(define|undef|if|elif|else|endif)(?!\w)(.*)")


@functools.lru_cache(maxsize=None)
def pp_parse(text):
    """A pre-processing expression as a tree of `||`, `&&`, `==`, `!=` and `not` nodes over symbol names and booleans,
    or None where the grammar does not read it."""
    text, tokens, at = text.split("//")[0].rstrip(), [], 0
    while at < len(text):
        match = PP_TOKEN.match(text, at)
        if not match:
            return None
        tokens.append(match.group(1))
        at = match.end()
    position = 0

    def take(expected=None):
        nonlocal position
        token = tokens[position] if position < len(tokens) else None
        if token is None or expected not in (None, token):
            raise ValueError(token)
        position += 1
        return token

    def primary():
        token = take()
        if token == "(":
            inner = chain(0)
            take(")")
            return inner
        if token == "!":
            return ("not", primary())
        if token in ("true", "false"):
            return token == "true"
        if not PP_SYMBOL.fullmatch(token):
            raise ValueError(token)
        return token

    def chain(level):
        operators = (("||",), ("&&",), ("==", "!="))[level]
        operand = primary if level == 2 else lambda: chain(level + 1)
        left = operand()
        while position < len(tokens) and tokens[position] in operators:
            left = (take(), left, operand())
        return left

    try:
        tree = chain(0)
    except ValueError:
        return None
    return tree if tree is not None and position == len(tokens) else None


def pp_value(node, state):
    if isinstance(node, bool):
        return node
    if isinstance(node, str):
        return state(node)
    if node[0] == "not":
        return t_not(pp_value(node[1], state))
    left, right = pp_value(node[1], state), pp_value(node[2], state)
    if node[0] == "&&":
        return t_and(left, right)
    if node[0] == "||":
        return t_or(left, right)
    return None if left is None or right is None else (left == right) == (node[0] == "==")


def select(lines, initial, unparsed):
    """Each line's selection in one build whose symbols start as `initial` gives them: True, False or None; `unparsed`
    gains the number of each line whose directive's expression does not parse."""
    defined, groups, active, out = {}, [], True, []

    def state(name):
        return defined[name] if name in defined else initial(name)

    def condition(rest):
        tree = pp_parse(rest)
        if tree is None:
            unparsed.add(number)
            return None
        return pp_value(tree, state)

    for number, text in enumerate(lines, 1):
        match = DIRECTIVE.match(text)
        kind = match.group(1) if match else None
        if kind in ("elif", "else", "endif") and not groups:
            kind = None
        if kind == "if":
            out.append(active)
            chosen = condition(match.group(2))
            groups.append([active, chosen])
            active = t_and(active, chosen)
        elif kind in ("elif", "else"):
            outer, taken = groups[-1]
            out.append(outer)
            chosen = condition(match.group(2)) if kind == "elif" else True
            active = t_and(outer, t_and(t_not(taken), chosen))
            groups[-1][1] = t_or(taken, chosen)
        elif kind == "endif":
            active = groups.pop()[0]
            out.append(active)
        else:
            out.append(active)
            name = PP_SYMBOL.match(match.group(2).strip()) if kind else None
            if name:
                value = kind == "define"
                if active is True:
                    defined[name.group(0)] = value
                elif active is None and state(name.group(0)) is not value:
                    defined[name.group(0)] = None
    return out


CORE = [(1, 0), (1, 1), (2, 0), (2, 1), (2, 2), (3, 0), (3, 1), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0),
        (11, 0)]
STANDARD = [(1, 0), (1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (1, 6), (2, 0), (2, 1)]
FRAMEWORK = ["20", "35", "40", "45", "451", "452", "46", "461", "462", "47", "471", "472", "48", "481"]
PLATFORMS = ("ANDROID", "BROWSER", "IOS", "MACCATALYST", "MACOS", "TVOS", "WINDOWS")
FAMILY_SHAPE = re.compile(r"(?:NETFRAMEWORK|NETSTANDARD|NETCOREAPP|NET)(?:\d+(?:_\d+)*)?(?:_OR_GREATER)?")
PLATFORM_SHAPE = re.compile(r"(?:{})(?:\d+(?:_\d+)*)?(?:_OR_GREATER)?".format("|".join(PLATFORMS)))
HYPHEN_SHAPE = re.compile(r"(?:NET|NETCOREAPP)\d+_\d+_(?:{})(?:\d+(?:_\d+)*)?(?:_OR_GREATER)?".format(
    "|".join(PLATFORMS)))


def core(version):
    return f"{'NET' if version[0] >= 5 else 'NETCOREAPP'}{version[0]}_{version[1]}"


LISTED = ({"NETFRAMEWORK", "NETSTANDARD", "NET", "NETCOREAPP"} | {f"NET{digits}" for digits in FRAMEWORK}
          | {f"NET{digits}_OR_GREATER" for digits in FRAMEWORK[:-1]}
          | {f"NETSTANDARD{a}_{b}{tail}" for a, b in STANDARD for tail in ("", "_OR_GREATER")}
          | {core(version) + tail for version in CORE for tail in ("", "_OR_GREATER")})


def framework(tfm):
    """The framework symbols a target framework defines, and its platform; None for a moniker the table does not
    read."""
    tfm = tfm.strip().lower()
    match = re.fullmatch(r"net(\d+)\.(\d+)(?:-([a-z]+)[\d.]*)?|netcoreapp(\d+)\.(\d+)", tfm)
    if match and (match.group(4) or int(match.group(1)) >= 5):
        version = tuple(int(part) for part in (match.group(1, 2) if match.group(1) else match.group(4, 5)))
        named = {"NET", "NETCOREAPP", core(version)}
        return named | {core(older) + "_OR_GREATER" for older in CORE if older <= version}, match.group(3)
    match = re.fullmatch(r"netstandard(\d+)\.(\d+)", tfm)
    if match:
        version = (int(match.group(1)), int(match.group(2)))
        named = {"NETSTANDARD", f"NETSTANDARD{version[0]}_{version[1]}"}
        return named | {f"NETSTANDARD{a}_{b}_OR_GREATER" for a, b in STANDARD if (a, b) <= version}, None
    match = re.fullmatch(r"net(\d{2,3})", tfm)
    if match:
        digits = match.group(1)
        named = {"NETFRAMEWORK", f"NET{digits}"}
        return named | {f"NET{older}_OR_GREATER" for older in FRAMEWORK if tuple(older) <= tuple(digits)}, None
    return None


def implied(name, tfm, generated):
    """Whether the SDK defines `name` as a framework or platform symbol in a build of `tfm`; None where the docs do not
    settle it (a symbol the rules give and the table does not list, as `NET481_OR_GREATER`), or where the framework or
    the switch is unknown."""
    if generated is False:
        return False
    if HYPHEN_SHAPE.fullmatch(name):
        return None
    read = None if tfm is None else framework(tfm)
    if read is None:
        return None if FAMILY_SHAPE.fullmatch(name) or PLATFORM_SHAPE.fullmatch(name) else False
    symbols, platform = read
    if FAMILY_SHAPE.fullmatch(name):
        value = (name in symbols) if name in LISTED else None
    elif platform and name.startswith(re.sub(r"[.-]", "_", tfm.strip().upper().split("-")[0]) + "_"):
        value = None
    elif platform and name.startswith(platform.upper()):
        value = True if name == platform.upper() and name in PLATFORMS else None
    else:
        value = False
    return None if generated is None and value is not False else value


UNSET = frozenset([""])
INHERITED = "\0"
COMPARISON = re.compile(r"'([^']*)'\s*[!=]=\s*'([^']*)'")
COND_TOKEN = re.compile(r"\s*('[^']*'|==|!=|!|\(|\)|\$\([^()]*\)|[\w.\-]+)")


def local(element):
    return element.tag.rsplit("}", 1)[-1] if isinstance(element.tag, str) else ""


class Project:
    """One project file, evaluated once per set of global properties."""

    def __init__(self, path, root, properties):
        self.path, self.root, self.trees, self.unfollowed, self.empty = path, root, {}, set(), set()
        self.unknown, self.compile = set(), 0
        self.properties = properties
        self.configurations = {"debug": "Debug", "release": "Release"}
        self.files = [file for file in (self.nearest("Directory.Build.props"), path,
                                        self.nearest("Directory.Build.targets")) if file]
        for file in self.files:
            self.tree(file)
        top = self.trees[path]
        if top is None:
            raise ValueError(path)
        sdks = [top.get("Sdk")] + [e.get("Name") if local(e) == "Sdk" else e.get("Sdk") for e in top.iter()
                                   if local(e) in ("Sdk", "Import")]
        sdks = [name.split("/")[0].strip() for value in sdks if value for name in value.split(";")]
        self.generates = False if not sdks else True if any(name.startswith("Microsoft.NET.Sdk") for name in sdks) \
            else None

    def nearest(self, name):
        for folder in (self.path.parent, *self.path.parent.parents):
            if (folder / name).is_file():
                return folder / name
            if folder == self.root:
                return None
        return None

    def tree(self, file):
        if file not in self.trees:
            try:
                self.trees[file] = ET.parse(file).getroot()
            except (ET.ParseError, OSError):
                self.trees[file] = None
                return None
            for element in self.trees[file].iter():
                if local(element) == "Compile":
                    self.compile += 1
                for left, right in COMPARISON.findall(element.get("Condition") or ""):
                    for spelled, literal in ((left, right), (right, left)):
                        name = literal.split("|")[0].strip()
                        if spelled.strip().startswith("$(Configuration)") and name and "$(" not in name:
                            self.configurations.setdefault(name.lower(), name)
        return self.trees[file]

    def evaluate(self, overrides):
        """Each property's possible values after the evaluation, None where it cannot know them."""
        overrides = dict(self.properties, **overrides)
        self.props = {"DefineConstants": frozenset([INHERITED])}
        self.props.update((name, frozenset([value])) for name, value in overrides.items())
        self.overrides = set(overrides)
        for file in self.files:
            if self.trees[file] is None:
                self.unfollow(file, None)
            else:
                self.walk(self.trees[file], True, file, 0)
        return self.props

    def expand(self, text, file):
        """The strings `text` may expand to, or None where it reads what the evaluation cannot know."""
        parts, at = [], 0
        for match in re.finditer(r"\$\(\s*([A-Za-z_][\w-]*)\s*\)", text):
            name = match.group(1)
            parts.append(frozenset([text[at:match.start()]]))
            if name == "MSBuildThisFileDirectory":
                parts.append(frozenset([f"{file.parent}/"]))
            elif name in self.props:
                parts.append(self.props[name])
            else:
                if name not in ("Configuration", "TargetFramework"):
                    self.empty.add(name)
                parts.append(UNSET)
            at = match.end()
        parts.append(frozenset([text[at:]]))
        if any(part is None for part in parts):
            return None
        literal = "".join(next(iter(part)) for part in parts[::2])
        if "$(" in literal or "@(" in literal or "%(" in literal:
            return None
        if functools.reduce(lambda count, part: count * len(part), parts, 1) > 64:
            return None
        return frozenset("".join(choice) for choice in product(*parts))

    def condition(self, text, file):
        """A condition's value: True, False, or None where it reads what the evaluation cannot know."""
        text, tokens, at = (text or "").strip(), [], 0
        if not text:
            return True
        while at < len(text):
            match = COND_TOKEN.match(text, at)
            if not match:
                tokens.append(None)
                break
            tokens.append(match.group(1))
            at = match.end()
        position = 0

        def peek():
            return tokens[position].lower() if position < len(tokens) and tokens[position] else None

        def take():
            nonlocal position
            if position == len(tokens) or tokens[position] is None:
                raise ValueError
            position += 1
            return tokens[position - 1]

        def operand():
            token = take()
            if token == "(":
                inner = either()
                if take() != ")":
                    raise ValueError
                return inner
            if token in ("==", "!=", "!", ")") or peek() == "(":
                raise ValueError
            return self.expand(token[1:-1] if token.startswith("'") else token, file)

        def truth(value):
            if isinstance(value, frozenset):
                return agree(True if held == "true" else False if held == "false" else None for held in value)
            return value

        def compared():
            if peek() == "!":
                take()
                return t_not(compared())
            left = operand()
            if peek() not in ("==", "!="):
                return truth(left)
            negate, right = take() == "!=", operand()
            if not isinstance(left, frozenset) or not isinstance(right, frozenset):
                return None
            return agree((a.lower() == b.lower()) != negate for a in left for b in right)

        def both():
            value = compared()
            while peek() == "and":
                take()
                value = t_and(value, compared())
            return value

        def either():
            value = both()
            while peek() == "or":
                take()
                value = t_or(value, both())
            return value

        try:
            value = either()
        except ValueError:
            value = None
        value = value if position == len(tokens) else None
        if value is None:
            self.unknown.add((str(file), text))
        return value

    def walk(self, element, active, file, depth):
        for child in element:
            kind = local(child)
            if kind == "PropertyGroup":
                group = t_and(active, self.condition(child.get("Condition"), file))
                for prop in child if group is not False else ():
                    self.assign(local(prop), prop.text or "", t_and(group, self.condition(prop.get("Condition"), file)),
                                file)
            elif kind == "Choose":
                taken = False
                for branch in (branch for branch in child if local(branch) in ("When", "Otherwise")):
                    chosen = self.condition(branch.get("Condition"), file) if local(branch) == "When" else True
                    self.walk(branch, t_and(active, t_and(t_not(taken), chosen)), file, depth)
                    taken = t_or(taken, chosen)
            elif kind == "ImportGroup":
                self.walk(child, t_and(active, self.condition(child.get("Condition"), file)), file, depth)
            elif kind == "Import" and not child.get("Sdk"):
                self.follow(child, t_and(active, self.condition(child.get("Condition"), file)), file, depth)

    def follow(self, element, active, file, depth):
        if active is False:
            return
        spelled = self.expand(element.get("Project") or "", file)
        path = None
        if spelled is not None and len(spelled) == 1 and depth < 8:
            target = next(iter(spelled)).replace("\\", "/")
            path = (file.parent / target).resolve() if target and "*" not in target else None
        if path is None or self.root not in path.parents or not path.is_file() or self.tree(path) is None:
            self.unfollow(file, element)
            return
        self.walk(self.trees[path], active, path, depth + 1)

    def unfollow(self, file, element):
        """A file the evaluation cannot read may set any symbol, through `DefineConstants`, the SDK's switch or the
        framework."""
        self.unfollowed.add(file if element is None else element)
        for name in ("DefineConstants", "DisableImplicitFrameworkDefines", "TargetFramework", "TargetFrameworks"):
            if name not in self.overrides:
                self.props[name] = None

    def assign(self, name, text, active, file):
        if active is False or name in self.overrides:
            return
        value, old = self.expand(text, file), self.props.get(name, UNSET)
        if active is True:
            self.props[name] = value
        else:
            self.props[name] = None if value is None or old is None else old | value


class Build:
    """One build of a project that may exist: each symbol's state before a file's own directives, and whether its
    `DefineConstants`, framework or SDK symbols are unknown."""

    def __init__(self, state, unknown):
        self.state, self.unknown = state, unknown


OPEN = Build(lambda name: None, True)


def build_of(project, props, tfm, configuration):
    defines, switch = props.get("DefineConstants"), props.get("DisableImplicitFrameworkDefines", UNSET)
    generated = project.generates
    if generated is True:
        generated = None if switch is None else agree(
            True if value in ("", "false") else False if value == "true" else None for value in switch)
    inherited = None if defines is None else agree(INHERITED in value for value in defines)
    named = None if defines is None else [{name.strip() for name in re.split(r"[;,]", value.replace(INHERITED, ""))
                                           if name.strip().isidentifier()} for value in defines]

    def state(name):
        explicit = None if named is None else agree(name in names for names in named)
        if name == "DEBUG" and inherited is True:
            default = {"debug": True, "release": False}.get(configuration.lower())
        elif name in ("DEBUG", "TRACE"):
            default = None
        else:
            default = implied(name, tfm, generated)
        return t_or(explicit, default)

    unknown = defines is None or generated is None or (generated and (tfm is None or framework(tfm) is None))
    return Build(state, unknown)


def project_builds(path, root, properties, counts, empty):
    try:
        project = Project(path, root, properties)
    except ValueError:
        counts["projects_unread"] += 1
        return [OPEN]
    builds, done = [], set()
    while len(done) < len(project.configurations):
        configuration = sorted(name for key, name in project.configurations.items() if key not in done)[0]
        done.add(configuration.lower())
        outer = project.evaluate({"Configuration": configuration})
        given = project.properties.get("TargetFramework")
        frameworks = UNSET if given else outer.get("TargetFrameworks", UNSET)
        lists = None if frameworks is None else [[name.strip() for name in value.split(";") if name.strip()]
                                                 for value in frameworks]
        for tfm in sorted({tfm for names in lists or () for tfm in names}):
            inner = project.evaluate({"Configuration": configuration, "TargetFramework": tfm})
            builds.append(build_of(project, inner, tfm, configuration))
        if lists is None or not all(lists):
            single = None if lists is None else outer.get("TargetFramework", UNSET)
            for tfm in [None] if single is None else sorted(single):
                builds.append(build_of(project, outer, tfm, configuration))
    counts["imports_not_followed"] += len(project.unfollowed)
    counts["conditions_unknown"] += len(project.unknown)
    counts["compile_items"] += project.compile
    empty |= project.empty
    counts["builds"] += len(builds)
    counts["builds_unknown"] += sum(build.unknown for build in builds)
    return builds
