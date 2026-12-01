#!/usr/bin/env bash
# usage: drift.sh <worktree>
# Runs <worktree>'s scripts/version.sh as it stands, committed or not, over a throwaway clone of its committed version
# sites: the unchanged tree must pass --check; each site drifted alone must fail it and name its file; each site's
# line deleted must fail it; set must move every site and leave nothing else changed but those lines.
set -uo pipefail

src=$1
tmp=$(mktemp -d "${TMPDIR:-/tmp}/kartta-drift.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
git clone -q --no-hardlinks "$src" "$tmp/t"
cd "$tmp/t" || exit 1
mkdir -p scripts
install -m 0755 "$src/scripts/version.sh" scripts/version.sh
git add scripts/version.sh
git -c user.name=x -c user.email=x@x commit -qm script --allow-empty
# the workspace version every site holds, as a regex
old=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
export OLD=${old//./\\.}

fail=0
# Fails unless the edit since the last checkout changed a line and --check refuses the tree.
check() {
  if git diff --quiet; then echo "FAIL: nothing drifted for $1"; fail=1; fi
  out=$(scripts/version.sh --check 2>&1); code=$?
  if [ "$code" -eq 0 ]; then echo "FAIL: $1 unseen: $out"; fail=1; else echo "caught ($code): $1"; fi
  git checkout -q -- .
}
scripts/version.sh --check || { echo "FAIL: clean tree fails --check"; fail=1; }

# file<TAB>the line to drift, as a perl regex, the first match of which gets 9.9.9 for its version
while IFS=$'\t' read -r file pattern; do
  perl -i -pe "if (!\$done && /$pattern/) { s/(version\"?(?: =|:) \")[^\"]*/\${1}9.9.9/; \$done = 1 }" "$file"
  if git diff --quiet; then echo "FAIL: nothing drifted for $file $pattern"; fail=1; fi
  out=$(scripts/version.sh --check 2>&1); code=$?
  # The workspace line itself drifted: every other site reports it as the workspace's version.
  if [ "$code" -eq 0 ] || ! grep -qE "$file: holds 9\.9\.9|the workspace 9\.9\.9" <<<"$out"; then
    echo "FAIL: drift unseen: $file $pattern -- exit $code: $out"; fail=1
  else
    echo "caught ($code): $file [$pattern]"
  fi
  git checkout -q -- .
done <<SITES
Cargo.toml	^version =
Cargo.toml	^kartta = \{
Cargo.toml	^kartta-walk = \{
crates/kartta-ffi/tests/golden/version.json	^ +"version": "
bindings/node/package.json	^\t"version"
bindings/node/package-lock.json	^\s{1,2}"version"
bindings/node/npm/darwin-arm64/package.json	^\t"version"
bindings/node/npm/linux-arm64-gnu/package.json	^\t"version"
bindings/node/npm/linux-x64-gnu/package.json	^\t"version"
SITES

# The lock's root entry, the second version line of the file.
perl -i -pe 'if (/^\s{3,}"version": "$ENV{OLD}"/ && !$done) { s/$ENV{OLD}/9.9.9/; $done = 1 }' \
  bindings/node/package-lock.json
check "lock root entry"

# The binding's dependencies on its platform packages, in the manifest and in the lock, and the lock's entry for one.
for file in bindings/node/package.json bindings/node/package-lock.json; do
  perl -i -pe 'if (!$done && /^\s+"\@gaijin\/kartta-[a-z0-9-]+": "$ENV{OLD}"/) { s/$ENV{OLD}/9.9.9/; $done = 1 }' \
    "$file"
  check "$file platform dependency"
done
perl -0 -i -pe 's/("node_modules\/\@gaijin\/kartta-[a-z0-9-]+": \{\n\s+"version": ")$ENV{OLD}/${1}9.9.9/' \
  bindings/node/package-lock.json
check "lock platform package entry"

# The first and the last kartta package of Cargo.lock, by name: a third-party entry can hold the same version.
for crate in kartta kartta-walk; do
  CRATE=$crate perl -0 -i -pe 's/(name = "$ENV{CRATE}"\nversion = ")$ENV{OLD}"/${1}9.9.9"/' Cargo.lock
  check "Cargo.lock $crate"
done

# A site with no version line at all.
perl -i -ne 'print unless /^\t"version"/' bindings/node/npm/darwin-arm64/package.json
out=$(scripts/version.sh --check 2>&1); code=$?
if [ "$code" -eq 0 ]; then echo "FAIL: missing line unseen: $out"; fail=1; else echo "caught ($code): missing line: $out"; fi
git checkout -q -- .

for bad in 1.0 v1.0.0 '1.0.0/x' ''; do
  scripts/version.sh "$bad" 2>/dev/null; code=$?
  [ "$code" -eq 64 ] || { echo "FAIL: '$bad' exit $code"; fail=1; }
done
if ! git diff --quiet; then echo "FAIL: a refused version changed the tree"; fail=1; fi

scripts/version.sh 12.34.56-rc.1 || { echo "FAIL: set"; fail=1; }
echo "changed lines per file:"
git diff --numstat
echo "lines still holding the old workspace version outside third-party lock entries:"
git grep -n -E "\"?version\"?( =|:) \"$OLD\"" -- Cargo.toml bindings crates/kartta-ffi/tests/golden/version.json \
  || echo none
if git diff -U0 | grep -E '^[-+][^-+]' | grep -vqE "$OLD|12\.34\.56-rc\.1"; then
  echo "FAIL: set changed a line that is no version"; fail=1
fi
git checkout -q -- .
scripts/version.sh 1.0.0 | tail -1
git diff --shortstat

[ "$fail" -eq 0 ] && echo "ALL PASS" || echo "FAILED"
exit "$fail"
