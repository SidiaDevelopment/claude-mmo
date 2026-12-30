# Git and worktrees

## Problems

### `git worktree remove` says "Permission denied"

**Cause:** Windows keeps a folder that a program still has open (a shell
that stands in it, a build, an editor).
**Fix:** leave the folder, then `git worktree prune` from `D:/MMO`. If the
branch is still needed: `git worktree add -f <path> <branch>`. Do not
force anything that holds work that is not committed.

### `git branch -d` refuses a branch

**Cause:** it is not merged into the branch you are on.
**Fix:** merge first, or leave it and say so. Do not use `-D` on a branch
that is not yours.

### A file was committed with conflict markers

**Cause:** the merge was finished by a script that could not read the file
it was given (see [windows-shell.md](windows-shell.md), `/tmp`).
**Fix:** after every merge with conflicts:
`git diff --check` and `grep -rn "^<<<<<<<\|^>>>>>>>" .` before the commit.

### `.import/` shows up as untracked in `D:/MMO`

**Cause:** worktrees share the import folder of the checkout they belong
to, and that checkout's `.gitignore` does not have the line until the
branch that adds it is merged.
**Fix:** nothing. It can be deleted at any time.

## Tips

### Two agents in one worktree

Possible if they keep to different folders and only one of them commits.
The other must not run any git command that changes something. Each uses
its own `CARGO_TARGET_DIR`.

### Take "ours" for code, then wire the other side in

When a branch that reshaped a file meets one that added to it, taking one
side whole and adding the other's parts by hand is faster and safer than
solving every hunk.

### Code moved to another crate on one side, changed in place on the other

Git follows whole files that were moved (`camera.rs`) and merges into the new
place. It does not follow functions that moved out of a file which stayed
(`load_player` of `client/src/view/actors.rs`): only what clashes is marked, and
the other side's copy stays beside the shared one without a conflict. After such
a merge look for what is there twice: `git diff main -- <file>` should only
take away what the shared crate has.

### Worktrees of other agents

`git worktree list` shows them. Remove only your own.

### Edits land in the worktree of another agent

**Cause:** agents of one session share the scratchpad. A helper file there with a common name
(`env.sh`, with a `cd` in it) was overwritten by another agent, and the next edits went to
that agent's worktree.
**Fix:** a folder of your own in the scratchpad, and a helper that stops if
`git branch --show-current` is not your branch.
