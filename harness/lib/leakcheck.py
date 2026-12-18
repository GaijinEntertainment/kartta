#!/usr/bin/env python3
"""usage: harness leak check [--threads N] [--why] <file>... | [--threads N] [--why] --git <repo> <range>
       harness leak lexicon [--threads N]
       harness leak diff <rev-a> <rev-b> <check arguments>

Prints each line of text that names a private tree: read from the files or, with --git, from the commit messages of
<range> and the lines its diff adds. A line is a hit when it holds a word of `leak.words`, a private tree's directory
name or configured `name` (other than its `public_name`), a path or a directory a
private tree holds outside what it publishes (a directory that holds a published path is published), a file name
only the closed part of a private tree holds, or, inside backticks, an identifier of six or more characters with a
capital letter that only a private tree declares (a Go top-level `func` or `type`, or a TypeScript `export`
declaration). Exit 1 on any hit. A closing line on stderr counts the lines read and the private trees checked,
`clean: ...` or `flagged: <hits> of ...`, so a clean run tells itself apart from one that checked nothing. A private
tree whose `path` is not a directory stops the check and `leak lexicon` before any text is read, since neither can see
that tree's names. Two private trees whose `name`s match up to case stop them the same way.
Run it over every issue, PR text, commit message, ADR and test before it leaves the machine.
A tree name that a public source also holds as a whole word is left to `leak.words`: the closing line counts such
names and names none, so it can be quoted, and `--why` lists them on stderr on the line before it;
`leak.allow_paths` and `LEAK_ALLOW` let a tree name through.

The private trees are the configuration's trees with `private = true`; each one's keys (`public_prefixes`,
`third_party`, `closed_dirs`, `closed_vendor`, `subroots`, `public_copy`) say which of its paths are published. Where a
tree names its `public_copy`, a path under a published prefix is published only when that copy holds it; a file name
or an identifier keeps the prefix rule. The copy counts as a public source.
`leak.public_sources` names the public code whose identifiers and file names never count as private, the configured
checkout's `crates` and `bindings` always among them. The lexicon is built into `leak.lexicon` (default
`<cache>/leak-lexicon.json`) on first use and again whenever the committed tree of a private tree or a public source,
the configuration it reads, or this file differs from the one it was built with; `harness leak lexicon` builds it by
hand, which an uncommitted change or a tree outside git needs. A name the public sources define is public; a test fixture is not,
because a fixture can copy a private name. It reads code outside backticks as prose and cannot see a private fact in
plain words: read what it passes. `LEAK_ALLOW` holds words to let through, space-separated. `--threads N` runs ripgrep,
which a lexicon build runs over the public sources, on N threads; without it, ripgrep's default or the file
`RIPGREP_CONFIG_PATH` names sets the count.

`--why` writes beside each token what holds it: `leak.words`, `tree name of <trees>`, `closed file name in <tree>`,
`identifier declared only in <tree>`, or for a path the rule that closes it (`closed_dirs`, `outside public_prefixes`,
`closed_vendor` or `not in public_copy`) `in <tree>`, with `under <subroot>/` where the text writes it from a subroot.

`leak diff` runs the check as two revisions of the configured checkout hold it, or as a checkout directory holds it
on disk, over the same arguments, and prints each hit line only one side prints: `- ` for <rev-a>, `+ ` for <rev-b>.
Each side keeps a lexicon of its own beside `leak.lexicon` (`<lexicon>.diff-a.json`, `.diff-b.json`), so the diff
leaves the check's own lexicon as it was. Stderr holds each side's closing line, where an older revision's tree names
stand as their count, and the two counts; exit 1 when the sides differ. A side that ends without its `clean:` or
`flagged:` closing line, as a revision does that refuses the configuration or predates that line, stops the diff with
exit 2 and the side's output.
"""
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile

import harnesscfg

SOURCE = ('.go', '.ts', '.tsx', '.js', '.jsx', '.py', '.gohtml', '.templ', '.vue', '.scss', '.proto', '.sql', '.nut', '.das',
          '.dshl', '.blk', '.cpp', '.h', '.hlsl', '.inl', '.jam', '.cs', '.c', '.hpp', '.php', '.rb')
DECLARED = ('.go', '.ts', '.tsx')
GO_DECL = re.compile(rb'^(?:func\s+(?:\([^)]*\)\s*)?|type\s+)([A-Za-z_]\w+)', re.M)
TS_DECL = re.compile(rb'^export\s+(?:default\s+)?(?:async\s+)?(?:const|function|class|type|interface|enum)\s+([A-Za-z_]\w+)',
                     re.M)
PATH = re.compile(r'(?<![\w./-])(/)?(?:\.\.?/)*([A-Za-z_][\w.-]*(?:/[\w.@+-]+)+)')
FILE = re.compile(r'[\w.@+-]+\.[A-Za-z]{2,6}\b')
TICK = re.compile(r'`([^`\n]{3,90})`')
WORD = re.compile(r'[A-Za-z_]\w{5,}')
PUBLIC_GLOBS = ('-g', '!**/tests/**', '-g', '!*_test.go', '-g', '!*.md')
# constraint: a revision older than #2080 names the tree names left to leak.words in its closing line
NAMED_CLOSING = re.compile(r'; tree names left to leak\.words: (.*)$')


def leak(key, default):
    return harnesscfg.get(f"leak.{key}", default=default, required=False)


def private_trees():
    return [tree for tree in harnesscfg.trees() if tree["private"]]


def checked_trees():
    """Each private tree, once its path is a directory: a tree the check cannot read would let its names through. Two
    private trees whose names match up to case would share one lexicon and one tree-name key, so `--why` could not say
    which holds a token."""
    trees = []
    for spec in private_trees():
        tree = Tree(spec)
        twin = next((seen for seen in trees if seen.name.lower() == tree.name.lower()), None)
        if twin:
            harnesscfg.fail(f"two private trees are named `{twin.name}` and `{tree.name}` in "
                            f"{harnesscfg.config_path()}, one name up to case, so the leak check cannot tell which of "
                            f"them holds a name: rename one")
        if not os.path.isdir(tree.root):
            harnesscfg.fail(f"private tree `{spec['name']}` has no directory at {tree.root}, so the leak check "
                            f"cannot see its names: mount or clone it, or remove it from {harnesscfg.config_path()}")
        if tree.copy is not None and not os.path.isdir(tree.copy):
            harnesscfg.fail(f"private tree `{spec['name']}` names a public copy with no directory at {tree.copy}, "
                            f"so the leak check cannot tell what it publishes: clone it, or remove `public_copy`")
        trees.append(tree)
    return trees


class Tree:
    """Which paths of one private tree are published, from its configuration keys."""

    def __init__(self, spec):
        self.name = spec["name"]
        self.root = str(spec["path"])
        self.public = spec.get("public_prefixes", [])
        self.third = set(spec.get("third_party", ["vendor", "node_modules", "third_party"]))
        self.closed_dir = re.compile(spec["closed_dirs"], re.I) if spec.get("closed_dirs") else None
        self.closed_vendor = set(spec.get("closed_vendor", []))
        self.subroots = spec.get("subroots", [""])
        self.copy = harnesscfg.expand(spec["public_copy"]) if spec.get("public_copy") else None

    def third_party(self, rel):
        parts = rel.split('/')
        if len(parts) == 1:
            return '.' in self.third
        return parts[0] in self.third or 'vendor' in parts[:-1] or 'node_modules' in parts[:-1]

    def closed_by(self, rel, copy=True):
        """The rule that keeps a path unpublished, or None where the tree publishes it; with `copy`, a path the public
        copy does not hold is closed too."""
        if self.closed_dir and self.closed_dir.search(rel):
            return 'closed_dirs'
        if not any(rel == prefix or rel.startswith(prefix + '/') for prefix in self.public):
            return 'outside public_prefixes'
        if set(rel.split('/')[:-1]) & self.closed_vendor:
            return 'closed_vendor'
        if copy and not self.copy_holds(rel):
            return 'not in public_copy'
        return None

    def published(self, rel):
        return self.closed_by(rel, copy=False) is None

    def copy_holds(self, rel):
        """Whether the public copy holds a path, where the tree names one."""
        return self.copy is None or os.path.exists(os.path.join(self.copy, rel))

    def published_path(self, rel):
        """Whether a path is published: `published`, and held by the public copy where the tree names one."""
        return self.closed_by(rel) is None

    def listed(self):
        listed = subprocess.run(['git', '-C', self.root, 'ls-files', '--cached', '--others', '--exclude-standard'],
                                capture_output=True, text=True)
        if listed.returncode == 0:
            return [line for line in listed.stdout.split('\n') if line]
        out = []
        for root, dirs, files in os.walk(self.root):
            dirs[:] = [d for d in dirs if d != '.git']
            rel = os.path.relpath(root, self.root)
            out += [f if rel == '.' else f'{rel}/{f}' for f in files]
        return out

    def closed(self, token):
        """Where a path written in text names one the tree holds and does not publish: the subroot it is written from
        and the rule that closes it, or None."""
        for sub in self.subroots:
            rel = f'{sub}/{token}' if sub else token
            full = os.path.join(self.root, rel)
            if not os.path.exists(full) or self.third_party(rel):
                continue
            rule = self.closed_by(rel + '/' if os.path.isdir(full) else rel)
            if rule and not any(prefix.startswith(rel + '/') for prefix in self.public):
                return sub, rule
        return None


def public_words(rg):
    found = subprocess.run(['rg', *rg, '--no-filename', '-o', *PUBLIC_GLOBS,
                            r'[A-Za-z_][\w.-]{3,}', *map(str, filter(os.path.exists, public_sources()))],
                           capture_output=True, text=True).stdout.split()
    return set(found)


def tree_names(rg):
    """Each private tree's directory name and configured `name`, except its `public_name`, split into those to flag,
    each with the `name` of every tree that holds it, and those a public source holds as a whole word, which only
    `leak.words` can flag without flagging public text."""
    names = {}
    for spec in private_trees():
        for name in (os.path.basename(os.path.normpath(str(spec["path"]))), spec["name"]):
            if name.lower() != spec.get("public_name", "").lower():
                shown, owners = names.setdefault(name.lower(), (name, spec["name"]))
                if spec["name"] not in owners.split(", "):
                    names[name.lower()] = (shown, f'{owners}, {spec["name"]}')
    sources = [str(path) for path in public_sources() if os.path.exists(path)]
    held = set()
    if names and sources:
        patterns = [arg for name, _ in names.values() for arg in ('-e', name)]
        held = set(subprocess.run(['rg', *rg, '--no-filename', '-o', '-i', '-w', '-F', *PUBLIC_GLOBS, *patterns,
                                   *sources], capture_output=True, text=True).stdout.lower().splitlines())
    flagged = dict(sorted(names[key] for key in names.keys() - held))
    return flagged, sorted(names[key][0] for key in held & names.keys())


def public_sources():
    copies = [spec["public_copy"] for spec in private_trees() if spec.get("public_copy")]
    configured = [harnesscfg.expand(path) for path in leak('public_sources', []) + copies]
    return list(dict.fromkeys([harnesscfg.kartta() / 'crates', harnesscfg.kartta() / 'bindings'] + configured))


def stamps():
    """What a lexicon is built from: the git tree of each private tree and public source at its HEAD (None outside
    git), a digest of the configuration it reads and one of this file. A lexicon whose stamps differ is built again."""
    trees = {}
    for path in [Tree(spec).root for spec in private_trees()] + public_sources():
        done = subprocess.run(['git', '-C', str(path), 'rev-parse', 'HEAD:./'], capture_output=True, text=True)
        trees[str(path)] = done.stdout.strip() if done.returncode == 0 else None
    read = [private_trees(), leak('allow_files', []), leak('allow_names', [])]
    digest = hashlib.sha256(json.dumps(read, sort_keys=True, default=str).encode()).hexdigest()
    with open(__file__, 'rb') as code:
        built_by = hashlib.sha256(code.read()).hexdigest()
    return {'trees': trees, 'config': digest, 'code': built_by}


def add_parents(rel, into):
    """Adds each directory above `rel` to `into`, up to the first one it holds already."""
    parent = os.path.dirname(rel)
    while parent and parent not in into:
        into.add(parent)
        parent = os.path.dirname(parent)


def build_lexicon(path, rg):
    open_files, third_files, third_names = set(), set(), set()
    own = {}
    for spec in private_trees():
        tree = Tree(spec)
        paths, dirs, closed_files, names = own.setdefault(tree.name, (set(), set(), set(), set()))
        closed_dirs, open_dirs = set(), set()
        for rel in tree.listed():
            base = os.path.basename(rel)
            third = tree.third_party(rel)
            published = tree.published(rel)
            if third:
                third_files.add(base)
            elif published and tree.copy_holds(rel):
                open_files.add(base)
                add_parents(rel, open_dirs)
            else:
                paths.add(rel)
                add_parents(rel, closed_dirs)
                (open_files if published else closed_files).add(base)
            if rel.endswith(DECLARED) and not published:
                try:
                    text = open(os.path.join(tree.root, rel), 'rb').read()
                except OSError:
                    continue
                found = {m.group(1).decode() for r in (GO_DECL, TS_DECL) for m in r.finditer(text)}
                (third_names if third else names).update(found)
        dirs |= {d for d in closed_dirs - open_dirs if not tree.published_path(d + '/')}
    public = public_words(rg)
    allow_files, allow_names = set(leak('allow_files', [])), set(leak('allow_names', []))
    lexicons = {}
    for name, (paths, dirs, closed_files, names) in own.items():
        files = {f for f in closed_files - open_files - third_files - allow_files
                 if f.endswith(SOURCE) and len(f) > 8 and f not in public}
        names = {n for n in names - third_names - public
                 if len(n) >= 6 and n not in allow_names and re.search('[A-Z]', n)}
        lexicons[name] = {'paths': sorted(paths), 'dirs': sorted(dirs), 'files': sorted(files), 'names': sorted(names)}
    flagged, public_trees = tree_names(rg)
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, 'w') as out:
        json.dump({'lexicons': lexicons, 'trees': flagged, 'public_trees': public_trees, 'stamps': stamps()}, out)


def lexicon(rg, rebuild=False):
    path = str(harnesscfg.expand(leak('lexicon', str(harnesscfg.cache('leak-lexicon.json')))))
    d = None
    if not rebuild and os.path.exists(path):
        with open(path) as handle:
            d = json.load(handle)
        if d.get('stamps') != stamps():
            d = None
    if d is None:
        build_lexicon(path, rg)
        with open(path) as handle:
            d = json.load(handle)
    lexicons = {name: {key: set(entries) for key, entries in lex.items()} for name, lex in d['lexicons'].items()}
    return lexicons, d['trees'], d['public_trees']


def closed_path(p, lexicons, trees):
    """Why a path written in text names a private one: the rule that closes it, its tree, and the subroot it is
    written from where it is one; None where no private tree holds it closed."""
    for tree in trees:
        lex = lexicons[tree.name]
        if p in lex['paths'] or (p in lex['dirs'] and p.count('/') >= 1):
            return f"{tree.closed_by(p + '/' if p in lex['dirs'] else p) or 'the lexicon'} in {tree.name}"
    for tree in trees:
        held = tree.closed(p)
        if held:
            sub, rule = held
            return f'{rule} in {tree.name}' + (f' under {sub}/' if sub else '')
    return None


def hits(line, lexicons, words, tree_of, trees, allow_paths):
    """Each token of a line that names a private tree, with why it does."""
    found = []
    if words:
        m = words.search(line)
        if m:
            tree = tree_of.get(m.group(0).lower())
            found.append((m.group(0), f'tree name of {tree}' if tree else 'leak.words'))
    for m in PATH.finditer(line):
        p = re.sub(r':\d.*$', '', m.group(2).rstrip('.,:;)'))
        # an absolute path names a private one by any of its tails
        parts = p.split('/')
        tails = ['/'.join(parts[at:]) for at in range(len(parts) - 1)] if m.group(1) else [p]
        for p in tails:
            why = None if p in allow_paths else closed_path(p, lexicons, trees)
            if why:
                found.append((p, why))
                break
    for m in FILE.finditer(line):
        found += [(m.group(0), f'closed file name in {name}') for name, lex in lexicons.items()
                  if m.group(0) in lex['files']][:1]
    for t in TICK.findall(line):
        for w in WORD.findall(t):
            found += [(w, f'identifier declared only in {name}') for name, lex in lexicons.items()
                      if w in lex['names']][:1]
    return found


def toml(table, at=()):
    """TOML text for a table as tomllib read it: its values, then each table and array of tables it holds."""
    key = lambda name: name if re.fullmatch(r'[A-Za-z0-9_-]+', name) else json.dumps(name)
    tables = lambda value: isinstance(value, list) and value and all(isinstance(each, dict) for each in value)
    lines = [f'{key(name)} = {json.dumps(value)}' for name, value in table.items()
             if not isinstance(value, dict) and not tables(value)]
    for name, value in table.items():
        header = '.'.join(map(key, (*at, name)))
        if isinstance(value, dict):
            lines += [f'[{header}]', toml(value, (*at, name))]
        elif tables(value):
            for each in value:
                lines += [f'[[{header}]]', toml(each, (*at, name))]
    return '\n'.join(lines)


def side_code(rev, name):
    """One harness library file as a checkout directory holds it on disk, or as a revision of the configured
    checkout holds it."""
    if os.path.isdir(rev):
        with open(os.path.join(rev, 'harness', 'lib', name), 'rb') as code:
            return code.read()
    shown = subprocess.run(['git', '-C', str(harnesscfg.kartta()), 'show', f'{rev}:harness/lib/{name}'],
                           capture_output=True)
    if shown.returncode:
        refuse(f'{rev} is neither a directory nor a revision of {harnesscfg.kartta()} that holds harness/lib/{name}: '
               f'{shown.stderr.decode(errors="replace").strip()}')
    return shown.stdout


def refuse(message):
    print(f'harness: leak diff: {message}', file=sys.stderr)
    sys.exit(2)


def diff(rev_a, rev_b, args):
    lexicon_path = str(harnesscfg.expand(leak('lexicon', str(harnesscfg.cache('leak-lexicon.json')))))
    sides = []
    with tempfile.TemporaryDirectory(prefix='leak-diff.') as scratch:
        for side, rev in (('a', rev_a), ('b', rev_b)):
            lib = os.path.join(scratch, side)
            os.makedirs(lib)
            for name in ('leakcheck.py', 'harnesscfg.py'):
                with open(os.path.join(lib, name), 'wb') as out:
                    out.write(side_code(rev, name))
            config = dict(harnesscfg.load())
            own_lexicon = f'{os.path.splitext(lexicon_path)[0]}.diff-{side}.json'
            config['leak'] = dict(config.get('leak', {}), lexicon=own_lexicon)
            with open(os.path.join(lib, 'config.toml'), 'w') as out:
                out.write(toml(config) + '\n')
            done = subprocess.run([sys.executable, os.path.join(lib, 'leakcheck.py'), *args], capture_output=True,
                                  text=True, env=dict(os.environ, HARNESS_CONFIG=os.path.join(lib, 'config.toml')))
            closing = NAMED_CLOSING.sub(lambda named: f"; {len(named[1].split(', '))} tree name"
                                        f"{'s' * (', ' in named[1])} left to leak.words",
                                        (done.stderr.strip().splitlines() or [''])[-1])
            if done.returncode not in (0, 1) or not closing.startswith(('clean: ', 'flagged: ')):
                refuse(f'the check at {rev} ended without its closing line, exit {done.returncode}:\n'
                       f'{done.stdout}{done.stderr}')
            sides.append((rev, done, closing))
    (_, a, _), (_, b, _) = sides
    old, new = a.stdout.splitlines(), b.stdout.splitlines()
    kept_old, kept_new = set(old), set(new)
    removed = [line for line in old if line not in kept_new]
    added = [line for line in new if line not in kept_old]
    for line in removed:
        print(f'- {line}')
    for line in added:
        print(f'+ {line}')
    for rev, _, closing in sides:
        print(f'{rev}: {closing}', file=sys.stderr)
    print(f'{len(removed)} hit lines only at {rev_a}, {len(added)} only at {rev_b}', file=sys.stderr)
    sys.exit(1 if removed or added else 0)


def main():
    args = sys.argv[1:]
    if '--help' in args or '-h' in args:
        print(__doc__)
        sys.exit(0)
    if args[:1] == ['--diff']:
        if len(args) < 4:
            sys.exit(__doc__)
        diff(args[1], args[2], args[3:])
    rg = []
    if '--threads' in args:
        at = args.index('--threads')
        count = args[at + 1] if at + 1 < len(args) else ''
        if not count.isdigit() or int(count) < 1:
            sys.exit(f'harness leak: --threads takes a count of one or more, not {count!r}')
        rg = ['--threads', count]
        del args[at:at + 2]
    explain = '--why' in args
    if explain:
        args.remove('--why')
    if not args:
        print(__doc__)
        sys.exit(2)
    trees = checked_trees()
    if args == ['--rebuild']:
        lexicon(rg, rebuild=True)
        print('lexicon rebuilt')
        sys.exit(0)
    if args[0] == '--git':
        if len(args) != 3:
            sys.exit(__doc__)
        repo, commits = args[1:]
        git = lambda *args: subprocess.run(['git', '-C', repo, *args], capture_output=True, text=True, errors='replace',
                                           check=True).stdout.splitlines()
        added = [line[1:] for line in git('diff', commits) if line.startswith('+') and not line.startswith('+++')]
        sources = [(f'{commits} messages', git('log', '--format=%B', commits)), (f'{commits} added', added)]
    else:
        sources = [(path, open(path, errors='replace').read().splitlines()) for path in args]
    lexicons, own_names, public_trees = lexicon(rg)
    allow_paths = set(leak('allow_paths', []))
    allowed_paths = {path.lower() for path in allow_paths}
    listed = leak('words', []) + [name for name in own_names if name.lower() not in allowed_paths]
    words = re.compile(r'\b(' + '|'.join(map(re.escape, listed)) + r')\b', re.I) if listed else None
    tree_of = {name.lower(): tree for name, tree in own_names.items() if name.lower() not in allowed_paths}
    allowed = set(os.environ.get('LEAK_ALLOW', '').lower().split())
    bad = 0
    for label, lines in sources:
        for n, line in enumerate(lines, 1):
            found = [(token, why) for token, why in hits(line, lexicons, words, tree_of, trees, allow_paths)
                     if token.lower() not in allowed]
            if found:
                bad += 1
                if explain:
                    print(f'{label}:{n}: {" | ".join(sorted({f"{token} ({why})" for token, why in found}))}')
                else:
                    print(f'{label}:{n}: {" | ".join(sorted({token for token, _ in found}))[:150]}')
    read = sum(len(lines) for _, lines in sources)
    checked = f"{read} line{'s' * (read != 1)} read, {len(trees)} private tree{'s' * (len(trees) != 1)} checked"
    if public_trees:
        checked += f"; {len(public_trees)} tree name{'s' * (len(public_trees) != 1)} left to leak.words"
        if explain:
            print(f"tree names left to leak.words: {', '.join(public_trees)}", file=sys.stderr)
    print(f'flagged: {bad} of {checked}' if bad else f'clean: {checked}', file=sys.stderr)
    sys.exit(1 if bad else 0)


if __name__ == '__main__':
    main()
