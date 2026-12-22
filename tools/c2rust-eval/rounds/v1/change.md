# v1 change: add "Lint budget" section at top of rules.md

## Evidence (train, 52 runs, 24 with no_lint_regress=0; runs may rise several lints)
Rising lints: unsafe_code 9, ptr_as_ptr 6, unsafe_op_in_unsafe_fn 6, multiple_unsafe_ops_per_block 7, cast_sign_loss 4, cast_possible_truncation 4, borrow_as_ptr 1.
Dominant pattern: refactors that shrink code but add `as` casts / extra `unsafe` blocks:
- func_findstring (4/4): one `unsafe{}` became two, plus `find.as_ptr() as *const c_char` -> unsafe_code+1, ptr_as_ptr+1.
- ar_member_pos (4/4): safe wrapper added inside `unsafe fn`: `let (name, mem) = unsafe { (CStr::from_ptr(name.cast()), CStr::from_ptr(mem)) };` -> unsafe_code+1, multiple_unsafe_ops+1.
- second_expansion_deps (4/4): `deps_found.wrapping_add(expanded.len() as u32)` -> cast_possible_truncation+1.
- allow_record_files (4/4): struct bundling with `prefix as u8` etc. -> cast_sign_loss +5..7.
- join_path (4/4): unsafe fn -> safe fn returning CString; caller gains unsafe ops -> unsafe_op_in_unsafe_fn+1.
Traces: the agent never ran `cargo clippy` in findstring/ar_member_pos (0 occurrences); rules.md only says "Run Clippy with -D warnings" and never mentions the gated counts, so the agent had no reason to compare counts.

## Change
Inserted a ~30-line "Lint budget" section before "## Issue tracking" (see change.patch): names the lints, requires a before/after clippy count per lint, one unsafe block per fn, no new `as` casts (use cast/try_from/from_ref), keep param types stable, revert on rise. No existing rule deleted.

## Risk
- Longer prompt / more tool calls; may reduce `improved`/`pass` if agents stop short of full cleanups.
- Clippy before/after runs could slow runs; no effect on builds/tests gates expected.
- "keep field types equal" may conflict with existing "prefer slices/ownership" rules, leading to less ambitious changes (scoped gate unaffected, likely better).
- Section is a bit over 25 lines (~30) for completeness.
