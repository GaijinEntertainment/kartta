#!/usr/bin/env -S python3 -I
"""usage: harness gates links [--urls] <checkout> <file.md>... : print each Markdown link of the files that resolves to nothing,
and exit 1 when one does. A link that starts with `/` is read from the checkout's root, any other path from the file's
own directory, and an `#anchor` is dropped. With --urls, each http(s) link is fetched as well and counts as broken when
it answers no 2xx or 3xx status after three tries."""
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

LINK = re.compile(r'\]\(([^)\s]+)(?:\s+"[^"]*")?\)')


def answers(url):
    for _ in range(3):
        try:
            request = urllib.request.Request(url, method='HEAD', headers={'User-Agent': 'mdlinks'})
            with urllib.request.urlopen(request, timeout=20) as response:
                return response.status < 400
        except urllib.error.HTTPError as error:
            if error.code == 405:
                request = urllib.request.Request(url, headers={'User-Agent': 'mdlinks'})
                try:
                    with urllib.request.urlopen(request, timeout=20) as response:
                        return response.status < 400
                except urllib.error.URLError:
                    pass
            elif error.code < 500:
                return False
        except urllib.error.URLError:
            pass
    return False


def main():
    arguments = sys.argv[1:]
    urls = arguments[:1] == ['--urls']
    arguments = arguments[urls:]
    if len(arguments) < 2 or '--help' in arguments:
        sys.exit(__doc__)
    root, files = Path(arguments[0]), [Path(name) for name in arguments[1:]]
    broken = 0
    for file in files:
        fenced = False
        for number, line in enumerate(file.read_text(encoding='utf-8').splitlines(), 1):
            if line.lstrip().startswith('```'):
                fenced = not fenced
            if fenced:
                continue
            for target in LINK.findall(line):
                if target.startswith(('http://', 'https://')):
                    if urls and not answers(target):
                        broken += 1
                        print(f'{file}:{number}: {target} answers no 2xx or 3xx')
                    continue
                if target.startswith(('mailto:', '#')):
                    continue
                path = target.split('#', 1)[0]
                resolved = root / path.lstrip('/') if path.startswith('/') else file.parent / path
                if not resolved.exists():
                    broken += 1
                    print(f'{file}:{number}: {target} names no file')
    sys.exit(1 if broken else 0)


if __name__ == '__main__':
    main()
