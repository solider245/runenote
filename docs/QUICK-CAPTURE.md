# 快捷记录（capture）与冲突清单（conflicts）

`capture` 和 `conflicts` 都是 headless 命令：不开窗口、不抢 RuneNote 的单实例锁，
桌面应用正在运行时也可以照常使用。

## capture

```text
runenote capture [--vault <dir>] [--file <rel>] [--json] [--clipboard] [text...]
```

内容优先级：**显式 text 参数 > `--clipboard` > stdin**。

```bash
# 直接写一行（追加到 Inbox/YYYY-MM-DD.md）
runenote capture --vault ~/Vault "下午三点和小林对齐同步方案"

# 读当前纯文本剪贴板
runenote capture --vault ~/Vault --clipboard

# 管道 / 重定向
cat /tmp/note.txt | runenote capture --vault ~/Vault
echo "来自脚本" | runenote capture --vault ~/Vault --file projects/inbox.md

# 机器可读输出
runenote capture --vault ~/Vault --json --clipboard
```

`--clipboard` 默认使用的平台工具：

| 平台 | 命令 |
|---|---|
| macOS | `pbpaste` |
| Linux (Wayland) | `wl-paste --no-newline`（需要 wl-clipboard） |
| Linux (X11) | `xclip -selection clipboard -o` 或 `xsel --clipboard --output` |
| Windows | `powershell -NoProfile ... Get-Clipboard -Raw`（UTF-8 输出） |

Linux 上按 `WAYLAND_DISPLAY` / 命令是否存在选择；都没有时会提示安装
`wl-clipboard`、`xclip` 或 `xsel`。

环境变量：

- `RUNENOTE_CLIPBOARD_CMD`：非空时执行这条 shell 命令，用它的 stdout 作为剪贴板文本
  （用于测试、SSH/容器/WSL 等没有系统剪贴板的场景，例如
  `RUNENOTE_CLIPBOARD_CMD='cat /tmp/clip.txt'`）。
- `RUNENOTE_CLIPBOARD_TIMEOUT_MS`：读取超时，默认 `5000` 毫秒。

读到的文本会去掉首尾空白；多行文本的后续行在笔记里缩进两个空格，保持同一个列表项。
空剪贴板、命令失败或超时都会给出明确错误并以非 0 退出。

## 三端快捷入口

### Linux

命令（可绑到桌面环境的自定义快捷键）：

```bash
runenote capture --vault "$HOME/Vault" --clipboard
```

桌面快捷方式 `~/.local/share/applications/runenote-capture.desktop`：

```ini
[Desktop Entry]
Type=Application
Name=RuneNote 快捷记录
Comment=把剪贴板文本记到 Inbox
Exec=sh -c 'runenote capture --vault "$HOME/Vault" --clipboard'
Terminal=false
Categories=Utility;
```

在 GNOME/KDE 的「键盘 → 自定义快捷键」里把上面的 `Exec` 命令绑一个组合键即可。
需要先安装 `wl-clipboard`（Wayland）或 `xclip`/`xsel`（X11）。

### macOS

别名（`~/.zshrc`）：

```bash
alias rnc='runenote capture --vault "$HOME/Vault" --clipboard'
```

「快捷指令」（Shortcuts.app）：

1. 新建快捷指令，添加「运行 Shell 脚本」动作：
   `runenote capture --vault "$HOME/Vault" --clipboard`；
2. 在快捷指令信息面板里指定一个快捷键，或放到菜单栏/Dock。

也可以用 Raycast / Alfred 把同一命令做成 hotkey。macOS 自带 `pbpaste`，无需额外安装。

### Windows

PowerShell（剪贴板由 `Get-Clipboard -Raw` 读取，输出按 UTF-8 解码）：

```powershell
runenote capture --vault "$env:USERPROFILE\Vault" --clipboard
```

快捷方式（`.lnk`）：

- 目标：
  `powershell.exe -NoProfile -WindowStyle Hidden -Command "runenote capture --vault '%USERPROFILE%\Vault' --clipboard"`
- 在快捷方式属性里可以设置「快捷键」，再把快捷方式放到开始菜单或桌面。

计划任务（例如每 5 分钟记录一次剪贴板，或在脚本里手动触发）：

```bat
schtasks /Create /TN "RuneNote Capture" /SC MINUTE /MO 5 /TR "powershell.exe -NoProfile -Command \"runenote capture --vault '%USERPROFILE%\Vault' --clipboard\"" /F
schtasks /Run /TN "RuneNote Capture"
```

计划任务本身没有全局热键；想要「按一下就记录」，用快捷方式属性里的快捷键，
或 PowerToys Keyboard Manager / AutoHotkey 触发上面的命令。

## conflicts

```text
runenote conflicts [--vault <dir>] [--json]
```

只读列出 vault 里的本地同步冲突副本（`sync` 写入的
`dir/stem.conflict-YYYYMMDD-HHMMSS.ext`，包括 `.md` 笔记和附件冲突）：

```bash
runenote conflicts --vault ~/Vault
runenote conflicts --vault ~/Vault --json
```

- 递归扫描，但跳过隐藏目录（`.git`、`.runenote`、`.trash` 等）和构建目录，规则与
  `vault::scan` 一致；不跟随符号链接。
- 人类可读输出是表格；`--json` 输出：

  ```json
  {
    "ok": true,
    "count": 1,
    "conflicts": [
      {
        "path": "notes/a.conflict-20261218-101500.md",
        "size": 123,
        "modified": 1766043300,
        "base": "a.md"
      }
    ]
  }
  ```

  `modified` 是 Unix 秒；`base` 是冲突前的原文件名。
- 没有冲突时输出空列表并以 0 退出；vault 不存在时以非 0 退出（`--json` 时为
  `{"ok":false,"error":"..."}`）。
- **不会删除或修改任何文件**，需要人工决定保留哪一份后再处理冲突副本。

## 限制

- 只处理纯文本：图片、HTML、富文本剪贴板不会被转换。
- 剪贴板命令必须把文本写到 stdout（UTF-8 最稳）；stderr 只用于错误信息。
- `RUNENOTE_CLIPBOARD_CMD` 会交给 shell 执行，只应填自己信任的命令。
- Linux/服务器/容器没有剪贴板工具时，请用 `RUNENOTE_CLIPBOARD_CMD` 或直接走 stdin。
- `capture` 追加到目标 Markdown 文件，不做合并/去重；`conflicts` 只列出冲突副本，
  不解决冲突，也不会同步或上传它们。
