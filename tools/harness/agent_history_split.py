#!/usr/bin/env python3
"""A save's merge with a change made outside, the page open in two panes (docs/design/agent-safety-net.md,
docs/design/tabs-and-splits.md), in a temporary library: 周报 open left and right, a sentence typed in
the left pane while Claude Code rewrites the same paragraph; the save merges, both panes take the
merge and show the conflict bar; 保留我的 in the left pane settles it and the bar leaves both.
The folder answered 不用 beforehand, so no question comes up. Needs a build with
`--features devtools` and the `qingyu` CLI beside it. Shots stay in the printed folder
(`HISTORY_SHOTS` names it); `KEEP_AT` overrides where 保留我的 is clicked."""
import json, os, subprocess, sys, tempfile, threading, time

repo = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
qingyu = os.path.join(repo, 'target', 'release', 'qingyu')
work = os.environ.get('HISTORY_SHOTS') or tempfile.mkdtemp(prefix='quiet-history-split-')
src = os.path.join(work, 'src', 'Notes')
os.makedirs(src, exist_ok=True)
lib = os.path.join(work, 'Notes')  # run.py's copy (FDL_LIB_NAME)

def cli(home, agent, *args):
    env = {k: v for k, v in os.environ.items() if not k.startswith(('CLAUDE', 'CODEX', 'CURSOR', 'GEMINI', 'QUIET_'))}
    env['QUIET_MD_HOME'] = home
    env.update({'claude': {'CLAUDECODE': '1'}, 'none': {}}[agent])
    r = subprocess.run([qingyu, *args], env=env, capture_output=True, text=True)
    print('$ qingyu', *args, '→', r.returncode, (r.stdout + r.stderr).strip()[:300])

cli(src, 'claude', 'new', '周报', '--md', '本周完成了同步引擎的重写。\n\n下周计划：发布 0.3。')
# 不用 for this folder: the question stays away, the merge is what is looked at
choices = next((os.path.join(d, f) for d, _, fs in os.walk(src) for f in fs if f == 'git-history.json'), None)
if choices:
    c = json.load(open(choices))
    for lid in list(c.get('asks', {})): c.setdefault('folders', {})[lid] = False
    c['asks'] = {}
    json.dump(c, open(choices, 'w'))
else:
    print('no git-history.json: the question may come up')

keep = os.environ.get('KEEP_AT', '404 291')
script = os.path.join(work, 'script.txt')
open(script, 'w').write(f'''resize 1400 850
wait 2500
move 1350 820
row 周报
wait 1200
rrow 周报
wait 500
row Open to the Side
wait 1500
shot 1-split
click 420 200
key end
type 我补的一句。
shot 2-typed
wait 7000
shot 3-both-bars
click {keep}
wait 3000
shot 4-settled
quit
''')

def outside():
    while not os.path.exists(os.path.join(work, '2-typed.png')): time.sleep(0.02)
    cli(lib, 'claude', 'replace-text', '周报', '本周完成了同步引擎的重写。', '本周完成了同步引擎的重写，性能提升 3 倍。')

threading.Thread(target=outside, daemon=True).start()
env = dict(os.environ, FDL_LIB_NAME='Notes', FDL_NOBLINK='1')
code = subprocess.run([sys.executable, os.path.join(repo, 'tools', 'harness', 'run.py'), script, src, work], env=env).returncode
left = subprocess.run(['pgrep', '-f', os.path.join(repo, 'target', 'release', 'quiet_md')], capture_output=True, text=True).stdout.split()
print('shots in', work, '· exit', code, '· left running:', left or 'none')
sys.exit(code)
