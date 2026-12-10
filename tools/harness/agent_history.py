#!/usr/bin/env python3
"""The agent safety net in the window (docs/design/agent-safety-net.md), in a temporary library:
an agent's write (the CLI as Claude Code) brings up 「用 Git 记录这个文件夹的改动？」, 〔初始化〕 starts the
history; two agents write more; a page typed into while Claude Code changes the same paragraph
merges on save with a conflict bar; 设置 › 改动记录 lists the rounds, and 撤回这次改动 (shown on the row picked) on the newest takes Claude Code's sentence back out. The outside writes are made by
this script when the window reaches each shot. Needs a build with `--features devtools` and the
`qingyu` CLI beside it. Shots stay in the printed folder (`HISTORY_SHOTS` names it)."""
import os, subprocess, sys, tempfile, threading, time

repo = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
qingyu = os.path.join(repo, 'target', 'release', 'qingyu')
work = os.environ.get('HISTORY_SHOTS') or tempfile.mkdtemp(prefix='quiet-history-')
src = os.path.join(work, 'src', 'Notes')
os.makedirs(src, exist_ok=True)
lib = os.path.join(work, 'Notes')  # run.py's copy (FDL_LIB_NAME)

def cli(home, agent, *args):
    env = {k: v for k, v in os.environ.items() if not k.startswith(('CLAUDE', 'CODEX', 'CURSOR', 'GEMINI', 'QUIET_'))}
    env['QUIET_MD_HOME'] = home
    env.update({'claude': {'CLAUDECODE': '1'}, 'codex': {'CODEX_SANDBOX': 'seatbelt'}}[agent])
    r = subprocess.run([qingyu, *args], env=env, capture_output=True, text=True)
    print('$ qingyu', *args, '→', r.returncode, (r.stdout + r.stderr).strip()[:300])

# Claude Code writes in a folder nobody answered for: the app asks.
cli(src, 'claude', 'new', '周报', '--md', '本周完成了同步引擎的重写。\n\n下周计划：发布 0.3。')

script = os.path.join(work, 'script.txt')
open(script, 'w').write('''wait 4000
shot 1-ask
click 842 449
wait 3000
shot 2-started
wait 5000
row 周报
wait 1500
shot 3-page
click 520 190
key end
type 我补的一句。
shot 4-typed
wait 6000
shot 5-conflict
row Settings
wait 1000
row Changes
wait 2500
shot 6-changes
click 993 135
wait 800
shot 6b-picked
click 993 135
wait 3000
shot 7-undone
anchor settings-back
wait 1000
row 周报
wait 3000
shot 8-page-after-undo
''')

def outside():
    seen = set()
    while True:
        for name in ('2-started', '4-typed'):
            if name not in seen and os.path.exists(os.path.join(work, name + '.png')):
                seen.add(name)
                if name == '2-started':
                    cli(lib, 'claude', 'insert', '周报', '--end', '--md', '风险：迁移脚本要先在测试库跑一遍。')
                    cli(lib, 'codex', 'new', '会议纪要', '--md', '与设计组过了一遍改动记录的界面。')
                else:
                    cli(lib, 'claude', 'replace-text', '周报', '本周完成了同步引擎的重写。', '本周完成了同步引擎的重写，性能提升 3 倍。')
        if len(seen) == 2: return
        time.sleep(0.02)

threading.Thread(target=outside, daemon=True).start()
env = dict(os.environ, FDL_LIB_NAME='Notes')
code = subprocess.run([sys.executable, os.path.join(repo, 'tools', 'harness', 'run.py'), script, src, work], env=env).returncode
left = subprocess.run(['pgrep', '-f', os.path.join(repo, 'target', 'release', 'quiet_md')], capture_output=True, text=True).stdout.split()
print('shots in', work, '· exit', code, '· left running:', left or 'none')
sys.exit(code)
