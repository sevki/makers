# v2 change (train, v1 pass=0 runs: 11 of 26)
Causes: improved with zero delta, agent rewrote but no counted lint dropped (4: findstring x2, vpath_lookup x2);
keep_unsafe case where agent safe-ified a signal handler (2); scoped, signature change touching 5 files (2);
no_new_allow, an #[allow] copied into oracle/test code (2); no_lint_regress via caller ripple (1).
Underlying: v1 rule 1's baseline command lacks `-W <lints>`, so agents saw nothing ("the lints ... don't appear in
cargo clippy --lib output") and verified "by construction".
Snippets: "The strict lints the rules list aren't switched on in this crate's clippy config, so they weren't counted directly."
"Clippy shows the same lint categories as the baseline" (delta 0, improved=0).
Change: rule 1 replaced with a -W JSON counting command; new "Making progress inside the budget" section (14 lines) with
conversions that lower counts, no copied allows, 3-file signature guidance, keep extern "C" callback signatures.
Risk: longer prompt; "keep callback signature" may block valid safe-fn conversions for non-callback; command is untested.
