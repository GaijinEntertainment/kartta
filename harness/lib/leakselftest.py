#!/usr/bin/env python3
"""usage: harness leak selftest

Runs the leak check over throwaway private trees under a temporary directory, each case with a configuration of its
own, and checks its exit status and output. It reads no configured tree and needs no configuration.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECK = Path(__file__).resolve().parent / 'leakcheck.py'


class LeakCheck(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory(prefix='leak-selftest.')
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.write('kartta/crates/lib.rs', 'pub fn open() {}\n')
        self.engine = self.write_tree('engine', ['pub/open/handler.go', 'closed/secret/vault.go'])

    def write(self, rel, text=''):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def write_tree(self, name, files):
        for rel in files:
            self.write(f'{name}/{rel}', 'package x\n')
        return self.root / name

    def configure(self, **tree):
        spec = {'name': 'engine', 'path': str(self.engine), 'languages': ['go'], 'private': True,
                'public_prefixes': ['pub'], **tree}
        lines = ['[kartta]', f'checkout = {json.dumps(str(self.root / "kartta"))}', '[paths]',
                 f'cache = {json.dumps(str(self.root / "cache"))}', '[leak]',
                 f'lexicon = {json.dumps(str(self.root / "lexicon.json"))}', '[[trees]]']
        lines += [f'{key} = {json.dumps(value)}' for key, value in spec.items()]
        self.write('config.toml', '\n'.join(lines) + '\n')

    def check(self, *lines):
        text = self.write('text.md', ''.join(line + '\n' for line in lines))
        return self.run_check(str(text))

    def run_check(self, *args):
        env = dict(os.environ, HARNESS_CONFIG=str(self.root / 'config.toml'))
        env.pop('LEAK_ALLOW', None)
        return subprocess.run([sys.executable, str(CHECK), *args], env=env, capture_output=True, text=True,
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

    def test_the_closing_line_counts_the_lines_trees_and_hits(self):
        self.configure()
        flagged = self.check('The handler sits in closed/secret.', 'Nothing else.')
        self.assertEqual(flagged.stderr, 'flagged: 1 of 2 lines read, 1 private tree checked\n')
        done = self.check('The handler sits in pub/open.', 'Nothing else.')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(done.stdout, '')
        self.assertEqual(done.stderr, 'clean: 2 lines read, 1 private tree checked\n')

    def test_a_missing_tree_fails_before_any_text_is_read(self):
        self.configure(path=str(self.root / 'unmounted'))
        for args in (['--rebuild'], [str(self.root / 'absent.md')]):
            done = self.run_check(*args)
            self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
            self.assertEqual(done.stdout, '')
            self.assertIn('private tree `engine`', done.stderr)
            self.assertIn(str(self.root / 'unmounted'), done.stderr)
            self.assertNotIn('Traceback', done.stderr)


def main():
    if '--help' in sys.argv[1:] or '-h' in sys.argv[1:]:
        print(__doc__)
        sys.exit(0)
    passed = unittest.main(module=__name__, argv=[sys.argv[0], *sys.argv[1:]], exit=False).result.wasSuccessful()
    sys.exit(0 if passed else 1)


if __name__ == '__main__':
    main()
