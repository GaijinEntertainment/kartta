#!/bin/zsh
# Merges one PR by rebase and removes its branch, each step gated on the one before.
# usage: harness land pr <pr> <branch> [<issue>...]
# Stops with exit 1 and removes nothing unless the configured checkout is on main, <branch> is the PR's head, ci-ok
# passed, harness leak check finds nothing in the PR's text, commit messages and added lines, and GitHub reports the PR
# MERGED. After the merge it removes the branch's worktree, local branch and remote branch, then fast-forwards main.
setopt err_exit no_unset
if [[ ${1:-} == (-h|--help) || $# -lt 2 ]]; then
  print -r -- "usage: harness land pr <pr> <branch> [<issue>...]"
  exit 0
fi
repo=${HARNESS_GITHUB:?run through harness/harness}
main=$HARNESS_KARTTA
pr=$1 branch=$2
shift 2
on=$(git -C $main symbolic-ref -q --short HEAD || true)
if [[ $on != main ]]; then
  print -r -- "not landed: $main is on '$on', not main, so the fast-forward after the merge would move another branch"
  exit 1
fi

head=$(gh pr view $pr --repo $repo --json headRefName --jq .headRefName)
if [[ $head != "$branch" ]]; then
  print -r -- "not landed: PR $pr's head is '$head', not '$branch'"
  exit 1
fi
ci=$(gh pr checks $pr --repo $repo --json name,bucket --jq '.[] | select(.name=="ci-ok") | .bucket')
if [[ $ci != pass ]]; then
  print -r -- "not landed: ci-ok is '$ci'"
  exit 1
fi
leak=/tmp/land-leak-$pr
mkdir -p $leak
gh pr view $pr --repo $repo --json title,body,commits \
  --jq '.title, .body, (.commits[] | .messageHeadline, .messageBody)' > $leak/text
if ! gh pr diff $pr --repo $repo > $leak/diff; then
  print -r -- "not landed: gh pr diff failed, so the added lines went unchecked"
  exit 1
fi
{ rg '^\+' $leak/diff || (( $? == 1 )) } > $leak/added
# Dependabot's PR text quotes a dependency's release notes, whose words can match a leak word by chance.
[[ $branch == dependabot/* ]] && export LEAK_ALLOW="$("$HARNESS" config get leak.allow_dependabot)"
if ! "$HARNESS" leak check $leak/text $leak/added; then
  print -r -- "not landed: the PR names a non-public repository"
  exit 1
fi
if ! gh pr merge $pr --repo $repo --rebase; then
  print -r -- "not landed: the merge was refused"
  exit 1
fi
state=$(gh pr view $pr --repo $repo --json state --jq .state)
if [[ $state != MERGED ]]; then
  print -r -- "not landed: the PR is $state"
  exit 1
fi

worktree=$HARNESS_WORKTREES/$branch
if [[ -d $worktree ]]; then
  git -C $main worktree remove $worktree
fi
if git -C $main show-ref -q --verify refs/heads/$branch; then
  git -C $main branch -q -D $branch
fi
# GitHub deletes a merged PR's branch on its own, so the delete can race it and find nothing left to delete.
remote=$(git -C $main ls-remote origin refs/heads/$branch)
if [[ -n $remote ]] && ! git -C $main push -q origin --delete $branch 2>/dev/null; then
  remote=$(git -C $main ls-remote origin refs/heads/$branch)
  if [[ -n $remote ]]; then
    print -r -- "merged, but origin still holds $branch"
    exit 1
  fi
fi
git -C $main fetch -q origin
git -C $main merge -q --ff-only origin/main
print -r -- "landed $branch at $(git -C $main log -1 --format='%h %s')"

status_query='query($owner:String!,$name:String!,$n:Int!){repository(owner:$owner,name:$name){issue(number:$n){
  projectItems(first:5){nodes{fieldValueByName(name:"Status"){... on ProjectV2ItemFieldSingleSelectValue{name}}}}}}}'
for issue in "$@"; do
  board=$(gh api graphql -f query=$status_query -f owner=${repo%%/*} -f name=${repo#*/} -F n=$issue \
    --jq '.data.repository.issue.projectItems.nodes[0].fieldValueByName.name')
  print -r -- "#$issue $(gh issue view $issue --repo $repo --json state --jq .state) $board"
done
