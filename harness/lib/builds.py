#!/usr/bin/env python3
"""Read C# pre-processing directives line by line in three-valued logic: in one build a symbol is defined, undefined
or unknown, and each line is selected, not selected, or unknown.

Sources: C# standard `standard/lexical-structure.md` §6.5.1-§6.5.5 (a directive's line, symbols, expressions,
`#define` and `#undef`, the section a group selects).
"""

import functools
import re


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
