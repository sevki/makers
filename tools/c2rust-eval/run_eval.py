#!/usr/bin/env python3
"""c2rust-cleanup runner: one `claude -p` agent per (case, rep) in a throwaway git worktree, graded by grade.py.
Usage: run_eval.py --variant baseline|vN [--reps 2] [--model claude-opus-5-5] [--timeout-s 1500] [--concurrency 3]
                   [--cases id,id] [--rules path] [--approve-harness] [--selftest]
Writes <flow>/<variant>/{results.jsonl,errors.jsonl,summary.json,traces/<id>_rep<k>.json,diffs/}. Resume is idempotent on (case, rep)."""
import threading, argparse, concurrent.futures as cf, hashlib, json, os, queue, random, shutil, subprocess, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import grade as G

HERE = os.path.dirname(os.path.abspath(__file__)); FLOW = HERE
REPO = subprocess.run(['git', 'rev-parse', '--show-toplevel'], cwd=HERE, capture_output=True, text=True).stdout.strip()
SCRATCH = os.environ.get('EVAL_SCRATCH', os.path.join(__import__('tempfile').gettempdir(), 'c2r-eval'))
STATE = os.path.join(FLOW, '_state.json')
# apfmt (https://github.com/spirali/apfmt) formats the agent's edits before grading; put `cargo-apfmt` on PATH or set EVAL_APFMT_BIN
APFMT_BIN = os.environ.get('EVAL_APFMT_BIN') or os.path.dirname(shutil.which('cargo-apfmt') or '')

def path_env():
    return (APFMT_BIN + ':' if APFMT_BIN else '') + os.environ['PATH']

def apfmt_all(wt, env):
    e = dict(os.environ); e.update(env)
    subprocess.run(['cargo', 'apfmt'], cwd=wt, env=e, capture_output=True, text=True, timeout=120)

ALLOWED = 'Read,Edit,Write,Glob,Grep,Bash(cargo check:*),Bash(cargo test:*),Bash(cargo clippy:*),Bash(git diff:*),Bash(git status:*)'
lock = threading.Lock()

def sha_harness():
    h = hashlib.sha256()
    for p in [os.path.join(HERE, 'run_eval.py'), os.path.join(HERE, 'grade.py'), os.path.join(REPO, 'Cargo.lock'),
              os.path.join(FLOW, 'cases.json')]:
        h.update(open(p, 'rb').read())
    return h.hexdigest()

def state():
    return json.load(open(STATE)) if os.path.exists(STATE) else {}

def sh(cmd, cwd=REPO, **kw):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, **kw)

def make_wt(case, tag):
    wt = os.path.join(SCRATCH, 'wt', tag)
    if os.path.exists(wt): sh(['git', 'worktree', 'remove', '--force', wt]); shutil.rmtree(wt, ignore_errors=True)
    r = sh(['git', 'worktree', 'add', '--detach', wt, case['base']])
    if r.returncode: raise RuntimeError('worktree: ' + r.stderr)
    return wt

def rm_wt(wt):
    sh(['git', 'worktree', 'remove', '--force', wt]); shutil.rmtree(wt, ignore_errors=True)

def target_dir(slot):
    t = os.path.join(SCRATCH, 'targets', f't{slot}')
    if not os.path.exists(t):
        os.makedirs(os.path.dirname(t), exist_ok=True)
        if os.path.isdir(os.path.join(REPO, 'target')): shutil.copytree(os.path.join(REPO, 'target'), t, symlinks=True)
    return t

base_lock = threading.Lock()
_base_clippy = {}
def base_clippy(case, env, slot):
    k = sh(['git', 'rev-parse', case['base']]).stdout.strip()
    cp = os.path.join(SCRATCH, 'lintprofile_' + k + '.json')
    with lock:
        if k in _base_clippy: return _base_clippy[k]
        if os.path.exists(cp): _base_clippy[k] = json.load(open(cp)); return _base_clippy[k]
    with base_lock:   # serialize: concurrent make_wt on the same tag deleted the tree under a running clippy
        with lock:
            if k in _base_clippy: return _base_clippy[k]
        wt = make_wt(case, f'clippybase_{k[:8]}')
        try: rc, per, other = G.lint_profile(wt, env); n = [per, other]
        finally: rm_wt(wt)
        if not per: raise RuntimeError('empty base lint profile (clippy rc=%s)' % rc)
        with lock:
            _base_clippy[k] = n; json.dump(n, open(cp, 'w'))
    return n

def task_prompt(case):
    if case['kind'] == 'allow_removal':
        return (f"In `{case['file']}`, the item `{case['fn']}` carries `#[allow({case['lint']})]`. Remove that allow by fixing its underlying cause, "
                "following the c2rust porting rules you were given. Do not add any other allow/expect attribute. "
                "Before finishing, run `cargo check --lib`, `cargo clippy --lib` and `cargo test --lib`. Do not commit. Formatting is handled for you with apfmt after you finish: do not format anything yourself.")
    return (f"In `{case['file']}`, clean up the function `{case['fn']}` following the c2rust porting rules you were given. "
            "Edit the code in place; change call sites or types only where the cleanup requires it. "
            "Before finishing, run `cargo check --lib` and `cargo test --lib`. Do not commit. Formatting is handled for you with apfmt after you finish: do not format anything yourself.")

def run_agent(case, wt, env, args, rules, timeout):
    cmd = ['claude', '-p', '--model', args.model, '--output-format', 'stream-json', '--verbose',
           '--append-system-prompt-file', rules, '--permission-mode', 'acceptEdits',
           '--allowedTools', ALLOWED, '--disallowedTools', 'WebFetch,WebSearch,Bash(cargo fmt:*),Bash(rustfmt:*)', '--no-session-persistence']
    e = dict(os.environ); e.update(env)
    t0 = time.time()
    try:
        p = subprocess.run(cmd, input=task_prompt(case), cwd=wt, env=e, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired as ex:
        return None, time.time() - t0, 'timeout', (ex.stdout or b'')[-500:] if isinstance(ex.stdout, (bytes, str)) else ''
    return p, time.time() - t0, None, ''

def parse_stream(out):
    turns = [{'role': 'user', 'content': 'TASK'}]; res = {}
    names = {}
    for l in out.split('\n'):
        if not l.startswith('{'): continue
        try: ev = json.loads(l)
        except Exception: continue
        t = ev.get('type')
        if t == 'assistant':
            for b in ev['message'].get('content', []):
                if b['type'] == 'text': turns.append({'role': 'assistant', 'content': b['text']})
                elif b['type'] == 'thinking': pass
                elif b['type'] == 'tool_use':
                    names[b['id']] = b['name']
                    turns.append({'role': 'tool_call', 'name': b['name'], 'content': json.dumps(b['input'], indent=2)})
        elif t == 'user':
            c = ev['message'].get('content')
            if isinstance(c, list):
                for b in c:
                    if b.get('type') == 'tool_result':
                        v = b.get('content'); v = v if isinstance(v, str) else json.dumps(v)
                        turns.append({'role': 'tool_result', 'content': v[:4000]})
        elif t == 'result': res = ev
    return turns, res

def one(case, rep, slot, args, rules, outdir, bc_cache):
    tag = f"{case['id']}_rep{rep}"
    tdir = target_dir(slot); env = {'CARGO_TARGET_DIR': tdir, 'PATH': path_env()}
    wt = make_wt(case, tag)
    try:
        bc = base_clippy(case, env, slot)
        turns = [{'role': 'user', 'content': task_prompt(case)}]
        if args.selftest_mode:
            p = None; dt = 0.0; err = None; res = {}
            args.selftest_mode(case, wt)
        else:
            attempt = 0
            while True:
                p, dt, err, _ = run_agent(case, wt, env, args, rules, args.timeout_s)
                if err or p.returncode == 0: break
                attempt += 1
                if attempt > 3: break
                time.sleep(min(60, 2 ** attempt + random.random() * 3))  # jittered backoff on transient failure
            if err: return ('err', {'prompt_id': case['id'], 'rep': rep, 'class': 'timeout', 'attempts': attempt + 1})
            turns, res = parse_stream(p.stdout)
            if p.returncode != 0 or not res or res.get('is_error'):
                return ('err', {'prompt_id': case['id'], 'rep': rep, 'class': 'harness_or_serving_error',
                                'stderr': p.stderr[-400:], 'result': str(res.get('result'))[:300], 'attempts': attempt + 1})
            served = list((res.get('modelUsage') or {}).keys())
            if served and not any(s.startswith(args.model) for s in served):
                return ('err', {'prompt_id': case['id'], 'rep': rep, 'class': 'served_model_mismatch', 'served': served})
        apfmt_all(wt, env)
        g, meta, patch = G.grade(wt, case['base'], case, env, bc)
        open(os.path.join(outdir, 'diffs', tag + '.patch'), 'w').write(patch)
        u = res.get('usage') or {}
        row = {'prompt_id': case['id'], 'rep': rep, 'prompt': task_prompt(case), 'tags': [case['tag'], case['kind']],
               'grade': g, 'meta': meta, 'model': (list((res.get('modelUsage') or {}).keys()) or [args.model])[0],
               'latency_s': round(dt, 1), 'tool_calls': sum(1 for t in turns if t['role'] == 'tool_call'),
               'usage': {k: u.get(k, 0) for k in ('input_tokens', 'output_tokens', 'cache_read_input_tokens', 'cache_creation_input_tokens')},
               'cli_cost_usd': res.get('total_cost_usd'), 'status': 'ok'}
        turns.append({'role': 'assistant', 'content': str(res.get('result', ''))})
        json.dump(turns, open(os.path.join(outdir, 'traces', tag + '.json'), 'w'), indent=1)
        return ('ok', row)
    finally:
        rm_wt(wt)

def main(argv=None, selftest_mode=None):
    ap = argparse.ArgumentParser()
    ap.add_argument('--variant', default='baseline'); ap.add_argument('--reps', type=int, default=2)
    ap.add_argument('--model', default='claude-opus-5-5'); ap.add_argument('--timeout-s', type=int, default=1500)
    ap.add_argument('--concurrency', type=int, default=3); ap.add_argument('--cases', default='')
    ap.add_argument('--rules', default=os.path.join(REPO, 'AGENTS.md')); ap.add_argument('--approve-harness', action='store_true'); ap.add_argument('--enforce-harness-gate', action='store_true', help='refuse to run when harness files changed since --approve-harness (off by default)')
    ap.add_argument('--dry-run', action='store_true')
    args = ap.parse_args(argv); args.selftest_mode = selftest_mode
    st = state()
    if args.approve_harness:
        st['harness_sha'] = sha_harness(); json.dump(st, open(STATE, 'w'), indent=1); print('harness approved'); return 0
    if args.enforce_harness_gate and not selftest_mode and st.get('harness_sha') != sha_harness():
        print('harness changed since last --approve-harness (run it yourself after reviewing the diff); exiting 2', file=sys.stderr); return 2
    cases = json.load(open(os.path.join(FLOW, 'cases.json')))
    if args.cases: cases = [c for c in cases if c['id'] in args.cases.split(',')]
    outdir = os.path.join(FLOW, args.variant)
    for d in ('traces', 'diffs'): os.makedirs(os.path.join(outdir, d), exist_ok=True)
    if os.path.realpath(args.rules) != os.path.realpath(os.path.join(outdir, 'rules.md')): shutil.copy(args.rules, os.path.join(outdir, 'rules.md'))
    rp, ep = os.path.join(outdir, 'results.jsonl'), os.path.join(outdir, 'errors.jsonl')
    done = set()
    if os.path.exists(rp):
        for l in open(rp): r = json.loads(l); done.add((r['prompt_id'], r['rep']))
    todo = [(c, r) for c in cases for r in range(args.reps) if (c['id'], r) not in done]
    print(f"plan: {len(cases)} cases x {args.reps} reps = {len(cases)*args.reps}; todo {len(todo)}; model {args.model}; concurrency {args.concurrency}", flush=True)
    if args.dry_run: return 0
    slots = queue.Queue()
    for i in range(args.concurrency): slots.put(i)
    t0 = time.time(); finished = [0]
    def job(cr):
        c, r = cr; s = slots.get()
        try: kind, row = one(c, r, s, args, args.rules, outdir, None)
        except Exception as ex: kind, row = 'err', {'prompt_id': c['id'], 'rep': r, 'class': 'harness_or_serving_error', 'exception': repr(ex)[:400]}
        finally: slots.put(s)
        with lock:
            open(rp if kind == 'ok' else ep, 'a').write(json.dumps(row) + '\n')
            finished[0] += 1
            line = f"{finished[0]}/{len(todo)} done ~{int((time.time()-t0)/finished[0]*(len(todo)-finished[0]))}s left"
            open(os.path.join(outdir, 'progress.txt'), 'w').write(line); print(line, flush=True)
    with cf.ThreadPoolExecutor(args.concurrency) as ex: list(ex.map(job, todo))
    rows = [json.loads(l) for l in open(rp)] if os.path.exists(rp) else []
    json.dump({'description': 'baseline: AGENTS.md as shipped' if args.variant == 'baseline' else '', 'target': 'system_prompt',
               'n_rows': len(rows), 'pass_mean': sum(r['grade']['pass'] for r in rows) / max(1, len(rows))},
              open(os.path.join(outdir, 'summary.json'), 'w'), indent=1)
    return 0

if __name__ == '__main__':
    sys.exit(main())
