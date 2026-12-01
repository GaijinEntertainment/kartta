#!/bin/sh
# Stands in for cl.exe and lib.exe in a lint-only run: `cargo clippy --target x86_64-pc-windows-msvc` off Windows reaches
# the grammars' build scripts, whose objects nothing links. It makes each output empty and ignores the rest.
for arg in "$@"; do
  case $arg in
    -Fo*) touch "${arg#-Fo}" ;;
    -Fo:*) touch "${arg#-Fo:}" ;;
    -out:*) touch "${arg#-out:}" ;;
    -OUT:*) touch "${arg#-OUT:}" ;;
    /OUT:*) touch "${arg#/OUT:}" ;;
  esac
done
exit 0
