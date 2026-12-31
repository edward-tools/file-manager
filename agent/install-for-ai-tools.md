# Connect File Manager FM to AI tools

Once connected, an AI tool can work with local files: see the folder you have open and the files you selected, find file names in folders you allow, make File Manager show a location, view archive contents, extract, compress, mount and eject ISOs, compute SHA-256, compare two files or folders, find duplicates, convert, resize and rotate images, convert text encodings, split and join, view Git status and check who's using a file; renaming, moving and recycling local files can only be *proposed*, and downloading a URL only *requested*; undoing what AI did and carrying out a whole plan work the same way: it happens when you press OK in File Manager (both off by default). It can't run programs. On remote servers (your SFTP and FTP connections) it can add connections, list folders, download into allowed folders and upload (when a server doesn't allow renaming or deleting, it can be set to upload straight to the final name); for rename, delete, move or overwrite, File Manager shows a window asking you every time and acts only when you press "Rename", "Delete permanently", "Move" or "Overwrite". What it does appears on File Manager's work bar (marked "AI request") and you can cancel it. When a password or a new host confirmation is needed, File Manager asks you; the password isn't given to the AI.

Note: file names (and differences in contents when comparing files), and remote connection settings (name, type, host, port, account name, sign-in method, start folder, whether connected; no passwords or keys) are sent to the AI tool, which usually sends them on to the model service behind it. Allow only folders it may see.

## Turn it on in File Manager first

1. Go to the folder to allow (This PC isn't a folder and can't be added).
2. Select the "AI access" button on the toolbar.
3. Set "Let AI connect" to "On".
4. Select "Add current folder"; it's added once the folder shows in the list. With an empty list the AI sees no local files; remote connections still work. To turn it off completely, choose "Off".

File Manager must be open while using AI tools.

Once on, you can also switch these six groups separately (the first four on by default, the last two off):

| Switch in the window | Tools |
|---|---|
| View local files | `state`, `list`, `search`, `open`, `archive_list`, `hash`, `compare`, `duplicates`, `git_status`, `who_locks`, `space`, `overview`, `undo_list` |
| Create local files | `extract`, `compress`, `image`, `encode`, `split`, `join`, `mount`, `unmount` |
| Download from remote | `remote_list`, `remote_download`, `remote_sites` |
| Upload and change remote | `remote_upload`, `remote_rename`, `remote_delete`, `remote_move`, `remote_add`, `remote_sites` |
| Propose renames, moves, deletions | `propose_rename`, `propose_move`, `propose_trash`, `undo`, `propose_plan` |
| Ask to download from URLs | `download_url` |

`remote_sites` works when either remote switch is on. `job` follows the tool that started the job; when that group is turned off, unfinished jobs stop and give no result.

Each remote connection's edit window also has "AI can use it" and "AI can only use this folder" (empty means no limit).

## Two ways to connect

- **MCP**: recommended. The AI sees all the tools directly.
- **Skill file** (`SKILL.md`): tells the AI when to use it, and runs the command line when MCP isn't connected. It can be installed together with MCP.

One copy of the skill file in two places is enough: `%USERPROFILE%\.claude\skills\` (Claude Code) and `%USERPROFILE%\.agents\skills\` (Codex, Antigravity). You edit the settings files below yourself; neither File Manager nor `fm-ai` changes them for you.

The install location is `%LOCALAPPDATA%\Programs\FileManagerFm\`, and the included documents are in `agent\` under it (English ones in `agent\en\`). Run the commands below in PowerShell; it replaces `$env:LOCALAPPDATA` with the full path first, so the tool saves the full path. For the portable version, use the `fm-ai.exe` in the folder you extracted (`agent\` is in that folder too). `--lang en` makes `fm-ai` answer in English whatever File Manager's language is; messages that come from File Manager itself follow File Manager's language.

If you edit settings files yourself, **don't write `%LOCALAPPDATA%` or `$env:`**; put the full path. Find it with:

```powershell
(Get-Item "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe").FullName
```

(Claude Code's `.mcp.json` supports `${LOCALAPPDATA}`; the official documentation of Codex and Antigravity doesn't say it's expanded, so always use the full path.)

## Claude Code

Connect (works in any folder):

```powershell
claude mcp add --scope user fm -- "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" mcp --lang en
```

Remove: `claude mcp remove fm --scope user`

Put the skill file at `%USERPROFILE%\.claude\skills\file-manager-fm\SKILL.md`:

```powershell
New-Item -ItemType Directory -Force "$env:USERPROFILE\.claude\skills\file-manager-fm"
Copy-Item "$env:LOCALAPPDATA\Programs\FileManagerFm\agent\en\SKILL.md" "$env:USERPROFILE\.claude\skills\file-manager-fm\"
```

To remove it, delete the `file-manager-fm` folder.

## Codex

Connect:

```powershell
codex mcp add fm -- "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" mcp --lang en
```

Remove: `codex mcp remove fm`

To set it up by hand, add this to `%USERPROFILE%\.codex\config.toml` (use single quotes for the path so backslashes don't need rewriting):

```toml
[mcp_servers.fm]
command = 'full path\fm-ai.exe'
args = ["mcp", "--lang", "en"]
```

Put the skill file at `%USERPROFILE%\.agents\skills\file-manager-fm\SKILL.md`:

```powershell
New-Item -ItemType Directory -Force "$env:USERPROFILE\.agents\skills\file-manager-fm"
Copy-Item "$env:LOCALAPPDATA\Programs\FileManagerFm\agent\en\SKILL.md" "$env:USERPROFILE\.agents\skills\file-manager-fm\"
```

From Codex CLI 0.176.0, the skill list gives the model only names, not descriptions, by default. To have it used automatically by its description, add this to `%USERPROFILE%\.codex\config.toml` and restart Codex (if `[features]` already exists, add only the one line):

```toml
[features]
omit_skill_descriptions = false
```

You can also leave it and just say "use the file-manager-fm skill".

Codex's sandbox may keep the command line from reaching File Manager (it returns `not_running`); use MCP.

## Antigravity (agy)

Connect:

```powershell
agy mcp add fm -- "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" mcp --lang en
```

Remove: `agy mcp remove fm`

To set it up by hand, add this to `mcpServers` in `%USERPROFILE%\.gemini\config\mcp_config.json` (write two backslashes in JSON):

```json
{
  "mcpServers": {
    "fm": {
      "command": "C:\\full path\\fm-ai.exe",
      "args": ["mcp", "--lang", "en"]
    }
  }
}
```

The skill file goes in the same place as for Codex (`%USERPROFILE%\.agents\skills\file-manager-fm\`); if you copied it above there's nothing more to do.

If you don't want to approve every time, or use a non-interactive run such as `agy -p`, add `mcp(fm/*)` to `permissions.allow` in `%USERPROFILE%\.gemini\antigravity-cli\settings.json` (`fm` is the name used when connecting above):

```json
{
  "permissions": {
    "allow": ["mcp(fm/*)"]
  }
}
```

After that the AI adds connections, downloads and uploads new files without asking; rename, delete, move, overwrite, proposals, download requests, undo and plans still bring up a window, as do the first use of a connection the AI added and the first connection's password or host confirmation.

If the file already has other content, add only this entry. In non-interactive runs, actions needing approval are refused while the exit code is still 0, so check the reply and error output.

## Other tools that support MCP

Add a standard input/output (stdio) MCP server:

- Name: `fm`
- Command: the full path of `fm-ai.exe`
- Arguments: `mcp --lang en`

For tools without MCP that can run commands, give them the guide printed by this PowerShell line.

```powershell
[Console]::OutputEncoding = [Text.Encoding]::UTF8; & "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" guide --lang en
```

## Turn everything off

Choose "Off" under "AI access" in File Manager, and no AI tool can connect.

## Sources

The above follows each vendor's official documentation (2026-12):

- MCP specification: `modelcontextprotocol.io/specification/2026-07-28` (older clients can use `2025-11-25` or `2025-06-18`)
- Claude Code: `code.claude.com/docs/en/mcp`, `code.claude.com/docs/en/skills`
- Codex: `learn.chatgpt.com/docs/extend/mcp`, `learn.chatgpt.com/docs/build-skills`
- Antigravity: `antigravity.google/docs/mcp`, `antigravity.google/docs/skills`, `antigravity.google/docs/permissions`
