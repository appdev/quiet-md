# Installing QingYu for an AI agent

These instructions are for an AI coding agent (Claude Code, Codex or another)
that a user asked to "install the QingYu skill and CLI". Follow the steps in
order and use the section for the agent you are. Ask the user before changing
their shell profile.

QingYu is a local-first notes app. Its documents are files on the user's
computer, and the `qingyu` command reads and writes them. The `quiet-md` skill
teaches you to use that command. Install both: the skill does nothing without
the command.

## 1. Find or install the `qingyu` command

Check first:

```sh
qingyu --version
```

If it prints `qingyu <version>`, go to step 2. Otherwise the command ships
inside the QingYu app:

- **macOS:** the app is at `/Applications/Quiet.app` (Finder shows it as
  QingYu, 轻羽 or 輕羽 by language; the bundle keeps the old name so updates
  find it). If it was installed with Homebrew (`brew install --cask quiet-md`),
  `qingyu` is already on `PATH`. Otherwise ask the user to open
  QingYu and click **Settings › Agent › Install Command**
  (设置 › Agent › 安装命令行工具; called Agent Connector / 连接 Agent in 0.2.0), or link it yourself (no administrator password needed):

  ```sh
  mkdir -p ~/.local/bin
  ln -sf /Applications/Quiet.app/Contents/MacOS/qingyu ~/.local/bin/qingyu
  ```

  If `~/.local/bin` is not on `PATH`, ask the user before adding
  `export PATH="$HOME/.local/bin:$PATH"` to `~/.zprofile` (or their shell's
  profile), and use `~/.local/bin/qingyu` in the meantime.
- **Windows:** the installer puts `qingyu` on the user's `PATH`; open a new
  terminal. On a fresh install it is at `%LOCALAPPDATA%\Programs\Quiet\qingyu.exe`.
- **Linux:** in the `.tar.gz` package, `qingyu` is in the `bin/` folder,
  beside `quiet_md`: link it into a folder on `PATH`, e.g.
  `ln -sf <package>/bin/qingyu ~/.local/bin/qingyu`. The AppImage runs it when
  called through a link named `qingyu`:
  `ln -sf /path/to/quiet-md-*.AppImage ~/.local/bin/qingyu`.

If QingYu is not installed, its app has no `qingyu` inside, or `qingyu
--version` is below 0.2.0 (versions without 连接 Agent / Agent Connector in
Settings, which also lack commands the skill uses), tell the user to update to
the latest QingYu from https://qynotes.com and open it once, then continue.

## 2. Install the skill

The skill lives in this repository at `skills/quiet-md/`. Install it with the
[skills](https://github.com/vercel-labs/skills) CLI (needs Node.js 22.20 or
later). The flags below install for the user (`-g`) without questions (`-y`);
without `-y` it stops to ask, and without `-g` it installs into the current
folder only. Cloning the repository takes up to a minute or two.

### Claude Code

```sh
npx skills add s1dashu/quiet-md -g -a claude-code -y
```

This puts the skill in `~/.claude/skills/quiet-md/`.

### Codex

```sh
npx skills add s1dashu/quiet-md -g -a codex -y
```

This puts the skill in `~/.agents/skills/quiet-md/`. (Codex's own skill
installer, putting it in `~/.codex/skills/quiet-md/`, works too, but
`npx skills update` then leaves it out.)

### Other agents

```sh
npx skills add s1dashu/quiet-md -g -y
```

Add `-a <agent>` for your agent if the skills CLI knows it
(`npx skills add --help` lists them). Without Node.js, copy the folder
`skills/quiet-md/` from this repository into your agent's skills folder.

## 3. Check

```sh
qingyu --version
qingyu ls
```

`qingyu ls` lists the folders QingYu has open. If it says there are none,
the user can name the folder their notes are in and `qingyu folders add PATH`
puts it in QingYu's sidebar. Then tell the user it is installed, and that a
new session picks up the skill.
