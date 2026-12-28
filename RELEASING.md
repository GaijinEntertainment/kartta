# Releasing kartta

One version `X.Y.Z` goes out once, in lockstep, on every channel
([ADR 4.46](/design-docs/adr/4.46-release-scope.md)): the crates on crates.io, the npm packages, the Go module
`dev.gaijin.team/go/kartta`, and the GitHub release with the static libraries. The tag `vX.Y.Z` runs
`.github/workflows/release.yml`, which builds every target and then publishes along two branches that fail apart
([ADR 4.55](/design-docs/adr/4.55-release-workflow.md), [ADR 4.65](/design-docs/adr/4.65-npm-publish.md)):

- `build` → `checksums` → `crates` → `publish`, where `crates` uploads the crates, and `publish` pushes the Go tag
  `bindings/go/vX.Y.Z` and creates the GitHub release.
- `build` → `npm-pack` → `npm-publish`, where `npm-publish` uploads the seven npm packages, `@gaijin/kartta` last.

## What cannot be undone

- A tag names its commit for good. The ruleset `protect-release-tags` refuses to delete, move or update a `v*` or
  `bindings/go/v*` tag, and has no bypass actor.
- A crates.io version can never be overwritten, and its code cannot be deleted. A yank stops new resolutions from
  picking it, and a `Cargo.lock` that holds it still builds (Cargo's `publishing.md` and `cargo-yank.md`).
- An npm name and version can never be reused, even after an unpublish (npm's `npm-unpublish.md`). A deprecation
  warns whoever installs it (`npm-deprecate.md`).
- A Go version is an immutable snapshot, and a proxy keeps serving it. A later version's `go.mod` retracts it
  (the Go modules reference, "retract directive").
- A re-run builds the same commit and ref as the run it repeats, up to 30 days after it (GitHub's
  "Re-running workflows and jobs"). A re-run of failed jobs also re-runs the jobs that depend on them.

So a re-run can finish a cut whose tree is right, and nothing can change what `X.Y.Z` holds. **A fix that needs a new
commit is a lockstep `X.Y.(Z+1)` of every artifact**, cut from the start below, whatever channels `X.Y.Z` reached.

## Cut a release

1. On a branch, bring the READMEs and the other public documents in line with what changed since the last release, and
   run `scripts/version.sh X.Y.Z`. Its pull request runs the release workflow's builds and both publishes
   as dry runs.

2. On that branch, run the Claude Code line of `crates/kartta-mcp/README.md` in a shell of its own. A scratch
   configuration leaves yours as it is, and the check needs no login:

   ```sh
   set -eu
   scratch="$(mktemp -d)"
   cargo install --locked --path crates/kartta-mcp --root "$scratch"
   mkdir "$scratch/config" "$scratch/project"
   cd "$scratch/project"
   export CLAUDE_CONFIG_DIR="$scratch/config" PATH="$scratch/bin:$PATH"
   claude mcp add --scope user kartta -- kartta-mcp
   claude -p ok --output-format stream-json --verbose |
     jq -r 'select(.subtype == "init")
       | (.mcp_servers[] | select(.name == "kartta") | .status), (.tools[] | select(startswith("mcp__kartta__")))'
   ```

   The last command prints `connected`, then one `mcp__kartta__` line per tool of the default set: `find_call_path`,
   `find_existing`, `find_usages`, `glob`, `grep`, `index_stats` and `read_definitions`. The `init` event reports the
   server this session started. `claude mcp list` starts no user server in a folder nobody trusted, so in the scratch
   project it shows `kartta` as not checked (`claude mcp list --help`). A line that fails is a defect in the README: fix
   it on the branch against Claude Code's MCP documentation (`https://code.claude.com/docs/en/mcp`).

3. Merge the pull request once the dry runs and the check pass, and the maintainer who ordered the release approved its
   public documents as they stand in it.

4. Tag the merge commit on `main` and push the tag: `git tag vX.Y.Z <commit>`, then `git push origin vX.Y.Z`.

5. Once both branches finish, run the install checks from the registries on every target:
   `gh workflow run verify-release.yml --ref vX.Y.Z -f version=X.Y.Z`. A check that fails on what the release published
   is a defect in it: see "A defect in a published release" below.

## When a cut fails

Read which jobs failed in the run. The two branches fail apart, so take the section of each branch that stopped: a run
can need both. "Re-run" means **Re-run failed jobs** on that run, or `gh run rerun <run-id> --failed`.

### Nothing uploaded: `versions` or `build` failed

Every other job waits on these, so no registry and no release holds `X.Y.Z`. A runner or network fault: re-run. A
defect in the tree: fix it on `main` and cut `X.Y.(Z+1)`. The tag `vX.Y.Z` stays on a commit no channel ships.

### The crates are not out: `checksums` or `crates` failed

`crates` waits on `checksums`, and `publish` on `crates`, so the Go tag and the GitHub release are not out either.

- **`checksums` failed**: nothing of this branch uploaded. Re-run.
- **Before any upload**, a crate that fails to package or verify is a defect in the tree: `X.Y.(Z+1)`.
- **For want of a publisher**: the `rust-lang/crates-io-auth-action` step fails before any upload when no crate holds
  a trusted publisher of this repository and `release.yml`. When only some crates lack one, crates.io refuses the
  first of them to upload, after the crates before it went out. Add each missing publisher (below), then re-run, which
  leaves out what went out.
- **Midway**, some crates uploaded: re-run. `scripts/publish-crates.sh` leaves out each crate whose version the index
  lists. A re-run that comes before the index lists the last upload tries that crate again and crates.io refuses it;
  re-run again later.
- **Nothing more can upload** from this tree: cut `X.Y.(Z+1)`. The crates already at `X.Y.Z` stay, and they build,
  because each one uploaded after the crates it depends on.

### The crates are out, the GitHub release is not: `publish` failed

Re-run. A push of `bindings/go/vX.Y.Z` to the commit it already names changes nothing, and the ruleset allows creating
the tag. Until the release exists, the Go module resolves and links against no archive.

`gh release create` makes a draft, uploads each asset, then publishes it, in separate requests (`gh release create
--help`). When a failed upload left a draft, delete it before the re-run: `gh release delete vX.Y.Z` deletes the
release and keeps the tag.

### npm is not out: `npm-pack` or `npm-publish` failed

npm resolves no `@gaijin/kartta@X.Y.Z` until `@gaijin/kartta` itself is out. What the crates branch published serves its
consumers meanwhile.

- **`npm-pack` failed**: nothing of this branch uploaded. A runner or network fault: re-run. A defect in the tree:
  `X.Y.(Z+1)`.
- **For want of a publisher**: `npm publish` of a package fails with `ENEEDAUTH` when it holds no trusted publisher
  of this repository and `release.yml`, or holds one that expired, which npm does to a publisher no publish used
  within 2 days of its creation. Any package before it is out. Delete an expired one, add the publisher (below), then
  re-run within 2 days; the script skips what is out.
- **Midway**, some target packages uploaded and `@gaijin/kartta` not: re-run. `scripts/npm-publish.sh` skips each
  version the registry holds and publishes `@gaijin/kartta` last, so no install of `@gaijin/kartta` reaches a missing
  target's package.
- **Nothing more can upload** from this tree, or the 30 days of re-runs are over: cut `X.Y.(Z+1)`. The other channels'
  `X.Y.Z` stay as they are, and so do the target packages already at `X.Y.Z`, which no `@gaijin/kartta` reaches.

### A defect in a published release

Fix it on `main` and cut `X.Y.(Z+1)`, with these in the same release:

- `retract vX.Y.Z // <the defect>` in `bindings/go/go.mod`, so `go get` passes over `X.Y.Z`.

Once `X.Y.(Z+1)` is out:

- Yank each crate the defect reaches: `cargo yank --version X.Y.Z <crate>`. A lockfile that holds it still builds.
- Deprecate each npm package the defect reaches: `npm deprecate <package>@X.Y.Z "<the defect>; use X.Y.(Z+1)"`.
- Edit the `vX.Y.Z` release's notes to name the defect and the version that fixes it.

A version without the defect stays as it is: a yank or a deprecation is for the consumers of a defect.

## The settings a cut relies on

The maintainer set these when the repository went public (#144), before the first tag, except the npm publishers,
which went in within the 2 days before it. Before each cut, read back the settings a `gh api` line below names. The two
publisher items are read only for a cut that adds a crate or an npm package, which first takes its `0.0.0` and its
publisher: a publisher a release has used stays in place.

- [ ] Secret scanning and its push protection are on:
      `gh api repos/GaijinEntertainment/kartta --jq .security_and_analysis`.
- [ ] Dependabot alerts are on: `gh api repos/GaijinEntertainment/kartta/vulnerability-alerts` succeeds, and fails
      with 404 while they are off (GitHub's REST "Check if vulnerability alerts are enabled for a repository").
- [ ] Dependabot security updates are on:
      `gh api repos/GaijinEntertainment/kartta --jq .security_and_analysis.dependabot_security_updates`.
- [ ] The default `GITHUB_TOKEN` permission is read, under Settings → Actions → General → Workflow permissions:
      `gh api repos/GaijinEntertainment/kartta/actions/permissions/workflow --jq .default_workflow_permissions`.
- [ ] Every action must be pinned to a full commit SHA, under Settings → Actions → General:
      `gh api repos/GaijinEntertainment/kartta/actions/permissions --jq .sha_pinning_required`.
- [ ] The description and the homepage are set:
      `gh api repos/GaijinEntertainment/kartta --jq '.description, .homepage'`.
- [ ] The repository is public, since npm signs no provenance for a private one:
      `gh api repos/GaijinEntertainment/kartta --jq .visibility` prints `public`.
- [ ] Each crate whose `publish` is unset holds a GitHub trusted publisher on crates.io: owner `GaijinEntertainment`,
      repository `kartta`, workflow `release.yml`, no environment. Its page's Settings, Trusted Publishing, lists it. A
      crate new to the workspace first takes a `0.0.0` published by hand, since crates.io adds a publisher only to a
      crate it holds ([ADR 4.55](/design-docs/adr/4.55-release-workflow.md)).
- [ ] Each of the seven npm packages holds a GitHub Actions trusted publisher: repository `GaijinEntertainment/kartta`,
      workflow `release.yml`, no environment, `npm publish` allowed. `npm trust list <package>` lists it. npm expires a
      publisher that no publish used within 2 days of its creation, so add each within the 2 days before the first tag;
      a new package first takes a `0.0.0` published by hand ([ADR 4.65](/design-docs/adr/4.65-npm-publish.md)).
- [ ] The ruleset `protect-release-tags` stands as "What cannot be undone" relies on: active on `refs/tags/v*` and
      `refs/tags/bindings/go/v*`, with the rules `deletion`, `non_fast_forward` and `update` and no bypass actor.
      `gh api repos/GaijinEntertainment/kartta/rulesets --jq '.[] | select(.name == "protect-release-tags") | .id'`
      names its id, then `gh api repos/GaijinEntertainment/kartta/rulesets/<id>
      --jq '{enforcement, bypass_actors, include: .conditions.ref_name.include, rules: [.rules[].type]}'` reads it.
