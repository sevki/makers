#!/usr/bin/env python3
"""Re-grade a finished variant from its saved patches (no model calls). Used after a grader/profile bug."""
import sys, os, json, shutil, subprocess, queue, threading
sys.path.insert(0, os.path.dirname(__file__))
import run_eval as R, grade as G
variant = sys.argv[1]; vdir = os.path.join(os.path.dirname(os.path.abspath(__file__)), variant)
cases = {c['id']: c for c in json.load(open(os.path.join(vdir, '..', 'cases.json')))}
rows = [json.loads(l) for l in open(os.path.join(vdir, 'results.jsonl'))]
if not os.path.exists(os.path.join(vdir, 'results.orig.jsonl')): shutil.copy(os.path.join(vdir, 'results.jsonl'), os.path.join(vdir, 'results.orig.jsonl'))
q = queue.Queue(); [q.put(r) for r in rows]; out = []; lk = threading.Lock()
def worker(slot):
    env = {'CARGO_TARGET_DIR': R.target_dir(slot), 'PATH': R.path_env()}
    while True:
        try: r = q.get_nowait()
        except queue.Empty: return
        c = cases[r['prompt_id']]; tag = f"rg_{r['prompt_id']}_{r['rep']}"
        wt = R.make_wt(c, tag)
        try:
            bc = R.base_clippy(c, env, slot)
            pf = os.path.join(vdir, 'diffs', f"{r['prompt_id']}_rep{r['rep']}.patch")
            if os.path.getsize(pf):
                a = subprocess.run(['git', 'apply', '--whitespace=nowarn', pf], cwd=wt, capture_output=True, text=True)
                if a.returncode: raise RuntimeError('apply: ' + a.stderr[:200])
            g, meta, patch = G.grade(wt, c['base'], c, env, bc)
            r['grade'], r['meta'] = g, meta
        except Exception as e: r['grade'] = {'pass': 0, 'regrade_error': str(e)[:200]}
        finally: R.rm_wt(wt)
        with lk: out.append(r); print(len(out), '/', len(rows), r['prompt_id'], r['grade'].get('pass'), flush=True)
ts = [threading.Thread(target=worker, args=(i,)) for i in range(3)]; [t.start() for t in ts]; [t.join() for t in ts]
with open(os.path.join(vdir, 'results.jsonl'), 'w') as f:
    for r in out: f.write(json.dumps(r) + '\n')
