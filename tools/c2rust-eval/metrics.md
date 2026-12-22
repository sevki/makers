# c2rust-cleanup grading (lint-driven)

Each (case, rep) runs `claude -p` (model under test: claude-opus-5-5) in a throwaway git worktree with the AGENTS.md rules (`AGENTS.md`, the artifact being tuned) as its instructions. The grader then runs the real toolchain on the result.

Deny-target lint set, counted by clippy on the production lib build (cfg(test) code excluded, so preserved `_unsafe_oracle` modules cost nothing):
unsafe_code, unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks, missing_safety_doc, multiple_unsafe_ops_per_block, ptr_as_ptr, ptr_offset_with_cast, borrow_as_ptr, cast_possible_truncation, cast_sign_loss, cast_possible_wrap.

Gates: builds (incl. cfg(test)-only modules), tests (`cargo test --lib`), clippy_clean (no new non-target warning crate-wide), no_lint_regress (no target lint rises crate-wide), no_new_allow (net `allow`/`expect` attributes must not rise), scoped (<=3 files, <=400 changed lines, no deleted tests).
Done-ness: transform cases need lint_delta >= 1; allow_removal cases need the named `allow(lint)` gone from its file; extern_c cases need the function to stop being `extern "C"` (callers and build still fine), or to stay `extern "C"` with a doc comment that says why (mentions ABI, callback, libc, signal, atexit or function pointer; a keyword check, not a judgement of the explanation).
headline `pass` = all gates and done-ness. Reported alongside: lint_delta, allows_removed, unsafe_code_delta, oracle_kept, guard_added (informational).

Known limits: byte-identical behaviour vs the C oracle and "idiomatic" taste are not measured; tests+clippy are the proxy. compat.rs is compiled only under cfg(test)/wasm, so lib lints cannot see it (its cases were dropped). The 7 `allow(non_camel_case_types)` on type aliases in file.rs are shadowed by the crate-level allow in lib.rs, so removing them alone changes nothing (their cases were dropped); the real ratchet is lib.rs's two crate-level allows.
