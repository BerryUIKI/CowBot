# ADR 0069: Per-segment risk grading and opaque commands

- Status: Accepted
- Date: 2026-11-30
- Discussion: [#314](https://github.com/BerryUIKI/CowBot/issues/314)
- Supersedes: None. Refines [ADR-0003](0003-risk-classification-and-approval.md).

## Context

`StaticRiskClassifier` graded an `execute_code` call by reading the first word of
the command, and then, if the command contained any shell operator, lowering a
read-only verdict to `Medium`. Two problems followed from that shape.

- **Plan mode could not investigate.** `PlanOnly` auto-approves `ReadOnly` and
  denies everything else. `grep foo src | head -20` and `git log --oneline |
  head` were graded `Medium` — not because anything in them writes, but because
  they contain a `|`. The mode's own instruction tells the agent to
  "investigate with read-only tools, then answer with a concrete, numbered
  plan"; the classifier denied exactly those tools.
- **SafeAuto could hand an unreadable call to a model.** Any command the static
  rules did not recognise fell through to `execute_code.default`, a `Medium`
  fallback. Under `SafeAuto` a `Medium` call goes to the model permission
  evaluator, which may auto-approve it. `bash -c '…'`, `python -c '…'`,
  `powershell -Command …`, and `echo $(…)` all landed there: the real work is in
  a quoted string or a nested command that no static rule ever looked at. The
  evaluator was asked to judge a call whose contents the safety layer had
  failed to read, so it had no static floor to hold (ADR-0003 decision 3) and
  nothing stopped it from saying `allow` with high confidence about a command it
  could only see truncated.

## Decision

### 1. Every segment is graded, and the riskiest one decides

`shell_segments` splits a command on `&&`, `||`, `;`, `|`, `&`, and newlines.
Each segment is graded on its own — read-only, low, or the `Medium` default —
and the command takes the highest level any segment produced.

Redirections stay inside their segment and are graded as a write: `cat a.txt >
b.txt` is `Medium`, `echo x > /etc/hosts` is `High`. `2>&1` and `<&3` duplicate a
descriptor rather than writing a file, so neither their `&` nor their `&`-after-
`>` is treated as a separator or a redirection.

Critical and high pattern scans still read the whole command, so
`cd build && rm -rf /` is `Critical` regardless of how it is split.

Splitting is unconditional, including on a `|` that sits inside a quoted
argument. That is deliberately conservative: an argument that only looks like a
separator splits a read-only command into pieces that then classify as
unrecognised, which is stricter than the truth rather than looser. A real shell
parser would be more accurate and is not worth the surface for a boundary whose
job is to be predictable.

### 2. A call the static layer cannot read is not a model decision

`RiskAssessment::allows_model_decision` is false for three rule ids:

- `execute_code.inline_program` — an interpreter or shell whose program arrives
  as an argument (`sh -c`, `bash -c`, `python -c`, `node -e`, `powershell
  -Command`, `cmd /c`), or a bare shell with no `-c` at all, which reads its
  program from a pipe.
- `execute_code.opaque_command` — a command substitution (`$(…)` or backticks).
- `unknown_tool` — a tool this build has no rule for.

These are graded `High` and `ApprovalService::authorize` skips the evaluator for
them, so they wait for a person instead. Running a script *file* — `python
tests.py`, `node server.js`, `bash build.sh` — is not this case: the program is
in a file the policy already sees, it is ordinary `Medium` work, and the
evaluator may still decide it.

The distinction the rule encodes is not "dangerous" versus "safe" but
**assessed** versus **unassessed**. An ordinary unrecognised command (`npm
install`) is a real `Medium` assessment and the evaluator may auto-approve it;
that is what makes `SafeAuto` useful. A command whose contents were never read
has no assessment to build on, and a model asked to fill that gap is being asked
to do the safety layer's job from a truncated string.

### 3. Plan mode's promise is now true

With segments graded individually, a pure read-only pipeline is `ReadOnly` and
Plan mode auto-approves it. `git status; rm -rf src` is `High` and denied by
`PlanOnly`'s own policy, which is the intended behaviour and does not depend on
Plan mode at all.

## Alternatives considered

- **Allowlist common read-only pipelines** (`grep … | head`, `git … | grep`).
  Rejected: a table of blessed pipeline shapes is a maintenance burden and
  still misses the next one somebody types. Per-segment grading solves the
  general case with less code.
- **Treat every composed command as `Medium` but let Plan mode allow `Medium`.**
  Rejected: that would let Plan mode run `cd src && npm run build`, which is a
  write. It moves the problem instead of solving it.
- **Keep the `Medium` fallback and let the evaluator judge inline programs.**
  Rejected: this is the gap being closed. The evaluator sees truncated arguments
  and a risk level that already claims the call is understood.
- **Parse the shell properly.** Rejected for now: a real parser is a large
  dependency, differs between `sh`, `cmd`, and PowerShell, and the classifier
  only needs a conservative over-estimate. The splitter errs toward *more*
  risk, which is the safe direction.

## Consequences

- Plan mode works as documented for read-only investigation. A pipeline that
  mixes a read with any write is denied, which is correct.
- Under `SafeAuto`, inline interpreter programs and command substitutions now
  ask a human on every call. A workflow built on `python -c` one-liners becomes
  noisy; the fix is to put the program in a file, which is also better practice
  and is not penalised.
- The rule-id set grows, and a future tool whose real work hides in its
  arguments needs an entry in `SHELL_WITH_INLINE_CODE`,
  `INTERPRETERS_WITH_INLINE_CODE`, or a new opaque rule.
- `Medium` no longer means "could be anything". It means "recognised as ordinary
  work this build has no specific rule for".
