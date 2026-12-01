#!/bin/sh
# Usage, inside kartta-linux-gates:1.99.1 with the worktree at /src and the main .git at its host path: runs the CI
# job's steps on a private clone and prints the sha256 of the file they write beside the committed one's, then each
# stale-file mutation's outcome.
set -e
git config --global --add safe.directory '*'
git clone -q /src /work
cd /work
rustup component add rust-src
python3 --version
python3 notices/generate.py
sha256sum notices/THIRD-PARTY-NOTICES.txt
git show HEAD:notices/THIRD-PARTY-NOTICES.txt | sha256sum
git diff --stat notices/THIRD-PARTY-NOTICES.txt

echo "== mutation 1: a dependency bumps, the file is left as committed"
cargo update -p either --precise 1.15.0
python3 notices/generate.py
if git diff --exit-code --stat notices/THIRD-PARTY-NOTICES.txt; then echo "NOT CAUGHT"; else echo "caught, exit $?"; fi
git checkout -q .

echo "== mutation 2: the committed file loses a row"
sed -i '/^rmcp 3/d' notices/THIRD-PARTY-NOTICES.txt
git add notices/THIRD-PARTY-NOTICES.txt
git -c user.name=x -c user.email=x@x commit -qm stale
python3 notices/generate.py
if git diff --exit-code --stat notices/THIRD-PARTY-NOTICES.txt; then echo "NOT CAUGHT"; else echo "caught, exit $?"; fi
git reset -q --hard HEAD~1

echo "== mutation 3: a linked package loses its table entry"
sed -i '/"napi-sys": /d' notices/generate.py
if python3 notices/generate.py; then echo "NOT CAUGHT"; else echo "caught, exit $?"; fi
git checkout -q .

echo "== mutation 4: rust-src is missing"
rustup component remove rust-src
if python3 notices/generate.py; then echo "NOT CAUGHT"; else echo "caught, exit $?"; fi
