# File Manager FM

[![ci](https://github.com/edward-tools/file-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/edward-tools/file-manager/actions/workflows/ci.yml)

A home-grown file manager for Windows, written in Rust (the interface uses [GPUI](https://github.com/zed-industries/zed)). The interface is available in English and Traditional Chinese: pick one during setup and change it any time under Help > Settings (Language). The portable version asks on first start.

[繁體中文](README.md)

![Main window](docs/images/main-en.png)

## What it does

- **Tabs and dual pane**, drag and drop, undo, file name search across the whole PC; just start typing to jump to a name. Reopen closed tabs, and press Ctrl+P to go anywhere or Ctrl+Shift+P to find a command. Dual pane can browse in sync.
- **List columns**: date created, date taken, dimensions and video length, reorder by dragging; Ctrl+wheel changes the view size.
- **Custom right-click commands**: run your own program or script on the selected files.
- **Search inside files**: words in text, Word, Excel and PowerPoint and PDF files (PDF results show the page; scanned pages can't be searched).
- **Tidy up**: batch rename (dates, regular expressions, edit the whole list, presets), find the largest files, a shelf to collect files.
- **Pause copies and transfers**; copies to the same disk wait their turn.
- **Folder tree in the navigation pane**: expand disks, pins and network locations.
- **Drives at a glance**: This PC lists how full each drive is, free and total space, format and disk model. Select one and press Space for its connection and health.
- **Recycle Bin**: view and restore inside the program; deleting permanently and emptying ask first.
- **Box selection and grouping** in all four views; group by name, date, type or size; folders remember how you set them up.
- **Drag and drop with other programs**, including mail attachments (not yet tried with mouse dragging into mail programs or browsers).
- **Find things fast**: search subfolders with filters, path autocomplete, a Recent list you can clear or turn off.
- **Map network drive** with Windows' own dialog, and **eject** USB drives and memory cards.
- **Preview**: pictures, text, Markdown, CSV, PDF, Word, Excel, PowerPoint (including old .doc, .xls, .ppt) and web pages, without Office.
- **Safety notices**: programs and shortcuts posing as documents, where a shortcut points, unencrypted and anonymous connections, bulk uploads by AI, many files renamed at once. They only inform, block nothing and don't replace antivirus.
- **Remote connections**: SFTP, FTPS, FTP, with automatic type detection; interrupted transfers resume (except on servers that block renaming). Edit a remote file directly, then press Upload to send it back. Preview remote pictures and text directly, and open a terminal in an SFTP folder. Copy within the same server, search its subfolders and calculate folder sizes.
- **Downloads** with multiple connections, pause and resume, scheduling, extracting when done, speed limit, many addresses at once, and a cookie for files behind a sign-in.
- **Archives** (extract and compress) and ISO mounting.
- **Tools**: find duplicates, compare folders and text, convert images and text encodings, split and join, Git status, what's using a file.
- **Works with Task Manager TM** (1.3.0 or later): when a file is in use, see in TM who has it; TM can open the folder with the file selected.
- **A local interface for AI tools** (command line and MCP), off by default. See [What AI can do](#what-ai-can-do).

![Dual pane with a remote connection](docs/images/remote-dual-en.png)

## Speed

Measured on one PC (Ryzen AI Max+ 395, NVMe SSD, Windows 11, 2.34 million files and folders on drives C and D); your numbers will differ.

**Finding file names containing "報告" (report) on C and D**

| | Time | Conditions |
|---|---|---|
| File Manager FM | 0.0128 s | File list already built, median of several runs |
| Windows built-in search | 1,540 s (about 26 minutes) | Measured once, while the PC was also compiling |

The built-in search used `search-ms` with the default index scope: `C:\Users` indexed, not `AppData`, `C:\Windows` or drive D. It wasn't measured on an idle PC or on indexed folders only, and the two result sets weren't compared item by item.

| File Manager FM, other figures | |
|---|---|
| All PDFs (`*.pdf`) | about 0.03 s |
| New, renamed and deleted files become searchable | in about 1 s |
| Building the list the first time | about 42 s; later starts can search after about 0.2 s |

200 randomly chosen files were all found. The list uses about 200 MB more memory. Only local fixed disks (NTFS, ReFS) are searched, and file names; to find words inside files use the folder's "File contents" search.

**Compressing and extracting** (median of three, against Windows' `tar.exe`)

| | File Manager FM | `tar.exe` |
|---|---|---|
| 5 GB file to ZIP | 65 s | 131 s |
| 10,000 small files to ZIP | 0.29 s | 1.0 s |
| Extract a 5 GB ZIP | 11.3 s | 9.8 s |
| Extract a ZIP of 10,000 small files | 2.8 s | 1.9 s |

Compression is faster; both extraction cases are slower than `tar.exe`.

The program doesn't phone home: no update check, no usage reporting. It only connects when you use a feature that needs it (downloads, remote connections, network locations).

## What AI can do

`fm-ai.exe` lets AI tools such as Claude Code, Codex and Antigravity view and work with files through the File Manager you're using, and use your remote connections. It's off by default; turn on "AI access" in the program, which must be running. Local files are limited to the folders you allow.

- "Zip the files I selected", "extract this"
- "What's different between these two folders?", "any duplicate files here?"
- "Convert these photos to jpg, 1200 wide", "this text file is garbled, convert it to UTF-8"
- "Connect to the company SFTP and upload this folder", "fetch yesterday's report from FTP"
- "My drive is almost full, what takes the most space?"
- "Move the downloaded photos into a new folder, zip it and upload to my NAS; show me the plan first"
- "Put back what you just tidied"

### MCP tools

| Tools | What they do |
|---|---|
| `state`, `list`, `search`, `open` | Your current folder and selection, list folders, find files by name, go to a location |
| `archive_list`, `extract`, `compress` | List, extract and create archives |
| `mount`, `unmount` | Mount and eject ISO |
| `hash`, `compare`, `duplicates` | SHA-256, compare files or folders, find duplicates |
| `image`, `encode` | Convert, resize, rotate images; convert text encodings and line endings |
| `split`, `join` | Split and join large files |
| `git_status`, `who_locks` | Git branch and changes; which programs have a file open |
| `remote_sites`, `remote_add`, `remote_list` | View and add connections (SFTP, FTPS, FTP); list remote folders |
| `remote_download`, `remote_upload` | Download and upload |
| `remote_rename`, `remote_delete`, `remote_move` | Rename, permanently delete, move on servers |
| `propose_rename`, `propose_move`, `propose_trash` | Propose renaming, moving or recycling local files (happens when you press OK; off by default) |
| `download_url` | Ask to download an address (happens when you press OK; off by default) |
| `space`, `overview` | What takes up space; folder summary |
| `propose_plan` | Several steps in one table, run after one OK (off by default) |
| `undo_list`, `undo` | List and undo what AI did itself (undo needs your OK; off by default) |
| `job` | Check or cancel unfinished work; can wait until it's done |

- Remote rename, delete, move and overwrite **always** show a prompt and run only when you agree. Listing, downloading and uploading new files don't ask (a first connection may still ask for a password or server confirmation).
- A connection that AI added asks you the first time it's used, before connecting.
- AI can't write into File Manager's settings folder, `%LOCALAPPDATA%\Programs\` or the program's own folder; writing into a Windows Startup folder asks you first.
- Clicks and keys in the first 0.8 seconds after an AI prompt appears don't count.
- With no allowed folders, AI sees no local files but can still use remote connections; turn "AI access" off to stop everything.
- Renaming, moving and deleting local files can only be proposed, and happen when you press OK (deletion goes to the Recycle Bin); when AI chooses to replace files while extracting or compressing, the old file goes to the Recycle Bin (you're asked first if the bin is nearly full).
- Passwords never pass through AI; File Manager asks you.
- Six categories can be switched separately (the last two, proposals and downloads, are off by default), and each remote connection can be withheld or limited to one folder. See [agent/en/AGENT-GUIDE.md](agent/en/AGENT-GUIDE.md).
- AI can't see the Recycle Bin page.
- What AI did is logged on this PC (not file contents, passwords or address queries); open or clear it in the AI access window. Task Manager TM 1.3.0 or later, if installed, reads this log read-only for its timeline.
- MCP also offers two ready-made requests: drive full, and a file that won't delete.

File names, paths (and differing text when comparing), and remote host and account names go to the AI tool you connect, and with a cloud model possibly to its service. Only allow folders you're willing to show it.

### Connecting

Open File Manager normally (without `--demo`), turn on "AI access" and add the folders to share. For Claude Code, in PowerShell:

```powershell
claude mcp add --scope user fm -- "$env:LOCALAPPDATA\Programs\FileManagerFm\fm-ai.exe" mcp
```

For the portable version use the folder you extracted to. For Codex and Antigravity see [agent/install-for-ai-tools.md](agent/install-for-ai-tools.md). The [skill file](agent/en/SKILL.md) tells AI when to use it and how to read results, including from the command line without MCP.

## Install

1. Download the `.msi` from [Releases](https://github.com/edward-tools/file-manager/releases).
2. Check it against the SHA-256 on the release page before installing (see also [How to verify a download](#how-to-verify-a-download)):

   ```powershell
   Get-FileHash -LiteralPath .\file-manager-fm-1.8.0-x64.msi
   ```

3. Double-click to install. Windows 10 or 11 (x64), current user only, no administrator rights. The first screen asks for the language; for silent installs use `FMLANG=en` or `FMLANG=zh`.

Or download `-portable.zip`, extract the whole folder into a folder of its own and run `fm.exe`. (Not straight into Downloads: AI can't write into the program's folder, so it couldn't save anything under Downloads.) Settings are kept in `%LOCALAPPDATA%\FileManagerFm\` either way.

The installer **isn't digitally signed**, so Windows may show "Windows protected your PC".

See the [user guide](docs/user-guide.html) (download and open in a browser; after installing, press F1 in the program). The note for IT teams is [docs/IT-notes-en.md](docs/IT-notes-en.md).

## How to verify a download

Starting with 1.4.2, the `.msi` and `-portable.zip` on the Releases page are built from the source in this repository on GitHub's own machines, and come with a build provenance attestation. Install the [GitHub CLI](https://cli.github.com/), sign in with `gh auth login`, then run this in PowerShell from your download folder (replace `1.8.0` with the version you downloaded):

```powershell
gh attestation verify .\file-manager-fm-1.8.0-x64.msi --repo edward-tools/file-manager --signer-workflow edward-tools/file-manager/.github/workflows/release.yml --source-ref refs/tags/v1.8.0 --deny-self-hosted-runners
```

A successful check means this project's release workflow built that exact file from the source at tag `v1.8.0`, and it has not been changed since. If the check fails, do not install it. The four programs inside (`fm.exe`, `fm-ai.exe`, `fm-dl.exe`, `fm-net.exe`) are attested too.

It proves where the file came from. It does not prove the program is free of problems, and it is not a Windows code signature. Without the GitHub CLI you can compare the SHA-256 with `SHA256SUMS.txt` on the same page (this only shows that the download is not damaged).

## Building

Windows x64, Rust (`x86_64-pc-windows-msvc`) and the C++ tools from Visual Studio Build Tools.

```
cargo build --release --locked
target\release\fm.exe --demo
```

`--demo` uses sample data (including sample remote connections) and touches no real files or hosts.

| crate | What it is |
|---|---|
| `fm-core` | Rules and state, no Windows calls |
| `fm-win` | Windows layer; calls that change files are only in `src/ops` |
| `fm-app` | Window, builds `fm.exe` |
| `fm-index` | File name list data structures and search |
| `fm-dl` | Download engine `fm-dl.exe` |
| `fm-net` | Remote connection engine `fm-net.exe` |
| `fm-archive` | Archives, in a separate process |
| `fm-preview` | PDF and Office preview, in a separate process |
| `fm-tools` | Duplicates, compare, images, encodings, split/join, Git status |
| `fm-ai` | Interface for AI tools `fm-ai.exe` (command line and MCP) |

Tests:

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Tests marked `#[ignore]` need their own setup; the real server tests need Docker and run in Git Bash (containers bind to this PC only):

```
bash crates/fm-net/tests/docker/up.sh
cargo test -p fm-net --release --test sftp_real -- --ignored --test-threads=1
bash crates/fm-net/tests/docker/down.sh
```

Packaging: `powershell -File tools\build-release.ps1` (output in `target\release-out\`; the MSI is made by `tools\mkmsi\`). The package licence page is regenerated with `pwsh tools\licenses.ps1`, the guides with `tools\manual-shots.ps1` and `tools\manual-build.py` (Python and Pillow).

## Changes

See [CHANGELOG.en.md](CHANGELOG.en.md).

## License

[MIT](LICENSE). Licences of the open source packages used are in [docs/THIRD-PARTY-LICENSES.html](docs/THIRD-PARTY-LICENSES.html).
