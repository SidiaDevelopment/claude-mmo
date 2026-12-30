# Notes for agents

What agents learned while working on this project: problems they ran into
with their cause and their fix, and tips that save the next one time. Look
here **before** you start on something and **when** something goes wrong.

## Add to it, unasked

Whenever you learn something the next agent would want to know, write it
down here before you finish, without being asked. That is part of the work.
It is worth an entry if:

* something cost you more than a few minutes and the cause was not obvious,
* a tool, a library or the machine behaved differently than you expected,
* you found a faster or safer way to do something that is done often,
* a check failed for a reason that has nothing to do with the change.

It is not worth an entry if the code, a README or `git log` already says it.
If an entry turns out to be wrong or out of date, correct or delete it.

## Where

| Page | About |
| --- | --- |
| [building.md](building.md) | cargo, the target directory, dependencies, lints |
| [testing.md](testing.md) | which checks to run, and failures that are not yours |
| [git-and-worktrees.md](git-and-worktrees.md) | branches, worktrees, merging, several agents at once |
| [windows-shell.md](windows-shell.md) | Git Bash, PowerShell and Python on this machine |
| [servers.md](servers.md) | the services: cores, ownership, borders between areas, gateway |
| [engine.md](engine.md) | the engine and egui |
| [editor.md](editor.md) | the editor: looking at it without a window, its tests |
| [areas.md](areas.md) | one map on several cores: borders, hand-overs, their tests |
| [keeper.md](keeper.md) | items and gold: the keeper, its tests, how much it can do |
| [maps.md](maps.md) | map files, the generated large map, its tests |
| [assets-and-import.md](assets-and-import.md) | pictures, models, sounds and how they are imported |

A new area gets a new page and a line in this table.

## How an entry looks

Each page has two parts, **Problems** and **Tips**. Keep an entry short:

```markdown
### What one sees, in a few words

**Cause:** why it happens.
**Fix:** what to do. A command, if there is one.
```

A tip is a heading and a sentence or two. Write what is true now, not the
story of how you found it.
