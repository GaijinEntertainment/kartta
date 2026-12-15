#!/bin/sh
set -eu

# Prints NAME=image for each stage of .github/images/Dockerfile, NAME being the stage's name in capitals, in the form
# $GITHUB_ENV takes. Runs from the repository's root.
awk '$1 == "FROM" && $3 == "AS" { print toupper($4) "=" $2 }' .github/images/Dockerfile
