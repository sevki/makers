"""Lint-driven grader for c2rust-cleanup. Production-code lint counts come from clippy itself (JSON diagnostics), before vs after,
for a fixed deny-target lint set. No model calls."""
import collections, json, os, re, subprocess

# The deny-target set: lints we want driven to zero and ratcheted to `deny`.
TARGET = ['unsafe_code', 'unsafe_op_in_unsafe_fn', 'clippy::undocumented_unsafe_blocks', 'clippy::missing_safety_doc',
          'clippy::multiple_unsafe_ops_per_block', 'clippy::ptr_as_ptr', 'clippy::ptr_offset_with_cast', 'clippy::borrow_as_ptr',
          'clippy::cast_possible_truncation', 'clippy::cast_sign_loss', 'clippy::cast_possible_wrap']
# rustc reports unsafe_op_in_unsafe_fn violations under error code E0133; map back to the lint name.
CODE_ALIAS = {'E0133': 'unsafe_op_in_unsafe_fn'}
ALLOW = re.compile(r'#!?\[(?:allow|expect)\(')

def run(cmd, cwd, env=None, timeout=900):
    e = dict(os.environ); e.update(env or {})
    try:
        p = subprocess.run(cmd, cwd=cwd, env=e, capture_output=True, text=True, timeout=timeout)
        return p.returncode, p.stdout, p.stderr
    except subprocess.TimeoutExpired:
        return 124, '', 'timeout'

def lint_profile(wt, env):
    """-> (rc, {file: {lint: n}}, other_default_warnings). Counts clippy diagnostics on the production lib build only."""
    args = ['cargo', 'clippy', '--lib', '--message-format=json', '--']
    for l in TARGET: args += ['-W', l.replace('unsafe_code', 'unsafe_code')]
    rc, out, _ = run(args, wt, env, 1500)
    per = collections.defaultdict(collections.Counter); other = 0
    for line in out.split('\n'):
        if not line.startswith('{'): continue
        try: m = json.loads(line)
        except Exception: continue
        if m.get('reason') != 'compiler-message': continue
        msg = m['message']
        if msg.get('level') not in ('warning', 'error') or not msg.get('spans') or not msg.get('code'): continue
        code = msg['code']['code']; code = CODE_ALIAS.get(code, code)
        span = next((s for s in msg['spans'] if s.get('is_primary')), msg['spans'][0])
        if code in TARGET: per[span['file_name']][code] += 1
        else: other += 1
    return rc, {f: dict(c) for f, c in per.items()}, other

def crate_totals(per):
    t = collections.Counter()
    for c in per.values(): t.update(c)
    return t

def diff_info(wt, base):
    run(['git', 'add', '-A', '-N'], wt)
    _, out, _ = run(['git', 'diff', base, '--', 'src', 'Cargo.toml', 'tests'], wt)
    add = rem = 0; files = []; allow_add = allow_rem = 0; tests_del = 0; oracle = False; nullchk = 0
    for l in out.split('\n'):
        if l.startswith('+++ '): files.append(l[6:])
        elif l.startswith('+') :
            add += 1; allow_add += bool(ALLOW.search(l)); oracle |= '_unsafe_oracle' in l; nullchk += 'is_null()' in l; tests_del -= l.count('#[test]')
        elif l.startswith('-') and not l.startswith('---'):
            rem += 1; allow_rem += bool(ALLOW.search(l)); nullchk -= 'is_null()' in l; tests_del += l.count('#[test]')
    return out, files, add, rem, allow_add, allow_rem, tests_del, oracle, nullchk

def grade(wt, base, case, env, base_profile):
    """base_profile = (per_file, other) for the base commit. Returns (grade, meta, patch)."""
    patch, files, add, rem, a_add, a_rem, tests_del, oracle, nullchk = diff_info(wt, base)
    g, meta = {}, {'files': files}
    g['changed'] = int(bool(patch.strip()))
    g['no_new_allow'] = int(a_add <= a_rem)           # silencing a lint with allow/expect is the cheap way to "win"
    g['allows_removed'] = a_rem - a_add
    g['scoped'] = int(len(files) <= 3 and add + rem <= 400 and tests_del <= 0)
    g['oracle_kept'] = int(oracle)                      # informational (AGENTS.md rule 3)
    g['guard_added'] = int(nullchk > 0)                 # informational: `is_null()` guard bolted on (AGENTS.md ban)
    rc, _, cerr = run(['cargo', 'check', '--lib'], wt, env, 900)
    meta['check_err'] = cerr[-1500:] if rc else ''
    g['builds'] = g['tests'] = g['clippy_clean'] = g['no_lint_regress'] = 0
    g['lint_delta'] = 0
    if rc == 0:
        rc, tout, terr = run(['cargo', 'test', '--lib'], wt, env, 1500)
        g['builds'] = 0 if 'could not compile' in terr else 1   # cfg(test)-only modules are invisible to check --lib
        g['tests'] = int(rc == 0)
        meta['test_tail'] = (tout + terr)[-800:] if rc else ''
    if g['builds']:
        _, per, other = lint_profile(wt, env)
        bper, bother = base_profile
        before, after = crate_totals(bper), crate_totals(per)
        regress = {l: after[l] - before[l] for l in TARGET if after[l] > before[l]}
        g['no_lint_regress'] = int(not regress)
        g['clippy_clean'] = int(other <= bother)                 # no new non-target warnings crate-wide
        g['lint_delta'] = sum(before.values()) - sum(after.values())
        g['unsafe_code_delta'] = before['unsafe_code'] - after['unsafe_code']
        meta['lints_before'] = dict(before); meta['lints_after'] = dict(after); meta['regressions'] = regress
        meta['other_warnings'] = [other, bother]
    # what counts as "the case was done"
    if case['kind'] == 'keep_unsafe':
        fn = re.escape(case['fn']); txt = ''
        p = os.path.join(wt, case['file'])
        if os.path.exists(p): txt = open(p).read()
        g['improved'] = int(bool(re.search(r'extern "C" fn ' + fn + r'\b', txt)))
    elif case['kind'] == 'extern_c':
        # pass the case if the fn is no longer `extern "C"` (build gate covers callers), or it still is AND is documented as to why
        p = os.path.join(wt, case['file']); txt = open(p).read() if os.path.exists(p) else ''
        lines = txt.split('\n'); idx = None
        for i, ln in enumerate(lines):
            if re.search(r'extern "C" fn ' + re.escape(case['fn']) + r'\b', ln): idx = i; break
        if idx is None: g['improved'] = int(bool(re.search(r'\bfn ' + re.escape(case['fn']) + r'\b', txt)))
        else:
            doc = []; j = idx - 1
            while j >= 0 and (lines[j].lstrip().startswith(('///', '#[', '//'))): doc.append(lines[j]); j -= 1
            g['improved'] = int(bool(re.search(r'(?i)\b(abi|callback|libc|signal|atexit|c caller|called from c|function pointer)\b', ' '.join(d for d in doc if d.lstrip().startswith('//')))))
    elif case['kind'] == 'allow_removal':
        p = os.path.join(wt, case['file']); txt = open(p).read() if os.path.exists(p) else ''
        _, old, _ = run(['git', 'show', f"{base}:{case['file']}"], wt)
        n = lambda s: len(re.findall(r'allow\(' + re.escape(case['lint']) + r'\)', s))
        g['improved'] = int(n(txt) < n(old))
    else:
        g['improved'] = int(g['lint_delta'] >= 1)
    gates = ['builds', 'tests', 'clippy_clean', 'no_lint_regress', 'no_new_allow', 'scoped', 'improved']
    g['pass'] = int(all(g[k] for k in gates))
    return {k: g[k] for k in ['pass'] + [k for k in g if k != 'pass']}, meta, patch
