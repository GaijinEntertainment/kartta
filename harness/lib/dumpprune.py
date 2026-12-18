#!/usr/bin/env -S python3 -I
"""Remove every key of the dump cache that nothing holds, whatever its age, and print the cache's size before and after.

usage: harness dump prune

A key stays while `dump one --pin` marks it, while a live `unit-*` branch holds a commit the key records (the rule
`dump one` prunes by after 48 hours unused: a commit the branch holds or held before a rebase, or the base each of
those sat on), while it is the key of the tip of `origin/main`, which the next unit starts from, and while a `dump one`
run holds it. A removed key's checkout leaves `git worktree list` with it. The prune waits for a build that runs, since
the key it would remove may be the one building.
"""
import sys
import time

import dumpcache


def main():
    if sys.argv[1:]:
        sys.exit(__doc__)
    before = dumpcache.cache_size()
    with dumpcache.locked(dumpcache.CACHE / ".build.lock"):
        main_key = dumpcache.commit_key(dumpcache.git("rev-parse", "--verify", "origin/main"))
        dumpcache.prune_unlocked(time.time(), keep_seconds=0, held={main_key})
    after = dumpcache.cache_size()
    print(f"dump cache at {dumpcache.CACHE}: {before[0] / 1e9:.1f} GB in {before[1]} keys before, "
          f"{after[0] / 1e9:.1f} GB in {after[1]} keys after")


if __name__ == "__main__":
    main()
