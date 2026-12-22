# c2rust-cleanup eval

Measures how well an agent following `AGENTS.md` removes non-idiomatic c2rust output, graded by the real toolchain (no model judge).

Each (case, rep) runs `claude -p` in a throwaway `git worktree`, then `cargo apfmt` formats the result and `grade.py` checks it. A run passes only if every gate holds: builds, tests, no new clippy warnings, no target lint rising crate-wide, no new `allow`, at most 3 files / 400 changed lines, and the case-specific "improved" check. See `metrics.md` for the exact definitions and what is not measured (idiom quality, byte-for-byte parity with the C oracle).

## Run

```bash
cargo install apfmt                 # needs a rustc new enough for apfmt (1.98+ at the time of writing); or set EVAL_APFMT_BIN
python3 tools/c2rust-eval/run_eval.py --variant v0 --reps 2 --concurrency 3
python3 tools/c2rust-eval/run_eval.py --variant v1 --rules path/to/other-rules.md   # compare another rules file
```

Needs the `claude` CLI logged in. Output goes to `tools/c2rust-eval/<variant>/` (ignored by git); runs are resumable per (case, rep). `regrade.py <variant>` re-grades saved patches without model calls. Cases pin `base` to commit `dad4e4b`, the apfmt-formatted tree; the split in `_state.json` is a stratified random train/test split (the analyzer in a hill-climb should read train traces only).

Runs use your Claude plan allowance: roughly $35 by the CLI's own estimate for 58 runs on `claude-opus-5-5`, about 30-40 minutes at concurrency 3.

## Results so far (`claude-opus-5-5`, 31 cases x 2 reps)

| Rules | Train | Test | All |
|---|---|---|---|
| v0 (AGENTS.md before this PR) | 50% | 47% | 48% |
| v1 (+ lint budget) | 61% | 65% | 63% |
| v2 (this PR's AGENTS.md) | 89% | 85% | 87% |

v2 over v1 on test is +21 points (95% CI 0 to +44, resampled over cases), so treat that part as likely but not settled. `no_lint_regress` went 63% -> 95% -> 100%. Change notes for each round are in `rounds/`.

## Known limits

- The pass criterion is lint counts, not idiom. Read some diffs before trusting a high number.
- `extern_c` is only 5 cases and v0-v2 never mention it in the rules; those numbers are unprompted behaviour.
- `loop_simplify` has one case, which no version passes.
- The self-test script used while building the harness (null / known-bad / known-good edits) is not included; its case list went stale. Re-create it before changing `grade.py`.
