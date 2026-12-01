#!/bin/sh
# usage: skipcheck.sh <checkout> <dir> <held-package> <held-version>
# The registry loop of scripts/npm-publish.sh, with every package's URL pointed at one the registry holds: each line
# must read "skipped", and npm publish must not run.
set -eu
dir=$(cd "$2" && pwd)
cd "$1"
version=$(node -p 'require("./bindings/node/package.json").version')
packages=
for target in bindings/node/npm/*/; do
  target=${target%/}
  packages="$packages kartta-${target##*/}"
done
packages="$packages kartta"
for package in $packages; do
  status=$(curl -sS -o /dev/null -w '%{http_code}' "https://registry.npmjs.org/$3/$4")
  case $status in
    200) printf '%s@%s is on the registry: skipped\n' "$package" "$version" ;;
    404) printf 'would publish %s\n' "$dir/$package-$version.tgz" ;;
    *)
      printf 'the registry answered %s for %s@%s\n' "$status" "$package" "$version" >&2
      exit 1
      ;;
  esac
done
