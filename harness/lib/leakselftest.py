#!/usr/bin/env python3
"""usage: harness leak selftest
       harness leak scratch [--tree <key>=<value>]... [--leak <key>=<value>]... <file>[=<text>]... -- <check arguments>

Runs the leak check over throwaway private trees under a temporary directory, each case with a configuration of its
own, and checks its exit status and output. It reads no configured tree and needs no configuration.

`scratch` runs the check over a throwaway tree and its configuration, which it builds from a file list and removes
after, to reproduce what the check does without a private tree. Each file is a path under the throwaway root, written
with <text> or a one-line stand-in: the private tree `engine` lives in `engine/`, and the checkout `kartta/`, whose
`crates` holds an empty `lib.rs`, is a public source. `--tree` sets a key of the tree and `--leak` one of `[leak]`,
each value read as JSON where it parses and as a string where it does not, and a null, which TOML lacks, stops the
action. `path` and `public_copy` name a directory under the root. A file, `path` or `public_copy` that leads outside
the root stops the action before it writes. The arguments after `--` go to `leak check` as they are; its output and
exit status are the action's.
"""
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from pathlib import Path

CHECK = Path(__file__).resolve().parent / 'leakcheck.py'


def write(root, rel, text=''):
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    return path


def configure(root, leak=None, others=(), **tree):
    """Writes `config.toml` under the root: the checkout `kartta`, the cache and the lexicon under it, and the private
    tree `engine` at `engine/` unless the keys name another, then each tree of `others`."""
    spec = {'name': 'engine', 'path': str(root / 'engine'), 'languages': ['go'], 'private': True, **tree}
    lines = ['[kartta]', f'checkout = {json.dumps(str(root / "kartta"))}', '[paths]',
             f'cache = {json.dumps(str(root / "cache"))}', '[leak]']
    lines += [f'{key} = {json.dumps(value)}'
              for key, value in {'lexicon': str(root / 'lexicon.json'), **(leak or {})}.items()]
    for each in (spec, *({'languages': ['go'], 'private': True, **other} for other in others)):
        lines += ['[[trees]]']
        lines += [f'{key} = {json.dumps(value)}' for key, value in each.items()]
    write(root, 'config.toml', '\n'.join(lines) + '\n')


class LeakCheck(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix='leak-selftest.')
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.write('kartta/crates/lib.rs', 'pub fn open() {}\n')
        self.engine = self.write_tree('engine', ['pub/open/handler.go', 'closed/secret/vault.go'])

    def write(self, rel, text=''):
        return write(self.root, rel, text)

    def write_tree(self, name, files):
        for rel in files:
            self.write(f'{name}/{rel}', 'package x\n')
        return self.root / name

    def configure(self, leak=None, others=(), **tree):
        configure(self.root, leak, others, **{'public_prefixes': ['pub'], **tree})

    def check(self, *lines):
        text = self.write('text.md', ''.join(line + '\n' for line in lines))
        return self.run_check(str(text))

    def run_check(self, *args, script=CHECK, allow=None, path=None):
        env = dict(os.environ, HARNESS_CONFIG=str(self.root / 'config.toml'))
        env['LEAK_ALLOW'] = allow or ''
        if path:
            env['PATH'] = f'{path}{os.pathsep}{env["PATH"]}'
        return subprocess.run([sys.executable, str(script), *args], env=env, capture_output=True, text=True,
                              stdin=subprocess.DEVNULL)

    def test_a_closed_path_is_flagged(self):
        self.configure()
        done = self.check('The handler sits in closed/secret.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: closed/secret'])

    def test_a_published_path_passes(self):
        self.configure()
        done = self.check('The handler sits in pub/open.')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(done.stdout, '')

    def test_a_published_directory_holding_a_closed_one_passes(self):
        self.write_tree('engine', ['pub/open/platform_internal/hidden.go'])
        self.configure(closed_dirs='(^|/)[^/]*internal[^/]*/')
        done = self.check('The handler sits in pub/open.', 'The port sits in pub/open/platform_internal.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:2: pub/open/platform_internal'])

    def test_a_published_directory_holding_only_closed_files_passes(self):
        self.write_tree('engine', ['pub/ports/platform_internal/port.go'])
        self.configure(closed_dirs='(^|/)[^/]*internal[^/]*/')
        done = self.check('The ports sit in pub/ports.', 'One sits in pub/ports/platform_internal.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:2: pub/ports/platform_internal'])

    def test_a_lexicon_built_by_other_code_is_built_again(self):
        self.configure()
        self.check('Nothing names a tree here.')
        lexicon = self.root / 'lexicon.json'
        built = json.loads(lexicon.read_text())
        built['lexicons']['engine']['dirs'].append('pub/open')
        lexicon.write_text(json.dumps(built))
        changed = self.root / 'changed'
        for name in ('leakcheck.py', 'harnesscfg.py'):
            self.write(f'changed/{name}', (CHECK.parent / name).read_text() + '\n')
        done = self.run_check(str(self.write('text.md', 'pub/open\n')), script=changed / 'leakcheck.py')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_a_directory_above_a_published_prefix_passes(self):
        self.write_tree('engine', ['src/lib/pub/api.go', 'src/lib/core/core.go'])
        self.configure(public_prefixes=['src/lib/pub'])
        done = self.check('The library sits in src/lib.', 'Its core sits in src/lib/core.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:2: src/lib/core'])

    def test_a_closed_directory_written_from_a_subroot_is_flagged(self):
        self.write_tree('engine', ['prog/libs/secretlib/client.c', 'prog/libs/open/api.c'])
        self.configure(subroots=['', 'prog'], public_prefixes=['prog/libs'], closed_vendor=['secretlib'])
        done = self.check('It sits in prog/libs/secretlib.', 'It sits in libs/secretlib.', 'It sits in libs/open.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: prog/libs/secretlib',
                                                    f'{self.root / "text.md"}:2: libs/secretlib'])

    def test_a_closed_dirs_match_written_from_a_subroot_is_flagged(self):
        self.write_tree('engine', ['prog/libs/platform_internal/port.c', 'prog/libs/open/api.c'])
        self.configure(subroots=['', 'prog'], public_prefixes=['prog/libs'], closed_dirs='(^|/)[^/]*internal[^/]*/')
        done = self.check('It sits in libs/platform_internal.', 'It sits in libs/open.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: libs/platform_internal'])

    def test_a_trees_bare_directory_name_and_configured_name_are_flagged(self):
        tree = self.write_tree('home/work/acmeprivrepo', ['pub/open/handler.go'])
        self.configure(name='acmevault', path=str(tree))
        done = self.check('The tree acmeprivrepo holds the handler.', 'See `AcmePrivRepo` for it.',
                          'The acmevault tree holds it too.', 'Nothing else.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: acmeprivrepo',
                                                    f'{self.root / "text.md"}:2: AcmePrivRepo',
                                                    f'{self.root / "text.md"}:3: acmevault'])

    def test_a_trees_directory_written_under_its_parent_is_flagged(self):
        tree = self.write_tree('home/work/acmeprivrepo', ['pub/open/handler.go'])
        self.configure(path=str(tree))
        done = self.check('It is cloned at work/acmeprivrepo on the machine.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: acmeprivrepo'])

    def test_allow_paths_lets_a_trees_name_through(self):
        tree = self.write_tree('home/work/acmeprivrepo', ['pub/open/handler.go'])
        self.configure(leak={'allow_paths': ['AcmePrivRepo', 'engine']}, path=str(tree))
        done = self.check('The tree acmeprivrepo holds the handler.', 'The engine tree holds it too.')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_leak_allow_lets_a_trees_name_through(self):
        self.configure()
        text = self.write('text.md', 'The engine tree holds it.\n')
        self.assertEqual(self.run_check(str(text)).returncode, 1)
        done = self.run_check(str(text), allow='Engine')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_a_tree_name_a_public_source_holds_is_left_to_leak_words(self):
        self.write('kartta/crates/lib.rs', 'pub fn open() {}\npub struct Engine;\npub struct Vault;\n')
        self.configure()
        done = self.check('The engine starts.')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(done.stderr, 'clean: 1 line read, 1 private tree checked; 1 tree name left to leak.words\n')
        self.configure(others=[{'name': 'vault', 'path': str(self.write_tree('vault', ['secret/note.go']))}])
        why = self.run_check('--why', str(self.root / 'text.md'))
        self.assertEqual(why.returncode, 0, why.stdout + why.stderr)
        self.assertEqual(why.stdout, '')
        self.assertEqual(why.stderr.splitlines(), ['tree names left to leak.words: engine, vault',
                                                   'clean: 1 line read, 2 private trees checked; '
                                                   '2 tree names left to leak.words'])
        self.configure(leak={'words': ['engine']})
        done = self.check('The engine starts.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: engine'])
        why = self.run_check('--why', str(self.root / 'text.md'))
        self.assertEqual(why.returncode, 1, why.stderr)
        self.assertEqual(why.stdout.splitlines(), [f'{self.root / "text.md"}:1: engine (leak.words)'])
        self.assertEqual(why.stderr.splitlines(), ['tree names left to leak.words: engine',
                                                   'flagged: 1 of 1 line read, 1 private tree checked; '
                                                   '1 tree name left to leak.words'])

    def test_a_tree_name_only_a_public_test_fixture_holds_is_flagged(self):
        self.write('kartta/crates/tests/fixture.rs', 'struct Engine;\n')
        self.configure()
        done = self.check('The engine starts.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: engine'])

    def test_a_trees_public_name_passes_and_its_other_names_do_not(self):
        tree = self.write_tree('home/work/acmeprivrepo', ['pub/open/handler.go'])
        self.configure(public_name='engine', path=str(tree))
        done = self.check('The engine starts.', 'It is cloned at work/acmeprivrepo.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:2: acmeprivrepo'])

    def test_a_public_word_holding_a_tree_name_does_not_make_it_public(self):
        self.write('kartta/crates/lib.rs', 'pub fn open() {}\npub struct Engineered;\n')
        self.configure()
        done = self.check('The engine starts.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: engine'])

    def test_the_closing_line_counts_the_lines_trees_and_hits(self):
        self.configure()
        flagged = self.check('The handler sits in closed/secret.', 'Nothing else.')
        self.assertEqual(flagged.stderr, 'flagged: 1 of 2 lines read, 1 private tree checked\n')
        done = self.check('The handler sits in pub/open.', 'Nothing else.')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(done.stdout, '')
        self.assertEqual(done.stderr, 'clean: 2 lines read, 1 private tree checked\n')

    def test_a_public_copy_publishes_only_the_paths_it_holds(self):
        self.write_tree('engine', ['pub/extra/vendored.go'])
        copy = self.write_tree('engine-public', ['pub/open/handler.go'])
        self.configure(public_copy=str(copy))
        done = self.check('The vendored code sits in pub/extra.', 'The handler sits in pub/open.',
                          'The file name vendored.go stays open under the prefix.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:1: pub/extra'])

    def test_a_directory_the_public_copy_holds_passes_with_none_of_its_files(self):
        self.write_tree('engine', ['pub/lib/old.go'])
        copy = self.write_tree('engine-public', ['pub/lib/new.go'])
        self.configure(public_copy=str(copy))
        done = self.check('The library sits in pub/lib.', 'Its old version is pub/lib/old.go.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:2: pub/lib/old.go'])

    def test_identifiers_keep_the_prefix_rule_and_the_copy_publishes_its_own(self):
        self.write('engine/pub/extra/vendored.go', 'package extra\n\nfunc VendoredHandler() {}\n')
        self.write('engine/closed/secret/vault.go', 'package secret\n\nfunc SharedHelper() {}\nfunc VaultSecret() {}\n')
        copy = self.write_tree('engine-public', ['pub/open/handler.go'])
        self.write('engine-public/pub/open/shared.go', 'package open\n\nfunc SharedHelper() {}\n')
        self.configure(public_copy=str(copy))
        done = self.check('It calls `VendoredHandler`.', 'It calls `SharedHelper`.', 'It calls `VaultSecret`.')
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{self.root / "text.md"}:3: VaultSecret'])

    def test_without_a_public_copy_a_published_prefix_publishes_all_it_holds(self):
        self.write_tree('engine', ['pub/extra/vendored.go'])
        self.configure()
        done = self.check('The vendored code sits in pub/extra.')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_a_missing_public_copy_fails_before_any_text_is_read(self):
        self.configure(public_copy=str(self.root / 'unpublished'))
        done = self.run_check(str(self.root / 'absent.md'))
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn('private tree `engine`', done.stderr)
        self.assertIn(str(self.root / 'unpublished'), done.stderr)
        self.assertNotIn('Traceback', done.stderr)

    def test_why_names_the_tree_that_holds_each_token(self):
        vault = self.write_tree('vault', ['secret/keys/store.go'])
        self.write('vault/secret/keys/keys.go', 'package keys\n\nfunc VaultKeyring() {}\n')
        self.configure(others=[{'name': 'vault', 'path': str(vault)}])
        text = self.write('text.md', 'It sits in closed/secret.\nIt sits in secret/keys.\nIt calls `VaultKeyring`.\n')
        done = self.run_check('--why', str(text))
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{text}:1: closed/secret (outside public_prefixes in engine)',
                                                    f'{text}:2: secret/keys (outside public_prefixes in vault)',
                                                    f'{text}:3: VaultKeyring (identifier declared only in vault)'])
        other = self.write_tree('other/Engine', ['secret/note.go'])
        self.configure(others=[{'name': 'vault', 'path': str(other)}])
        shared = self.run_check('--why', str(self.write('shared.md', 'The Engine tree.\n')))
        self.assertEqual(shared.stdout.splitlines(),
                         [f'{self.root / "shared.md"}:1: Engine (tree name of engine, vault)'])
        for name in ('engine', 'Engine'):
            self.configure(others=[{'name': name, 'path': str(vault)}])
            refused = self.run_check('--why', str(text))
            self.assertEqual(refused.returncode, 1, refused.stdout + refused.stderr)
            self.assertEqual(refused.stdout, '')
            self.assertIn(f'two private trees are named `engine` and `{name}`', refused.stderr)

    def test_why_gives_each_token_of_a_line_its_reason(self):
        self.configure(leak={'words': ['engine'], 'allow_paths': ['engine']})
        text = self.write('text.md', 'The engine sits in closed/secret.\n')
        done = self.run_check('--why', str(text))
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(),
                         [f'{text}:1: closed/secret (outside public_prefixes in engine) | engine (leak.words)'])

    def test_why_names_the_rule_the_tree_and_the_subroot(self):
        self.write_tree('engine', ['prog/libs/secretlib/client.c', 'pub/open/platform_internal/port.go',
                                   'closed/secret/vault_store.go', 'pub/extra/vendored.go'])
        self.write('engine/closed/secret/vault.go', 'package secret\n\nfunc VaultSecret() {}\n')
        copy = self.write_tree('engine-public', ['pub/open/handler.go'])
        self.configure(leak={'words': ['codename']}, subroots=['', 'prog'], public_prefixes=['pub', 'prog/libs'],
                       closed_vendor=['secretlib'], closed_dirs='(^|/)[^/]*internal[^/]*/', public_copy=str(copy))
        text = self.write('text.md', ''.join(line + '\n' for line in (
            'The codename ships.', 'The engine tree holds it.', 'The secret sits in closed/secret.',
            'The port sits in pub/open/platform_internal.', 'The client sits in libs/secretlib.',
            'The extra code sits in pub/extra.', 'It reads vault_store.go.', 'It calls `VaultSecret`.',
            'The handler sits in pub/open.')))
        done = self.run_check('--why', str(text))
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{text}:{n}: {why}' for n, why in enumerate((
            'codename (leak.words)', 'engine (tree name of engine)',
            'closed/secret (outside public_prefixes in engine)',
            'pub/open/platform_internal (closed_dirs in engine)',
            'libs/secretlib (closed_vendor in engine under prog/)',
            'pub/extra (not in public_copy in engine)',
            'vault_store.go (closed file name in engine)',
            'VaultSecret (identifier declared only in engine)'), 1)])

    def test_diff_prints_the_hit_lines_one_revision_adds_or_removes(self):
        self.write_tree('engine', ['closed/secret/vault_store.go'])
        self.configure()
        checkout = self.root / 'kartta'
        for name in ('leakcheck.py', 'harnesscfg.py'):
            self.write(f'kartta/harness/lib/{name}', (CHECK.parent / name).read_text())
            self.write(f'changed/harness/lib/{name}', (CHECK.parent / name).read_text())
        git = ['git', '-C', str(checkout), '-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'commit.gpgsign=false']
        for args in (['init', '-q'], ['add', '-A'], ['commit', '-q', '-m', 'base']):
            subprocess.run([*git, *args], check=True, capture_output=True)
        changed = self.root / 'changed/harness/lib/leakcheck.py'
        self.assertIn('len(f) > 8 ', changed.read_text())
        changed.write_text(changed.read_text().replace('len(f) > 8 ', 'len(f) > 80 '))
        text = str(self.write('text.md', 'It reads vault_store.go.\nThe handler sits in closed/secret.\n'))
        done = self.run_check('--diff', 'HEAD', str(self.root / 'changed'), text)
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'- {text}:1: vault_store.go'])
        self.assertEqual(done.stderr.splitlines()[-1], f'1 hit lines only at HEAD, 0 only at {self.root / "changed"}')
        reverse = self.run_check('--diff', str(self.root / 'changed'), 'HEAD', text)
        self.assertEqual(reverse.returncode, 1, reverse.stdout + reverse.stderr)
        self.assertEqual(reverse.stdout.splitlines(), [f'+ {text}:1: vault_store.go'])
        self.assertFalse((self.root / 'lexicon.json').exists())
        self.assertTrue(all((self.root / f'lexicon.diff-{side}.json').exists() for side in 'ab'))
        self.write('broken/harness/lib/harnesscfg.py', (CHECK.parent / 'harnesscfg.py').read_text())
        self.write('broken/harness/lib/leakcheck.py', 'import sys\nsys.exit("harness: no such key")\n')
        for rev, says in ((str(self.root / 'broken'), 'ended without its closing line'),
                          ('nosuchrev', 'neither a directory nor a revision')):
            refused = self.run_check('--diff', 'HEAD', rev, text)
            self.assertEqual(refused.returncode, 2, refused.stdout + refused.stderr)
            self.assertEqual(refused.stdout, '')
            self.assertIn(says, refused.stderr)
        self.write('old/harness/lib/harnesscfg.py', (CHECK.parent / 'harnesscfg.py').read_text())
        self.write('old/harness/lib/leakcheck.py', 'import sys\nprint("clean: 2 lines read, 1 private tree checked; '
                                                   'tree names left to leak.words: engine, vault", file=sys.stderr)\n')
        old = self.run_check('--diff', str(self.root / 'old'), 'HEAD', text)
        self.assertEqual(old.returncode, 1, old.stdout + old.stderr)
        self.assertEqual(old.stderr.splitlines()[0], f'{self.root / "old"}: clean: 2 lines read, '
                                                     '1 private tree checked; 2 tree names left to leak.words')
        same = self.run_check('--diff', 'HEAD', 'HEAD', text)
        self.assertEqual(same.returncode, 0, same.stdout + same.stderr)
        self.assertEqual(same.stdout, '')
        self.assertEqual(same.stderr.splitlines(), ['HEAD: flagged: 2 of 2 lines read, 1 private tree checked'] * 2
                         + ['0 hit lines only at HEAD, 0 only at HEAD'])

    def test_scratch_builds_a_tree_and_its_configuration_from_a_file_list(self):
        def scratch(*args):
            return self.run_check('scratch', *args, script=CHECK.parent / 'leakselftest.py')

        text = self.write('text.md', 'It sits in closed/secret.\nIt sits in pub/open.\nIt calls `VaultSecret`.\n'
                                     'Its extra code sits in pub/extra.\n')
        done = scratch('engine/pub/open/handler.go', 'engine/pub/extra/vendored.go',
                       'engine/closed/secret/vault.go=package secret\n\nfunc VaultSecret() {}',
                       'engine-public/pub/open/handler.go', '--tree', 'public_prefixes=["pub"]',
                       '--tree', 'public_copy=engine-public', '--', '--why', str(text))
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertEqual(done.stdout.splitlines(), [f'{text}:1: closed/secret (outside public_prefixes in engine)',
                                                    f'{text}:3: VaultSecret (identifier declared only in engine)',
                                                    f'{text}:4: pub/extra (not in public_copy in engine)'])
        clean = scratch('open/pub/handler.go', '--tree', 'name=open', '--tree', 'path=open', '--tree',
                        'public_prefixes=["pub"]', '--', str(self.write('clean.md', 'It sits in pub/handler.go.\n')))
        self.assertEqual(clean.returncode, 0, clean.stdout + clean.stderr)
        named = scratch('open/pub/handler.go', '--tree', 'name=open', '--tree', 'path=open', '--',
                        str(self.write('named.md', 'The open tree holds it.\n')))
        self.assertEqual(named.returncode, 1, named.stdout + named.stderr)
        worded = scratch('engine/a.go', '--leak', 'words=["sealed"]', '--', '--why',
                         str(self.write('worded.md', 'It stays sealed.\n')))
        self.assertEqual(worded.returncode, 1, worded.stdout + worded.stderr)
        self.assertIn('sealed (leak.words)', worded.stdout)
        escaped = Path(tempfile.gettempdir(), f'{self.root.name}-escaped.go')
        for args in ([f'../{escaped.name}'], ['engine/a.go', '--tree', f'path={self.root}'],
                     ['engine/a.go', '--tree', 'public_copy=..'], ['engine/a.go', '--tree', 'path=$SCRATCH_ESCAPE']):
            with mock.patch.dict(os.environ, SCRATCH_ESCAPE='..'):
                refused = scratch(*args, '--', str(text))
            self.assertEqual(refused.returncode, 1, refused.stdout + refused.stderr)
            self.assertIn('leads outside the scratch root', refused.stderr)
        self.assertFalse(escaped.exists())
        nulled = scratch('engine/a.go', '--leak', 'words=null', '--', str(text))
        self.assertEqual(nulled.returncode, 1, nulled.stdout + nulled.stderr)
        self.assertIn('words=null has no TOML form', nulled.stderr)
        trailing = scratch('engine/a.go', '--leak', '--', str(text))
        self.assertEqual((trailing.returncode, trailing.stdout), (1, ''), trailing.stderr)
        self.assertIn('throwaway tree', trailing.stderr)
        lexicon = self.root / 'own-lexicon.json'
        own = scratch('engine/a.go', '--leak', f'lexicon={lexicon}', '--', str(self.write('own.md', 'Plain text.\n')))
        self.assertEqual(own.returncode, 0, own.stdout + own.stderr)
        self.assertTrue(lexicon.is_file())

    def test_threads_reach_every_ripgrep_run(self):
        self.configure()
        calls = self.root / 'rg-calls'
        stub = self.write('bin/rg', f'#!/bin/sh\necho "$*" >> {shlex.quote(str(calls))}\n'
                                    f'exec {shlex.quote(shutil.which("rg"))} "$@"\n')
        stub.chmod(0o755)
        text = str(self.write('text.md', 'The handler sits in closed/secret.\n'))
        for count, args, status in (('1', ['--rebuild', '--threads', '1'], 0), ('2', ['--threads', '2', text], 1)):
            calls.unlink(missing_ok=True)
            (self.root / 'lexicon.json').unlink(missing_ok=True)
            done = self.run_check(*args, path=stub.parent)
            self.assertEqual(done.returncode, status, done.stdout + done.stderr)
            ran = calls.read_text().splitlines()
            self.assertEqual(len(ran), 2, ran)
            self.assertTrue(all(line.startswith(f'--threads {count} ') for line in ran), ran)
        self.assertEqual(done.stdout.splitlines(), [f'{text}:1: closed/secret'])
        refused = self.run_check('--threads', '0', text)
        self.assertEqual(refused.returncode, 1, refused.stdout + refused.stderr)
        self.assertIn('--threads takes a count of one or more', refused.stderr)

    def test_a_missing_tree_fails_before_any_text_is_read(self):
        self.configure(path=str(self.root / 'unmounted'))
        for args in (['--rebuild'], [str(self.root / 'absent.md')]):
            done = self.run_check(*args)
            self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
            self.assertEqual(done.stdout, '')
            self.assertIn('private tree `engine`', done.stderr)
            self.assertIn(str(self.root / 'unmounted'), done.stderr)
            self.assertNotIn('Traceback', done.stderr)


def scratch(args):
    if '--' not in args:
        sys.exit(__doc__)
    own, check = args[:args.index('--')], args[args.index('--') + 1:]
    keys, files = {'--tree': {}, '--leak': {}}, []
    while own:
        arg = own.pop(0)
        if arg in keys:
            if not own:
                sys.exit(__doc__)
            key, _, value = own.pop(0).partition('=')
            try:
                keys[arg][key] = json.loads(value)
            except json.JSONDecodeError:
                keys[arg][key] = value
            if keys[arg][key] is None:
                sys.exit(f'harness leak scratch: {key}=null has no TOML form')
        else:
            files.append(arg.partition('='))
    if not files or not check:
        sys.exit(__doc__)
    with tempfile.TemporaryDirectory(prefix='leak-scratch.') as held:
        root = Path(held).resolve()
        named = [rel for rel, _, _ in files] + [os.path.expandvars(str(keys['--tree'][key]))
                                                 for key in ('path', 'public_copy') if key in keys['--tree']]
        outside = [rel for rel in named if not (root / rel).resolve().is_relative_to(root)]
        if outside:
            sys.exit(f'harness leak scratch: {", ".join(outside)} leads outside the scratch root')
        write(root, 'kartta/crates/lib.rs')
        for rel, given, text in files:
            write(root, rel, text + '\n' if given else 'package x\n')
        tree = {key: str(root / value) if key in ('path', 'public_copy') else value
                for key, value in keys['--tree'].items()}
        configure(root, keys['--leak'], **tree)
        done = subprocess.run([sys.executable, str(CHECK), *check],
                              env=dict(os.environ, HARNESS_CONFIG=str(root / 'config.toml')))
    sys.exit(done.returncode)


def main():
    if sys.argv[1:2] == ['scratch']:
        scratch(sys.argv[2:])
    if '--help' in sys.argv[1:] or '-h' in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == '__main__':
    main()
