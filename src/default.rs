//! Data base of default implicit rules and default variables.
//!
//! Port of `default.c`. The tables hand out `*const c_char` pointers because
//! the consumers (`install_pattern_rule`, `define_variable_in_set`, ...) are
//! still C-shaped APIs shared across modules.

use ::core::{ffi::CStr, ptr::null};

use crate::{
    dep::DepNode,
    ffi_types::size_t,
    file::{enter_file, enter_prereqs},
    recipe::Recipe,
    rule::install_pattern_rule,
    variable::{o_default, undefine_variable_in_set},
};

/// The default `.SUFFIXES` list, in the order in which the corresponding
/// suffix rules are tried.
///
/// It is both the `SUFFIXES` variable's value and the word list that
/// [`install_builtin_suffixes`] enters as `.SUFFIXES` prerequisites.
const DEFAULT_SUFFIXES: &CStr =
    c".out .a .ln .o .c .cc .C .cpp .p .f .F .m .r .y .l .ym .yl .s .S .mod .sym .def .h .info .dvi .tex .texinfo .texi .txinfo .w .ch .web .sh .elc .el";

/// Default non-terminal pattern rules: (target, deps, recipe).
const DEFAULT_PATTERN_RULES: &[(&CStr, &CStr, &CStr)] = &[
    (c"(%)", c"%", c"$(AR) $(ARFLAGS) $@ $<"),
    (c"%.out", c"%", c"@rm -f $@ \n cp $< $@"),
    // Syntax is "ctangle foo.w foo.ch foo.c".
    (c"%.c", c"%.w %.ch", c"$(CTANGLE) $^ $@"),
    // Syntax is "cweave foo.w foo.ch foo.tex".
    (c"%.tex", c"%.w %.ch", c"$(CWEAVE) $^ $@"),
];

/// Default terminal pattern rules (RCS and SCCS checkouts).
const DEFAULT_TERMINAL_RULES: &[(&CStr, &CStr, &CStr)] = &[
    // RCS.
    (c"%", c"%,v", c"$(CHECKOUT,v)"),
    (c"%", c"RCS/%,v", c"$(CHECKOUT,v)"),
    (c"%", c"RCS/%", c"$(CHECKOUT,v)"),
    // SCCS.
    (c"%", c"s.%", c"$(GET) $(GFLAGS) $(SCCS_OUTPUT_OPTION) $<"),
    (
        c"%",
        c"SCCS/s.%",
        c"$(GET) $(GFLAGS) $(SCCS_OUTPUT_OPTION) $<",
    ),
];

/// Default old-style suffix rules: (suffix target, recipe).
const DEFAULT_SUFFIX_RULES: &[(&CStr, &CStr)] = &[
    (c".o", c"$(LINK.o) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".s", c"$(LINK.s) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".S", c"$(LINK.S) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".c", c"$(LINK.c) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".cc", c"$(LINK.cc) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".C", c"$(LINK.C) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".cpp", c"$(LINK.cpp) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".f", c"$(LINK.f) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".m", c"$(LINK.m) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".p", c"$(LINK.p) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".F", c"$(LINK.F) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".r", c"$(LINK.r) $^ $(LOADLIBES) $(LDLIBS) -o $@"),
    (c".mod", c"$(COMPILE.mod) -o $@ -e $@ $^"),
    (c".def.sym", c"$(COMPILE.def) -o $@ $<"),
    (c".sh", c"cat $< >$@ \n chmod a+x $@"),
    (c".s.o", c"$(COMPILE.s) -o $@ $<"),
    (c".S.o", c"$(COMPILE.S) -o $@ $<"),
    (c".c.o", c"$(COMPILE.c) $(OUTPUT_OPTION) $<"),
    (c".cc.o", c"$(COMPILE.cc) $(OUTPUT_OPTION) $<"),
    (c".C.o", c"$(COMPILE.C) $(OUTPUT_OPTION) $<"),
    (c".cpp.o", c"$(COMPILE.cpp) $(OUTPUT_OPTION) $<"),
    (c".f.o", c"$(COMPILE.f) $(OUTPUT_OPTION) $<"),
    (c".m.o", c"$(COMPILE.m) $(OUTPUT_OPTION) $<"),
    (c".p.o", c"$(COMPILE.p) $(OUTPUT_OPTION) $<"),
    (c".F.o", c"$(COMPILE.F) $(OUTPUT_OPTION) $<"),
    (c".r.o", c"$(COMPILE.r) $(OUTPUT_OPTION) $<"),
    (c".mod.o", c"$(COMPILE.mod) -o $@ $<"),
    (c".c.ln", c"$(LINT.c) -C$* $<"),
    (
        c".y.ln",
        c"$(YACC.y) $< \n $(LINT.c) -C$* y.tab.c \n $(RM) y.tab.c",
    ),
    (
        c".l.ln",
        c"@$(RM) $*.c\n $(LEX.l) $< > $*.c\n$(LINT.c) -i $*.c -o $@\n $(RM) $*.c",
    ),
    (c".y.c", c"$(YACC.y) $< \n mv -f y.tab.c $@"),
    (c".l.c", c"@$(RM) $@ \n $(LEX.l) $< > $@"),
    (c".ym.m", c"$(YACC.m) $< \n mv -f y.tab.c $@"),
    (c".lm.m", c"@$(RM) $@ \n $(LEX.m) $< > $@"),
    (c".F.f", c"$(PREPROCESS.F) $(OUTPUT_OPTION) $<"),
    (c".r.f", c"$(PREPROCESS.r) $(OUTPUT_OPTION) $<"),
    // This might actually make lex.yy.c if there's no %R% directive in $*.l,
    // but in that case why were you trying to make $*.r anyway?
    (c".l.r", c"$(LEX.l) $< > $@ \n mv -f lex.yy.r $@"),
    (c".S.s", c"$(PREPROCESS.S) $< > $@"),
    (c".texinfo.info", c"$(MAKEINFO) $(MAKEINFO_FLAGS) $< -o $@"),
    (c".texi.info", c"$(MAKEINFO) $(MAKEINFO_FLAGS) $< -o $@"),
    (c".txinfo.info", c"$(MAKEINFO) $(MAKEINFO_FLAGS) $< -o $@"),
    (c".tex.dvi", c"$(TEX) $<"),
    (c".texinfo.dvi", c"$(TEXI2DVI) $(TEXI2DVI_FLAGS) $<"),
    (c".texi.dvi", c"$(TEXI2DVI) $(TEXI2DVI_FLAGS) $<"),
    (c".txinfo.dvi", c"$(TEXI2DVI) $(TEXI2DVI_FLAGS) $<"),
    (c".w.c", c"$(CTANGLE) $< - $@"),
    (c".web.p", c"$(TANGLE) $<"),
    (c".w.tex", c"$(CWEAVE) $< - $@"),
    (c".web.tex", c"$(WEAVE) $<"),
];

/// Default variables: (name, value). Defined as recursively-expanding with
/// `o_default` origin so makefiles and the environment can override them.
const DEFAULT_VARIABLES: &[(&CStr, &CStr)] = &[
    (c"AR", c"ar"),
    (c"ARFLAGS", c"-rv"),
    (c"AS", c"as"),
    (c"CC", c"cc"),
    (c"OBJC", c"cc"),
    (c"CXX", c"g++"),
    (
        c"CHECKOUT,v",
        c"+$(if $(wildcard $@),,$(CO) $(COFLAGS) $< $@)",
    ),
    (c"CO", c"co"),
    (c"COFLAGS", c""),
    (c"CPP", c"$(CC) -E"),
    (c"FC", c"f77"),
    // System V uses these, so explicit rules using them should work.
    // However, there is no way to make implicit rules use them and FC.
    (c"F77", c"$(FC)"),
    (c"F77FLAGS", c"$(FFLAGS)"),
    (c"GET", c"get"),
    (c"LD", c"ld"),
    (c"LEX", c"lex"),
    (c"LINT", c"lint"),
    (c"M2C", c"m2c"),
    (c"PC", c"pc"),
    (c"YACC", c"yacc"),
    (c"MAKEINFO", c"makeinfo"),
    (c"TEX", c"tex"),
    (c"TEXI2DVI", c"texi2dvi"),
    (c"WEAVE", c"weave"),
    (c"CWEAVE", c"cweave"),
    (c"TANGLE", c"tangle"),
    (c"CTANGLE", c"ctangle"),
    (c"RM", c"rm -f"),
    (c"LINK.o", c"$(CC) $(LDFLAGS) $(TARGET_ARCH)"),
    (
        c"COMPILE.c",
        c"$(CC) $(CFLAGS) $(CPPFLAGS) $(TARGET_ARCH) -c",
    ),
    (
        c"LINK.c",
        c"$(CC) $(CFLAGS) $(CPPFLAGS) $(LDFLAGS) $(TARGET_ARCH)",
    ),
    (
        c"COMPILE.m",
        c"$(OBJC) $(OBJCFLAGS) $(CPPFLAGS) $(TARGET_ARCH) -c",
    ),
    (
        c"LINK.m",
        c"$(OBJC) $(OBJCFLAGS) $(CPPFLAGS) $(LDFLAGS) $(TARGET_ARCH)",
    ),
    (
        c"COMPILE.cc",
        c"$(CXX) $(CXXFLAGS) $(CPPFLAGS) $(TARGET_ARCH) -c",
    ),
    (c"COMPILE.C", c"$(COMPILE.cc)"),
    (c"COMPILE.cpp", c"$(COMPILE.cc)"),
    (
        c"LINK.cc",
        c"$(CXX) $(CXXFLAGS) $(CPPFLAGS) $(LDFLAGS) $(TARGET_ARCH)",
    ),
    (c"LINK.C", c"$(LINK.cc)"),
    (c"LINK.cpp", c"$(LINK.cc)"),
    (c"YACC.y", c"$(YACC) $(YFLAGS)"),
    (c"LEX.l", c"$(LEX) $(LFLAGS) -t"),
    (c"YACC.m", c"$(YACC) $(YFLAGS)"),
    (c"LEX.m", c"$(LEX) $(LFLAGS) -t"),
    (c"COMPILE.f", c"$(FC) $(FFLAGS) $(TARGET_ARCH) -c"),
    (c"LINK.f", c"$(FC) $(FFLAGS) $(LDFLAGS) $(TARGET_ARCH)"),
    (
        c"COMPILE.F",
        c"$(FC) $(FFLAGS) $(CPPFLAGS) $(TARGET_ARCH) -c",
    ),
    (
        c"LINK.F",
        c"$(FC) $(FFLAGS) $(CPPFLAGS) $(LDFLAGS) $(TARGET_ARCH)",
    ),
    (c"COMPILE.r", c"$(FC) $(FFLAGS) $(RFLAGS) $(TARGET_ARCH) -c"),
    (
        c"LINK.r",
        c"$(FC) $(FFLAGS) $(RFLAGS) $(LDFLAGS) $(TARGET_ARCH)",
    ),
    (
        c"COMPILE.def",
        c"$(M2C) $(M2FLAGS) $(DEFFLAGS) $(TARGET_ARCH)",
    ),
    (
        c"COMPILE.mod",
        c"$(M2C) $(M2FLAGS) $(MODFLAGS) $(TARGET_ARCH)",
    ),
    (
        c"COMPILE.p",
        c"$(PC) $(PFLAGS) $(CPPFLAGS) $(TARGET_ARCH) -c",
    ),
    (
        c"LINK.p",
        c"$(PC) $(PFLAGS) $(CPPFLAGS) $(LDFLAGS) $(TARGET_ARCH)",
    ),
    (c"LINK.s", c"$(CC) $(ASFLAGS) $(LDFLAGS) $(TARGET_MACH)"),
    (c"COMPILE.s", c"$(AS) $(ASFLAGS) $(TARGET_MACH)"),
    (
        c"LINK.S",
        c"$(CC) $(ASFLAGS) $(CPPFLAGS) $(LDFLAGS) $(TARGET_MACH)",
    ),
    (
        c"COMPILE.S",
        c"$(CC) $(ASFLAGS) $(CPPFLAGS) $(TARGET_MACH) -c",
    ),
    (c"PREPROCESS.S", c"$(CPP) $(CPPFLAGS)"),
    (
        c"PREPROCESS.F",
        c"$(FC) $(FFLAGS) $(CPPFLAGS) $(TARGET_ARCH) -F",
    ),
    (
        c"PREPROCESS.r",
        c"$(FC) $(FFLAGS) $(RFLAGS) $(TARGET_ARCH) -F",
    ),
    (
        c"LINT.c",
        c"$(LINT) $(LINTFLAGS) $(CPPFLAGS) $(TARGET_ARCH)",
    ),
    (c"OUTPUT_OPTION", c"-o $@"),
    (c".LIBPATTERNS", c"lib%.so lib%.a"),
    (c"GNUMAKEFLAGS", c""),
];

/// Set up the `.SUFFIXES` special target and the `SUFFIXES` variable. With
/// `--no-builtin-rules` both are left empty.
///
/// # Safety
/// Must run single-threaded: it mutates the global file table, the global
/// variable set, and the `suffix_file` global.
pub unsafe fn set_default_suffixes(
    ctx: &crate::execctx::ExecContext,
    options: &crate::entry::Options,
) -> Result<(), crate::build_result::BuildError> {
    let suffix_file = enter_file(ctx, b".SUFFIXES");
    if let Some(node) = ctx.filenodes.get(suffix_file) {
        node.lock().expect("file node poisoned").builtin = true;
    }
    populate_suffixes(ctx, options, suffix_file)
}

/// Define the `SUFFIXES` variable for [`set_default_suffixes`]: empty under
/// `--no-builtin-rules`, else the built-in suffix list (which also enters and
/// marks each suffix file). Split out so the branch lives on its own.
///
/// # Safety
/// Must run single-threaded: mutates global file/variable state.
unsafe fn populate_suffixes(
    ctx: &crate::execctx::ExecContext,
    options: &crate::entry::Options,
    suffix_file: crate::file::FileId,
) -> Result<(), crate::build_result::BuildError> {
    let value = if options.no_builtin_rules.get() {
        c""
    } else {
        install_builtin_suffixes(ctx, suffix_file);
        DEFAULT_SUFFIXES
    };
    crate::variable::define_named(ctx, b"SUFFIXES\0", value.as_ptr(), o_default, 0)?;
    Ok(())
}

/// Enter each built-in suffix as a file, mark the entered files built-in, and
/// attach them as `.SUFFIXES`' deps. The caller defines the `SUFFIXES`
/// variable to match.
fn install_builtin_suffixes(ctx: &crate::execctx::ExecContext, suffix_file: crate::file::FileId) {
    let deps = enter_prereqs(ctx, builtin_suffix_deps(), None);
    deps.iter()
        .filter_map(|d| d.file)
        .filter_map(|fid| ctx.filenodes.get(fid))
        .for_each(|fnode| fnode.lock().expect("file node poisoned").builtin = true);
    if let Some(node) = ctx.filenodes.get(suffix_file) {
        node.lock().expect("file node poisoned").deps = deps;
    }
}

/// The built-in suffixes as unresolved prerequisite nodes, in list order.
///
/// The list is plain blank-separated words with no `.WAIT`, archive
/// members, `./` prefixes or glob metacharacters, so a whitespace split
/// yields exactly what `parse_file_seq` would.
fn builtin_suffix_deps() -> Vec<DepNode> {
    DEFAULT_SUFFIXES
        .to_bytes()
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty())
        .map(|word| dep_with_name(word.to_vec()))
        .collect()
}

/// Build a fresh [`DepNode`] carrying just a name (no resolved file yet) — the
/// pointer-free analogue of allocating a `Dep` and setting its `name`.
fn dep_with_name(name: Vec<u8>) -> DepNode {
    DepNode {
        name: String::from_utf8_lossy(&name).into_owned(),
        file: None,
        shuf: None,
        stem: None,
        flags: crate::dep::DepFlags::empty(),
        changed: false,
        ignore_mtime: false,
        static_pattern: false,
        needs_second_expansion: false,
        ignore_automatic_vars: false,
        is_explicit: false,
        wait_here: false,
    }
}

/// Enter the default suffix rules into the file table as targets with
/// recipes, unless `--no-builtin-rules` was given.
pub fn install_default_suffix_rules(
    ctx: &crate::execctx::ExecContext,
    options: &crate::entry::Options,
) {
    if options.no_builtin_rules.get() {
        return;
    }
    DEFAULT_SUFFIX_RULES
        .iter()
        .for_each(|&(target, recipe)| install_one_suffix_rule(ctx, target, recipe));
}

/// Install one built-in suffix rule's recipe onto its target file, unless the
/// makefile already gave the target a recipe. Split out of
/// [`install_default_suffix_rules`] so the per-rule branching lives on its own.
fn install_one_suffix_rule(ctx: &crate::execctx::ExecContext, target: &CStr, recipe: &CStr) {
    let f = enter_file(ctx, target.to_bytes());
    if let Some(node) = ctx.filenodes.get(f) {
        let mut guard = node.lock().expect("file node poisoned");
        // Don't clobber a recipe given in a makefile if there was one.
        if guard.recipe.is_none() {
            guard.recipe = Some(Recipe {
                defined_in: None,
                defined_lineno: 0,
                text: recipe.to_bytes().to_vec(),
                lines: Vec::new(),
                recipe_prefix: crate::rule::RECIPEPREFIX_DEFAULT,
                any_recurse: false,
            });
            guard.builtin = true;
        }
    }
}

/// Install the default pattern rules, unless `--no-builtin-rules` was given.
///
/// # Safety
/// Must run single-threaded: it mutates the global pattern-rule lists.
pub unsafe fn install_default_implicit_rules(
    ctx: &crate::execctx::ExecContext,
    options: &crate::entry::Options,
) -> Result<(), crate::build_result::BuildError> {
    if options.no_builtin_rules.get() {
        return Ok(());
    }
    install_rule_table(ctx, DEFAULT_PATTERN_RULES, false)?;
    install_rule_table(ctx, DEFAULT_TERMINAL_RULES, true)
}

/// Install every `(target, dep, commands)` triple in `table` as a pattern
/// rule. Split out of [`install_default_implicit_rules`] so the two tables
/// share one walk.
fn install_rule_table(
    ctx: &crate::execctx::ExecContext,
    table: &[(&::core::ffi::CStr, &::core::ffi::CStr, &::core::ffi::CStr)],
    terminal: bool,
) -> Result<(), crate::build_result::BuildError> {
    for &(target, dep, commands) in table {
        install_pattern_rule(
            ctx,
            target.to_bytes(),
            dep.to_bytes(),
            commands.to_bytes(),
            terminal,
        )?;
    }
    Ok(())
}

/// Define the default variables, unless `--no-builtin-variables` was given.
///
/// # Safety
/// Must run single-threaded: it mutates the global variable set.
pub unsafe fn define_default_variables(
    ctx: &crate::execctx::ExecContext,
    options: &crate::entry::Options,
) -> Result<(), crate::build_result::BuildError> {
    if options.no_builtin_variables.get() {
        return Ok(());
    }
    // `define_named` takes the NUL-terminated name, derives its length, and
    // targets the current variable set, so no length cast or raw set deref
    // is needed here.
    DEFAULT_VARIABLES.iter().try_for_each(|&(name, value)| {
        crate::variable::define_named(ctx, name.to_bytes_with_nul(), value.as_ptr(), o_default, 1)
            .map(|_| ())
    })
}

/// Undefine all the default variables (used by `-R`/`--no-builtin-variables`
/// after the environment has been processed).
///
/// # Safety
/// Must run single-threaded: it mutates the global variable set.
pub unsafe fn undefine_default_variables(
    ctx: &crate::execctx::ExecContext,
) -> Result<(), crate::build_result::BuildError> {
    // Same shape as `define_default_variables`: the table drives the whole
    // frame, so the rejection threads through without a branch here.
    DEFAULT_VARIABLES.iter().try_for_each(|&(name, _)| {
        undefine_variable_in_set(
            ctx,
            null(),
            name.as_ptr(),
            name.to_bytes().len() as size_t,
            o_default,
            ::core::ptr::null_mut(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::floc::Floc;
    use crate::read::{MAP_NUL, PARSEFS_NONE, parse_file_seq};
    use crate::variable::define_variable_in_set;
    use core::ffi::c_char;

    /// The pre-cleanup `install_builtin_suffixes`, kept verbatim as an oracle.
    unsafe fn install_builtin_suffixes_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        suffix_file: crate::file::FileId,
    ) -> Result<(), crate::build_result::BuildError> {
        let deps = enter_prereqs(ctx, builtin_suffix_deps(), None);
        deps.iter()
            .filter_map(|d| d.file)
            .filter_map(|fid| ctx.filenodes.get(fid))
            .for_each(|fnode| fnode.lock().expect("file node poisoned").builtin = true);
        if let Some(node) = ctx.filenodes.get(suffix_file) {
            node.lock().expect("file node poisoned").deps = deps;
        }

        define_variable_in_set(
            ctx,
            c"SUFFIXES".as_ptr(),
            8,
            DEFAULT_SUFFIXES.as_ptr(),
            o_default,
            0,
            (*ctx.variable_globals.current_variable_set_list.get()).set,
            null::<Floc>(),
        )?;
        Ok(())
    }

    /// `.SUFFIXES`' dep names, and each dep file's `builtin` mark.
    fn suffix_deps_state(
        ctx: &crate::execctx::ExecContext,
        suffix_file: crate::file::FileId,
    ) -> Vec<(String, Option<bool>)> {
        let deps = ctx
            .filenodes
            .get(suffix_file)
            .expect("node")
            .lock()
            .expect("lock")
            .deps
            .clone();
        deps.iter()
            .map(|d| {
                let builtin = d
                    .file
                    .and_then(|fid| ctx.filenodes.get(fid))
                    .map(|n| n.lock().expect("lock").builtin);
                (d.name.clone(), builtin)
            })
            .collect()
    }

    #[test]
    fn populate_suffixes_builtin_matches_oracle() {
        let options = crate::entry::Options::default();

        let ctx = crate::execctx::ExecContext::default();
        let suffix_file = enter_file(&ctx, b".SUFFIXES");
        // SAFETY: single-threaded test with a fresh, exclusively owned context.
        unsafe {
            crate::variable::init_hash_global_variable_set(&ctx);
            populate_suffixes(&ctx, &options, suffix_file).expect("populate");
        }

        let oracle_ctx = crate::execctx::ExecContext::default();
        let oracle_file = enter_file(&oracle_ctx, b".SUFFIXES");
        // SAFETY: as above.
        unsafe {
            crate::variable::init_hash_global_variable_set(&oracle_ctx);
            install_builtin_suffixes_unsafe_oracle(&oracle_ctx, oracle_file).expect("oracle");
        }

        let got = suffixes_var(&ctx);
        assert_eq!(got, suffixes_var(&oracle_ctx));
        assert_eq!(
            got,
            Some((
                DEFAULT_SUFFIXES.to_bytes().to_vec(),
                u32::from(o_default),
                false,
            ))
        );
        let deps = suffix_deps_state(&ctx, suffix_file);
        assert_eq!(deps, suffix_deps_state(&oracle_ctx, oracle_file));
        assert_eq!(deps.len(), 35);
        assert!(deps.iter().all(|(_, b)| *b == Some(true)));
    }

    /// The pre-cleanup prerequisite walk of `install_builtin_suffixes`, kept
    /// verbatim (bar the table's new `&CStr` type) as an oracle.
    unsafe fn builtin_suffix_deps_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
    ) -> Result<Vec<DepNode>, crate::build_result::BuildError> {
        let mut default_suffixes = DEFAULT_SUFFIXES.to_bytes_with_nul().to_vec();
        let mut p = default_suffixes.as_mut_ptr() as *mut c_char;
        let parsed = parse_file_seq(
            ctx,
            &mut p,
            MAP_NUL as size_t,
            MAP_NUL,
            null(),
            PARSEFS_NONE,
        )?;
        Ok(
            parsed
                .into_iter()
                .map(|pn| {
                    let mut d = dep_with_name(pn.name);
                    d.wait_here = pn.wait;
                    d
                })
                .collect(),
        )
    }

    fn summary(deps: &[DepNode]) -> Vec<(String, bool)> {
        deps.iter().map(|d| (d.name.clone(), d.wait_here)).collect()
    }

    #[test]
    fn builtin_suffix_deps_matches_parse_file_seq_oracle() {
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: single-threaded test with a fresh, exclusively owned context.
        let oracle = unsafe { builtin_suffix_deps_unsafe_oracle(&ctx) }.expect("oracle parse");
        let safe = builtin_suffix_deps();
        assert_eq!(summary(&safe), summary(&oracle));
        assert_eq!(safe.len(), 35);
        assert_eq!(safe.first().map(|d| d.name.as_str()), Some(".out"));
        assert_eq!(safe.last().map(|d| d.name.as_str()), Some(".el"));
    }

    /// The pre-cleanup `--no-builtin-rules` branch of `populate_suffixes`,
    /// kept verbatim as an oracle.
    unsafe fn populate_suffixes_no_builtin_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
    ) -> Result<(), crate::build_result::BuildError> {
        define_variable_in_set(
            ctx,
            c"SUFFIXES".as_ptr(),
            8,
            c"".as_ptr(),
            o_default,
            0,
            (*ctx.variable_globals.current_variable_set_list.get()).set,
            null::<Floc>(),
        )?;
        Ok(())
    }

    /// `(value, origin, recursive)` of `SUFFIXES` in `ctx`, if defined.
    fn suffixes_var(ctx: &crate::execctx::ExecContext) -> Option<(Vec<u8>, u32, bool)> {
        // SAFETY: single-threaded test; the lookup returns null or a live entry
        // whose `value` is a NUL-terminated string owned by the variable set.
        unsafe {
            let v = crate::variable::lookup_variable(ctx, c"SUFFIXES".as_ptr(), 8)
                .expect("lookup")
                .as_ref()?;
            Some((
                core::ffi::CStr::from_ptr(v.value).to_bytes().to_vec(),
                u32::from(v.origin()),
                v.recursive() != 0,
            ))
        }
    }

    #[test]
    fn populate_suffixes_no_builtin_matches_oracle() {
        let options = crate::entry::Options::default();
        options.no_builtin_rules.set(true);

        let ctx = crate::execctx::ExecContext::default();
        let suffix_file = enter_file(&ctx, b".SUFFIXES");
        // SAFETY: single-threaded test with a fresh, exclusively owned context.
        unsafe {
            crate::variable::init_hash_global_variable_set(&ctx);
            populate_suffixes(&ctx, &options, suffix_file).expect("populate");
        }

        let oracle_ctx = crate::execctx::ExecContext::default();
        // SAFETY: as above.
        unsafe {
            crate::variable::init_hash_global_variable_set(&oracle_ctx);
            populate_suffixes_no_builtin_unsafe_oracle(&oracle_ctx).expect("oracle");
        }

        let got = suffixes_var(&ctx);
        assert_eq!(got, suffixes_var(&oracle_ctx));
        assert_eq!(got, Some((Vec::new(), u32::from(o_default), false)));
    }

    /// The pre-cleanup body of `define_default_variables`, kept verbatim as an
    /// oracle.
    unsafe fn define_default_variables_unsafe_oracle(
        ctx: &crate::execctx::ExecContext,
        options: &crate::entry::Options,
    ) -> Result<(), crate::build_result::BuildError> {
        if options.no_builtin_variables.get() {
            return Ok(());
        }
        DEFAULT_VARIABLES.iter().try_for_each(|&(name, value)| {
            define_variable_in_set(
                ctx,
                name.as_ptr(),
                name.to_bytes().len() as size_t,
                value.as_ptr(),
                o_default,
                1,
                (*ctx.variable_globals.current_variable_set_list.get()).set,
                null::<Floc>(),
            ).map(|_| ())
        })
    }

    /// `(value, origin, recursive)` of every default variable in `ctx`.
    fn default_vars(ctx: &crate::execctx::ExecContext) -> Vec<Option<(Vec<u8>, u32, bool)>> {
        DEFAULT_VARIABLES
            .iter()
            .map(|&(name, _)| {
                // SAFETY: single-threaded test; the lookup returns null or a
                // live entry whose `value` is NUL-terminated and owned by the set.
                unsafe {
                    let v = crate::variable::lookup_variable(
                        ctx,
                        name.as_ptr(),
                        name.to_bytes().len() as size_t,
                    )
                    .expect("lookup")
                    .as_ref()?;
                    Some((
                        core::ffi::CStr::from_ptr(v.value).to_bytes().to_vec(),
                        u32::from(v.origin()),
                        v.recursive() != 0,
                    ))
                }
            })
            .collect()
    }

    fn run_define(no_builtin: bool, oracle: bool) -> Vec<Option<(Vec<u8>, u32, bool)>> {
        let options = crate::entry::Options::default();
        options.no_builtin_variables.set(no_builtin);
        let ctx = crate::execctx::ExecContext::default();
        // SAFETY: single-threaded test with a fresh, exclusively owned context.
        unsafe {
            crate::variable::init_hash_global_variable_set(&ctx);
            if oracle {
                define_default_variables_unsafe_oracle(&ctx, &options).expect("oracle");
            } else {
                define_default_variables(&ctx, &options).expect("define");
            }
        }
        default_vars(&ctx)
    }

    #[test]
    fn define_default_variables_matches_oracle() {
        let got = run_define(false, false);
        assert_eq!(got, run_define(false, true));
        let expected: Vec<_> = DEFAULT_VARIABLES
            .iter()
            .map(|&(_, value)| Some((value.to_bytes().to_vec(), u32::from(o_default), true)))
            .collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn define_default_variables_no_builtin_matches_oracle() {
        let got = run_define(true, false);
        assert_eq!(got, run_define(true, true));
        assert!(got.iter().all(Option::is_none));
    }

    /// `(recipe text, recipe prefix, builtin)` of the file named `name`, or
    /// `None` if no such file was entered. Uses `lookup_file`, since
    /// `enter_file` would clear the `builtin` mark being inspected.
    fn suffix_rule_state(
        ctx: &crate::execctx::ExecContext,
        name: &[u8],
    ) -> Option<(Option<(Vec<u8>, u8)>, bool)> {
        let node = ctx.filenodes.get(crate::file::lookup_file(ctx, name)?)?;
        let guard = node.lock().expect("file node poisoned");
        let recipe = guard
            .recipe
            .as_ref()
            .map(|r| (r.text.clone(), r.recipe_prefix));
        Some((recipe, guard.builtin))
    }

    #[test]
    fn install_default_suffix_rules_enters_every_rule() {
        let options = crate::entry::Options::default();
        let ctx = crate::execctx::ExecContext::default();
        // A makefile-supplied recipe must survive.
        let kept = enter_file(&ctx, b".c.o");
        let user_recipe = Recipe {
            defined_in: None,
            defined_lineno: 7,
            text: b"user".to_vec(),
            lines: Vec::new(),
            recipe_prefix: b'>',
            any_recurse: false,
        };
        ctx.filenodes
            .get(kept)
            .expect("node")
            .lock()
            .expect("lock")
            .recipe = Some(user_recipe);

        install_default_suffix_rules(&ctx, &options);

        for &(target, recipe) in DEFAULT_SUFFIX_RULES {
            let state = suffix_rule_state(&ctx, target.to_bytes());
            if target.to_bytes() == b".c.o" {
                assert_eq!(state, Some((Some((b"user".to_vec(), b'>')), false)));
            } else {
                assert_eq!(
                    state,
                    Some((Some((recipe.to_bytes().to_vec(), b'\t')), true))
                );
            }
        }
    }

    #[test]
    fn install_default_suffix_rules_no_builtin_is_noop() {
        let options = crate::entry::Options::default();
        options.no_builtin_rules.set(true);
        let ctx = crate::execctx::ExecContext::default();
        install_default_suffix_rules(&ctx, &options);
        for &(target, _) in DEFAULT_SUFFIX_RULES {
            assert_eq!(suffix_rule_state(&ctx, target.to_bytes()), None);
        }
    }
}
