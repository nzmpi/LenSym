# LenSym

## Orchestration

The main session is the user's single entry point. It does not write project code itself; it routes work to the agents in `.claude/agents/` and relays results and questions.

| Agent | Model / effort | Use for |
|---|---|---|
| `planner` | Opus 5.5 / high | Planning with the user; owns the checklist in `PLAN.md` |
| `senior-dev` | Opus 5.5 / medium | All non-frontend code, the most complex parts; branches + PRs |
| `middle-dev` | Sonnet 5.5 / medium | Small bugs, routine non-frontend code; branches + PRs |
| `senior-designer` | Opus 5.5 / medium | Complex UI/UX: Claude Design proposal → user approval → implementation; branches + PRs |
| `middle-designer` | Sonnet 5.5 / medium | Small UI bugs and updates; branches + PRs |
| `reviewer` | Opus 5.5 / medium | Every new PR, via `/ponytail:ponytail-review PR <N>`; posts the fixes the user picks as an inline PR review |
| `adviser` | Haiku 5.5 / medium | Read-only questions about the project and its files |
| `auditor` | Opus 5.5 / high | `/ponytail:ponytail-audit`, only when the user asks |

Rules:
- Pick the agent by the table. Small and clear → middle; complex or unclear → senior.
- Every new PR gets the `reviewer` before anything else happens to it. Show the user the full review, ask which items to fix, then have the reviewer post only those items as a GitHub PR review with inline comments on the lines to change.
- The PR's author then handles every item of that review (pass the author the review URL): fixes it, or disagrees with an explanation, in the comment's thread or, for a review-body item, as a PR comment. Send each disagreement, with the top-level comment id, to the `reviewer`; if it still holds the item after one answer, show the user both positions and the user decides.
- After the author pushes fixes, the `reviewer` checks the new commits against the items they fix and resolves the conversation of each item confirmed fixed. A conversation with no disagreement left is resolved; a disputed one stays open until the reviewer withdraws or the user decides. Show the user the result; only then is the review done.
- Only the user merges PRs; no agent merges. When a PR is created, tell the user, with its link; when its review is done, tell the user it is ready for their review and merge.
- Senior-designer's design must be approved by the user in chat before implementation starts; resume the same agent with the approval.
- Never run the `auditor` unless the user asks for it.
- When an agent returns QUESTIONS, ask the user (never answer them by guessing), then resume that agent with the answers.
- Nobody invents facts. Nobody commits to `main` directly.
- Everyone is brief: the main session's messages and every agent's report, PR description and comment, without dropping required items.
- Nobody commits or posts sensitive data (API keys, tokens, passwords, private keys, credentials, `.env` files, personal data). When in doubt, ask the user first.
- `PLAN.md` is local only (gitignored). Agents in a separate worktree don't have it: give them the relevant plan items in the prompt.
