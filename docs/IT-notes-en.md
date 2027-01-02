# File Manager FM 1.8.0: notes for IT

For your IT and security team. Only verified facts are stated; what is still open is listed at the end. There is one edition, offered as an installer and as a portable ZIP.

## 1. What it is

A replacement for Windows File Explorer for Windows 10 and 11 (x64), written in Rust, as an installer (MSI) or portable version. The interface comes in Traditional Chinese and English. In Windows' list of installed apps it appears as `檔案總管 FM` in both languages. Four executables:

| File | What it does | When it runs |
|---|---|---|
| `fm.exe` | Window and local file operations | While the user has the program open |
| `fm-dl.exe` | Download engine | Started by `fm.exe` when downloads are used |
| `fm-net.exe` | Remote connection engine (SFTP, FTPS, FTP) | Started by `fm.exe` when remote connections are used |
| `fm-ai.exe` | Lets the user's own AI tools view and process files (command line and MCP) | Started by the AI tool; "AI access" must first be switched on in the program (off by default) |

Also included: documents for the user (`docs\`: `使用說明.html` in Chinese, `user-guide.html` in English, `THIRD-PARTY-LICENSES.html`) and notes for AI tools (`agent\`, English versions in `agent\en\`). This note is on the release page as `IT-notes-en.md` (also in `docs\` of the portable version).

`fm.exe` sometimes starts another copy of itself for work that is prone to crashing or hanging, so Task Manager may show more than one `fm.exe`:

| Argument | What it does | When it ends |
|---|---|---|
| `--archive-worker` | Lists, extracts and creates archives. Archives are untrusted data, so this is separate from the window | One per operation, ends when done (short-lived processes in logs). If the main program is gone or a cancel doesn't stop it, it is killed after at most 20 more seconds |
| `--preview-worker` | Previews PDF, Office and web files, kept separate for the same reason | One per preview, ends after drawing; ended with its children on switching files, closing the preview or after 10 seconds (many short-lived processes in logs) |
| `--search-worker` | Parses Word, Excel, PowerPoint and PDF files during a file contents search; separate because files are untrusted, with a memory limit | Up to two at once; replaced when a file takes over 10 seconds (30 for PDF) or after 200 files; ends when the search stops |
| `--shell-menu-worker` | Right-click "Show more options": loads **other programs'** published context menu extensions | After 60 seconds idle; after running an item it stays at least 30 more seconds and until that program's window closes |
| `--new-window` | The user chose "open in new window" or pressed `Ctrl+N` | When the user closes the window |

### About `--preview-worker`

- PDF and Office files are parsed by Rust libraries in the program. Office isn't started, macros aren't run, and Office need not be installed.
- Web pages (html) are drawn to an image by the built-in Windows WebView2 in a hidden window, so `msedgewebview2.exe` will be started. Scripts are disabled; resources are limited to pictures, styles and fonts in the same folder and below (no parent folders, no links, no online-only files); browser arguments point the proxy at a dead local address and make host names fail to resolve, so there is no network access. Without WebView2 the source is shown.
- It runs in a Job Object with a memory limit for the whole job.

### About `--shell-menu-worker`

- Started only when the user points at "Show more options", not on an ordinary right-click.
- Items come from the public Windows Shell interfaces (`IContextMenu`, `IExplorerCommand`), the same ones Windows File Explorer uses.
- DLLs of installed programs (archivers, cloud drives, antivirus and so on) are loaded into this process, so endpoint protection may see unfamiliar module loads.
- The program itself injects into no process, writes no registry and makes no network connection. What the loaded extensions and the programs they start do is up to that software.
- It runs in a Job Object and ends with the main program.

## 2. Where it installs, installing and removing

- Installs for the current user, **no administrator rights**: `%LOCALAPPDATA%\Programs\FileManagerFm\`. One Start menu and one desktop shortcut.
- No custom actions, no services, no auto-start. The package writes only three install markers (`Installed`, `AgentInstalled`, `DocsInstalled`) and the interface language `Language` (`zh` or `en`) under `HKCU\Software\FileManagerFm`, removed on uninstall, apart from Windows Installer's own records.
- Because it lives in the user's folder, the user can change these files. Deployment tools must run the installation **as the user**.

| Task | Command (in the user's own session) |
|---|---|
| Silent install or upgrade | `msiexec /i file-manager-fm-<version>-x64.msi /qn` |
| Silent removal | `msiexec /x file-manager-fm-<version>-x64.msi /qn` |
| Extract to look inside | `msiexec /a file-manager-fm-<version>-x64.msi TARGETDIR=C:\temp /qn` |

**Interface language**: add the property `FMLANG` to a silent install, for example `msiexec /i file-manager-fm-<version>-x64.msi /qn FMLANG=en` (`en` English, `zh` Traditional Chinese). Without it, an earlier choice is kept; with none, the Windows display language decides (any Chinese gives Traditional Chinese, otherwise English). An interactive first install asks on its first screen. Users can change it later under Help > Settings (Language) in the program.

- Upgrade by installing the new version over the old; downgrades are blocked.
- Since 1.3.0 you can upgrade while the program is open: old executables are moved aside before the new ones are copied, open programs aren't closed and there is no automatic restart (`MSIRESTARTMANAGERCONTROL=DisableShutdown`, `REBOOT=ReallySuppress`). The new version is in place when setup finishes; users get it after closing all old windows, which may until then ask them to reopen the program.
- Settings are kept when upgrading from 1.1.1 to 1.2.0. If settings were saved in 1.2.0 with the Compact view, going back to 1.1.1 can't read them: defaults are used and the original file is renamed (`settings.broken-….json`).
- Removal deletes only installed files and shortcuts; `%LOCALAPPDATA%\FileManagerFm\` (settings, operation log, file name list, Recent) and remembered passwords in Credential Manager stay.
- A package released before 1.1.0 installed to `C:\Program Files\FileManagerFm\` with a different upgrade code; **this version doesn't remove it**, so remove it first.

## 3. What it connects to

| Program | Connections |
|---|---|
| `fm.exe` (including the three workers and the preview WebView2) | Makes no internet connections of its own; previews use no network. `\\server\share` paths that the user types, pins, autocompletes or searches with subfolders use Windows' SMB |
| `fm-dl.exe` | Only the download URLs the user pastes, drags in or takes from the hint, or that AI asks for and the user confirms (http/https, including redirects), using Windows WinHTTP and the Windows proxy settings. If a proxy answers 407 asking for Negotiate/NTLM, the current Windows identity answers **the proxy** (`WinHttpSetCredentials`, proxy target only; nothing is sent for a site's 401). Proxies needing a separate password aren't supported. The user may paste a cookie and headers for a download; they go only to the host in the address, stay in memory and are never written to a file |
| `fm-net.exe` | Only hosts the user sets up under remote connections. With type "Automatic" and no port it tries 22, 21 and 990 on that host, sending no user name, password or key. FTP/FTPS use passive mode, plus the data port the server names. It listens on no port |
| `fm-ai.exe` | No network; talks to `fm.exe` over a local named pipe. File names it returns to the AI tool (and differing text when comparing) and remote connection settings (name, type, host, port, user name, sign-in method, start folder, whether connected; no passwords or keys) are usually sent on by that AI tool to its model service |

No automatic updates and no usage data sent back. FTPS certificates are checked by Windows (`crypt32`); for a certificate Windows doesn't trust but the user accepted after seeing the fingerprint, that exact certificate is compared afterwards. Whether other programs' context menu items use the network depends on those programs.

## 4. Other things it does

| Behavior | Notes |
|---|---|
| Custom right-click commands | Programs or scripts (`.exe`, `.com`, `.bat`, `.cmd`, `.ps1`) the user enters under Settings, started only when the user picks them from the right-click menu, with normal permissions (also when the program itself runs as administrator). File names are only arguments. `.bat` and `.cmd` go through `cmd.exe` (arguments escaped as the Rust standard library does for batch files); `.ps1` runs with PowerShell 7 (`%ProgramFiles%\PowerShell\7\pwsh.exe`) if installed, otherwise the built-in `powershell.exe`, always with `-NoProfile -File`; the execution policy is neither changed nor bypassed, and the reason is shown if it blocks a script. None are defined by default; the AI interface cannot see, add or run them For a batch file run from a network share, the current folder of `cmd.exe` is the Windows folder (as with a double-click in File Explorer); the files are passed as full paths. |
| Reads folders, files, icons, thumbnails | Only what the user browses to, with the user's rights. Programs (exe) and shortcuts show their own icons |
| Icons that point to another computer | While browsing a folder: for shortcuts (`.lnk`), `.url` files and custom folder icons (`desktop.ini`) whose icon or target is on another computer, nothing is read and a plain icon is shown. A shortcut stored on that same server, network drives with a drive letter and servers currently connected under Network locations are read as usual. Opening something yourself is unchanged |
| Sending to the Recycle Bin | Up to 50 items are handed to Windows at a time and the operation log is written after each batch; if the program crashes midway, up to 50 entries can be missing from the log (look for the files in the Recycle Bin) |
| Copy, move, rename, recycle | Only when the user does it (or, with "AI access" on, the categories below). Local deletion always goes to the Recycle Bin; local files are deleted permanently only when the user chooses "Delete permanently" or "Empty Recycle Bin" on the program's Recycle Bin page (or presses Delete or Shift+Delete there), or right-clicks Recycle Bin in the navigation pane and empties it (always asks first). Deletion on a remote server can't be undone and is confirmed first |
| Recycle Bin | When the user opens it, reads the **current user's** `$Recycle.Bin\<SID>` records on each local fixed, removable and RAM disk. Restore renames an item back; permanent deletion applies only to selected items. Emptying first rereads the bin, shows that count and size, and deletes only what was read, including items hidden by a filter; unreadable drives are excluded and named. Both need confirmation. `fm-ai.exe` gets neither the contents nor these actions |
| Navigation pane folder tree | Lists the next level (folders only) when the user expands a disk, pin or network location, and watches it while expanded |
| Scans file names on local disks | **Starts only at the first "This PC" search, or the first file name search by an AI tool (with "AI access" on)**: reads names, sizes and dates (not contents) on all local fixed disks (NTFS, ReFS), watching for changes before scanning and after. This is the behavior detection rules are most likely to notice |
| Previews | With the preview pane open, reads the selected file (picture, text, PDF, Office, web). Online-only files aren't downloaded for preview |
| Direct upload to the final name | When the server refuses rename or delete (detected for SFTP, remembered for FTP, or checked by the user), writes the destination directly without a temporary file; replacing overwrites the original, stated in the window beforehand |
| Drag and drop with other programs | Standard Windows OLE drag and drop. Out: only items from local and network folders and search results, as file paths; copy is suggested, move (with Shift, if the target accepts) is performed by the target (search results and Recent offer copy only). In or paste: file lists, and content that isn't a file yet such as mail attachments; the latter (and sources in temporary folders) are first written to `%TEMP%\.fm-extract-…` and then copied normally. When dragging with Shift from a temporary folder, originals are recycled (never permanently deleted) after the copy is verified; those that can't be are left and reported. There is no switch to turn drag and drop off. Not yet tested with mouse dragging into mail programs or browsers |
| Subfolder search, path autocomplete | Lists directories (name, attributes, size, date) when used; reads no contents; doesn't follow junctions or symlinks; builds no index. Local and `\\server\share` only |
| "Recent" list | **On by default**: the last 50 files opened and 50 folders visited (including network and remote paths), in `recent.dat`, encrypted with the current user's DPAPI (in theory readable by other programs run as that user). `fm-ai.exe` doesn't return it. The user can stop recording or clear it (with confirmation); no company-wide setting |
| Per-folder view settings | Only folders whose view, sorting or grouping the user changed: path and values in `settings.json` (up to 500, **not encrypted**); from 1.7.0 also which columns are shown, their order and widths. Unaffected by Recent |
| Map network drive | The `+` in the navigation pane opens Windows' own dialog (`WNetConnectionDialog`); the program doesn't see or keep the credentials |
| Disconnect network drive | When the user chooses it (`WNetCancelConnection2`) |
| Drive details (1.7.1) | On This PC, read-only and without administrator rights: the file system (`GetVolumeInformationW`) and which physical disk holds a drive letter (`\\.\X:` and `\\.\PhysicalDriveN` opened with access 0, `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS`, `IOCTL_STORAGE_QUERY_PROPERTY`, `IOCTL_DISK_GET_DRIVE_GEOMETRY_EX`). Only while the preview pane shows a drive, its health is read over WMI (`MSFT_PhysicalDisk` in `ROOT\Microsoft\Windows\Storage`). No serial numbers are read, nothing is written, and network drives' hardware isn't queried |
| Eject USB devices and memory cards | When the user chooses "Eject", without administrator rights. Ordinary USB devices are removed through Windows (`CM_Request_Device_EjectW`); a card in a reader is locked, dismounted and ejected (`\\.\X:`, `FSCTL_LOCK_VOLUME`, `FSCTL_DISMOUNT_VOLUME`, `IOCTL_STORAGE_EJECT_MEDIA`). The device behind a drive letter is queried to decide (`SetupDi…`, `IOCTL_STORAGE_QUERY_PROPERTY`, `IOCTL_STORAGE_GET_DEVICE_NUMBER`). Not fully tested with physical devices |
| Reads shortcut targets | When the user opens a `.lnk`, via `IShellLink`; asks Windows to find a moved target (`Resolve`, no UI, shortcut not rewritten), waiting a few seconds at most. A shortcut to `\\server` connects to that server |
| "New" menu document types | Reads the registry (`ShellNew`) when the menu is first opened; templates only from local paths, up to 64 MB |
| Opens files | Through Windows' default program (`ShellExecuteEx`) |
| Opens a terminal | "Open in Terminal" starts Windows Terminal, or Windows PowerShell |
| Remote terminal (1.7.2) | "Open in Terminal" in an SFTP tab starts Windows' built-in `%SystemRoot%\System32\OpenSSH\ssh.exe` (inside Windows Terminal if installed). Arguments are only the port, user, host, key file path (for key sign-in) and a command that changes to the folder; no password. `ssh` checks the host key itself and records it in `%USERPROFILE%\.ssh\known_hosts` |
| Remote preview (1.7.2) | With the preview pane open, `fm-net.exe` reads the selected picture (up to 20 MB; larger ones only on a button press, at most 256 MB) or the first 256 KB of a text file over the remote connection (reopened after an idle close with the saved password, key or ssh-agent, never prompting), into memory only; no other hosts are contacted |
| Copy on the same host, subfolder search, folder size (1.8.0) | Only when the user asks; done by `fm-net.exe` over the remote connection already set up, no other hosts are contacted. Copy: writes `name.<short hash>.fmpart` in the destination folder first and renames it only after the size checks out; a host that supports SFTP `copy-data` copies by itself, otherwise the data is read into this PC's memory and written back, with no file left on the local disk. Search and size only list folders, they never read file contents |
| Run as administrator | Only when the user chooses it, with the UAC prompt; `.bat` and `.cmd` via `cmd.exe`. The program itself doesn't elevate (`asInvoker`) |
| Mounts ISO | Windows' built-in virtual disc, read-only |
| Extract and compress | Done by the program. RAR compression calls the user's installed WinRAR (no option without it) |
| Wallpaper, shortcuts, Send to | When the user chooses them; wallpaper changes the current user's desktop |
| Duplicates, compare, images, encodings, split/join | Only on files the user selects; new files are produced, originals unchanged |
| Git status | Reads `.git` only; runs no git or hooks |
| Clipboard | When the user copies, cuts or pastes (see the download hint below); pasting mail attachment content writes it out as above |
| Remembers passwords | Only for remote connections with "Remember password", in Windows Credential Manager (`FileManagerFm:net:…`). Archive passwords aren't saved |
| Marks downloads | Adds the `Zone.Identifier` stream (host name only). On drives without streams (FAT32, exFAT) the download completes without it and says so. From 1.5.2, programs, scripts, installers and shortcuts (by the final extension) downloaded over remote connections (SFTP, FTPS, FTP) are marked too, and from 1.7.1 so are archives and disc or disk images (including split parts), with `ZoneId=3` only (no host, account or path); other files such as documents and pictures, and the temporary copies used to edit remote files, aren't; on drives without streams they are saved without it and without a notice |
| Safety notices (1.5.2) | Notices only; nothing is blocked or deleted and there is no setting: marks on programs and shortcuts posing as documents and on order-reversing characters; the shortcut preview lists target and arguments (reads the shortcut file only, no connection); FTP and anonymous connections are marked "Unsecured" and "Anonymous"; one extra sentence when an archive item tries to write outside the destination; a notice when many file names in the local folder in view change to an unfamiliar extension (conversions to common formats don't count; compares listed names only; reads no contents and sends nothing) |
| Reads SSH files and ssh-agent | `fm-net.exe` reads `%USERPROFILE%\.ssh\known_hosts` read-only (only to say a host key has been seen); reads a key file the user selects; for "ssh-agent" sign-in connects to `\\.\pipe\openssh-ssh-agent` |
| Lists processes | Only when `fm-ai.exe` can't reach the pipe: it looks once for the same user's `fm.exe`, to tell "not open" from "AI access off". Reads names and owners only. From 1.6.0 `fm.exe` also lists processes to find Task Manager TM (next row) |
| Finding Task Manager TM (1.6.0) | In the background when a window opens or comes back to the front, at most every 30 seconds: looks for a running `tm.exe` of the same user and logon session, otherwise at `%LOCALAPPDATA%\Programs\TaskManagerTm\tm.exe`. Reads the file's version information; only product name "工作管理員 TM" version 1.3.0 or later counts. No network, no registry writes, no files written. Only then does the "in use" message get a button, which starts `tm.exe --select-process <process id> <creation time>` so TM selects that program; `fm.exe` ends no program |
| `fm.exe --select <full path>` (1.6.0) | For TM's "open containing folder" (any local program can call it): opens the folder and **selects** the item; nothing is opened or run. Anything that isn't a full path starting with a drive or a network share is dropped. If a window using the same settings folder is open, the path is handed to the most recently used one with a window message (`WM_COPYDATA`); no network port |
| Reads the registry | Read only: Windows version, Recycle Bin settings, WinRAR location, packaged apps' context menu items, "New" document types |
| Foreground window | The UI library sends one simulated Alt press with `SendInput` when bringing its window forward; other programs' menu items use `AllowSetForegroundWindow`/`SetForegroundWindow` so their windows can appear |
| AI access | Off by default. When on, for local files an AI tool can view, extract, compress, convert, split/join and mount ISOs in folders the user allows; it can't run files, and it can only *propose* renaming, moving, recycling and downloading, which happen when the user presses OK (those two categories are off by default). For remote servers it can add connections and, with the user's saved connections, list, download and upload new files (done directly, visible in the task bar, cancelable); rename, delete, move and overwrite prompt every time. Passwords don't pass through the AI, and key file paths and host fingerprints aren't given to it. "Allowed folders" apply to local paths only: the saved connection list (name, host, port, user) is visible regardless. The user can switch six categories (below; the first four on by default, the last two off) and set "AI can use it" and "AI can only use this folder" per connection; disallowed connections aren't listed. From 1.6.0 there are also `space` and `overview` (sizes, types, largest and recently changed files in allowed folders; contents aren't read), `undo_list`/`undo` (only AI's own local actions that can still be undone, and only after the user presses OK), and `propose_plan` (up to 20 steps shown in a table; they run in order only after OK, steps can be unticked, a failure stops it; no remote delete or overwrite; for a step writing into a Startup folder the same table warns it runs at sign-in and shows the full paths, and OK allows only the files listed; if after OK things differ from the table (a file was edited, an unlisted same name appeared, the server already has the name) it stops to ask and doesn't overwrite or rename on its own; each step still needs its own switch). From 1.5.2, when AI uploads through a connection for the first time, or 20 or more files within a minute (at most once in 10 minutes per connection), a notice appears at the bottom, plus a Windows notification if the window isn't in front; it informs only and doesn't block the upload. These are user settings with no company-wide lock. AI can't see the Recycle Bin page or permanently delete local files. New in 1.4.3: connections added by AI, places AI can't write to, accident protection. New in 1.5.0: asking before Startup folders, proposals and download requests, activity log |
| Connections added by AI | A connection added with `remote_add` prompts before its first use (before connecting), showing host, port, user and type; it connects only on "Allow". Connections the user added, and existing ones, are unaffected |
| Places AI can't write to | Whether or not inside an allowed folder, AI can't write to: the settings folder actually in use, `%LOCALAPPDATA%\Programs\` and the program's own folder (checked after resolving shortcuts, junctions and short names; archive entries one by one). Reading and the user's own actions are unaffected |
| AI writing into Startup folders asks first | The Startup folders of the current user and all users (and below): any AI action that writes files there opens a window listing files and location and warning they run at sign-in; default Cancel, written only on "Allow once", asked every time; the real location is checked again before writing; a download there uses only the file name shown in the window and writes nothing if that name is taken; without administrator rights the all users' folder fails (no elevation). Moving or renaming that folder or a parent, or extracting elsewhere items that would land in it, is refused outright (1.4.3 refused all writes) |
| Accident protection on AI prompts | Clicks and keys in the first 0.8 seconds don't count (counted only while the window is in front); 1 second between prompts |
| AI proposals and download requests | `propose_rename`, `propose_move`, `propose_trash`, `download_url`: nothing is done directly; a window lists every item (for downloads the address, host, file name and folder), the default button is Cancel and only OK runs it; at most 500 items; no answer in ten minutes counts as no. Deletion goes to the Recycle Bin only. Download addresses can't carry a user name or password |
| AI disk space records | From 1.7.0. One file per check in `space\`: folder path, size and file count of each subfolder, and the time (no file names or contents, **not encrypted**), used to compare next time. At most 5 records per folder and 50 MB in total; can be cleared in the AI access window |
| AI activity log | `ai-log.jsonl`, one line each: time, tool, target, result, whether the user confirmed. No passwords, key paths, file contents or error messages; for downloads only host, file name and destination, never the query string. Oldest entries are dropped past 1 MB. The user can open or clear it in the AI access window. From 1.6.0 five more fields: `at_ms` (Unix milliseconds), `task` (an id the AI gives, 1-40 letters, digits, `-`, `_`, used only for grouping) and `undone` (on an undo entry, the time of the entry undone), `undone_plan` and `undone_step` (when only one step of a plan is undone: the time of the plan's entry and the step number). **Task Manager TM 1.3.0 or later reads this file read-only** and lists it on its timeline (tool name, target path or host, result, time); TM doesn't change, clear or upload this file; TM's incident evidence also copies the entries within 2 minutes either side of the incident. After "Clear log" in FM they no longer show on TM's timeline; entries already saved as evidence must be cleared in TM |
| Date taken, Dimensions and Length columns (1.7.0) | When the user ticks these columns or sorts by them, `fm.exe` reads file metadata in the background with built-in Windows components (WIC and the property system, which may load property handlers installed on the PC); images are not decoded; online-only cloud files and remote connections are not read; nothing is written |
| File contents search | When the user picks the "File contents" scope, reads text, Office and PDF files in the current folder and below (not text files over 64 MB, Office or PDF files over 256 MB, binaries or online-only cloud files); Office and PDF files are parsed in the `--search-worker` process, only their embedded text, with no text recognition; builds no index and writes no file |
| Date taken for batch rename | Reads EXIF of the selected photos when the user adds the date taken |
| Shelf | Locations only, in `shelf.dat` (encrypted like "Recent"); discarded when all windows are closed |
| "Edit" on remote files | Downloads a copy into `edit\` in the settings folder (current user only) and opens it with the default program (scripts in Notepad; programs aren't offered); it goes back only when the user presses Upload. Unchanged copies are deleted on exit |
| Scheduled downloads, notification, no sleep | Scheduled downloads start only while the program is open; while downloading, `SetThreadExecutionState` keeps the PC from sleeping (the screen may turn off); on completion a Windows notification is shown from a tray icon (removed after about 8 seconds; focus assist is respected) |
| Download clipboard hint | When the window is in front, checks whether the clipboard holds an address that looks like a file and offers it once; not stored or sent (can be turned off) |

**Tools behind the six "AI access" switches**

| Switch | Tools |
|---|---|
| View local files | `state` (from 1.6.0 also returns free and total space per drive), `list`, `search`, `open`, `archive_list`, `hash`, `compare`, `duplicates`, `git_status`, `who_locks`, `space`, `overview`, `undo_list` |
| Create local files | `extract`, `compress`, `image`, `encode`, `split`, `join`, `mount`, `unmount` |
| Download from remote | `remote_list`, `remote_download`, `remote_sites` |
| Upload and change remote | `remote_upload`, `remote_rename`, `remote_delete`, `remote_move`, `remote_add`, `remote_sites` |
| Propose renames, moves, deletions | `propose_rename`, `propose_move`, `propose_trash`, `undo`, `propose_plan` |
| Ask to download from URLs | `download_url` |

`remote_sites` works if either remote switch is on. `job` follows the category of the tool that started the job; turning it off stops unfinished jobs and withholds their results.

System DLLs imported by the executables are loaded only from `System32` (`DependentLoadFlags=0x800`). From 1.5.2 the four executables also call `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)` at start, so DLLs loaded by name later (including delay-loaded ones) come only from `System32` and from folders a loaded component adds itself with `AddDllDirectory`. The program's own folder, the current folder and `PATH` aren't searched, so a DLL of the same name placed beside the program isn't loaded. The four executables add no folders themselves. Loads by full path (other programs' context menu components, WebView2) aren't affected. 1.5.1 and earlier had only the first measure, so some same-named DLLs beside the portable version could still be loaded.

The program doesn't inject into other programs, install keyboard hooks, load drivers, read disk sectors directly, use packers or obfuscation, or change file associations.

**Child processes**

| Started by | Starts | When |
|---|---|---|
| `fm.exe` | `fm-dl.exe`, `fm-net.exe` (same folder, via standard input and output) | Downloads or remote connections are used |
| `fm.exe` | `fm.exe` (the four arguments in section 1) | As listed there |
| `fm.exe --preview-worker` | Windows WebView2 (`msedgewebview2.exe`) | Web page preview |
| `fm.exe` | Windows Terminal `wt.exe`, or `powershell.exe -NoExit` | "Open in Terminal" |
| `fm.exe` | Windows' built-in `%SystemRoot%\System32\OpenSSH\ssh.exe` (through `wt.exe` if Windows Terminal is installed; otherwise through `cmd.exe`, which keeps the window open if the connection fails) | "Open in Terminal" in an SFTP tab |
| `fm.exe` | Files and programs the user opens (`ShellExecuteEx`, including "Run as administrator") | User action |
| `fm.exe --archive-worker` | `Rar.exe` on the user's PC | Compressing to RAR |
| `fm.exe --shell-menu-worker` | Whatever another program's extension starts | User runs that item |

`fm-dl.exe`, `fm-net.exe` and `fm-ai.exe` start no programs.

**Named pipes and mutexes**

| Name | Who | Purpose |
|---|---|---|
| `\\.\pipe\FileManager.AI.<user SID>` | opened by `fm.exe`, used by `fm-ai.exe` | Only while "AI access" is on; current user only, no remote clients; `fm-ai.exe` checks the server process owner |
| `Global\FileManager.AI.<user SID>` (mutex) | `fm.exe` | Tells whether another window is already serving |
| `Local\FM.Iso.…` (mutex) | `fm.exe` | Stops two windows mounting or ejecting one ISO at once |
| `Local\fm-preview-web-0` to `7` (mutex) | `fm.exe` | Keeps windows' `webview2\<number>\` preview folders apart |
| `\\.\pipe\openssh-ssh-agent` | used by `fm-net.exe` | Only for ssh-agent sign-in |

`fm-dl.exe` and `fm-net.exe` talk to `fm.exe` over standard input and output, without pipes.

**Where it writes**

Its own data is in `%LOCALAPPDATA%\FileManagerFm\`:

| File or folder | Contents |
|---|---|
| `settings.json`, `sites.json`, `settings.lock`, `sites.lock` | Settings (window position, per-folder views and paths) and remote connection list (brief `*.tmp` while saving; unreadable old files kept as `*.broken-….json`) |
| `recent.dat`, `recent.lock` (brief `recent.dat.<n>.tmp`) | "Recent" list, DPAPI encrypted; "Clear" deletes `recent.dat` |
| `shelf.dat`, `shelf.lock`, `shelf.alive` | Shelf (DPAPI encrypted) |
| `edit\` | Copies and records of remote files being edited (no passwords) |
| `space\` | 1.7.0. AI disk space records, see above |
| `ai-log.jsonl` | AI activity log (1 MB cap); read read-only by Task Manager TM 1.3.0 or later |
| `own-changes\` | From 1.5.2. One small file per window listing the folders it is changing or has just changed (about 65 seconds), so other windows don't report its renames as suspicious. Contains folder paths; removed once that window has nothing in progress or just finished (about a minute after its last action) and when the program closes normally; anything left by a crash or power cut is cleared at the next start or when another window reads the folder |
| `journal\` | Operation log (used to clean up unfinished temporary items) |
| `net\journal\` | Operation log when `fm-net.exe` recycles old files |
| `net-resume.json`, `net-resume.lock`, `net-resume.<n>.new` | Resume records for remote transfers |
| `net-busy\` | Small markers holding destinations during transfers, removed on close |
| `index\` (`names.fmi`, `names.tmp`, `writer.lock`) | File name list for PC search |
| `downloads.json`, `downloads.json.tmp`, `downloads.lock`, `downloads.bad<N>.json` | Download list (including URLs of unfinished downloads; cookies and headers aren't written) |
| `webview2\<number>\` | Temporary WebView2 data for web previews, removed after use or at next start |

"Help > What's new" writes `fm-whats-new.html` in `%TEMP%` so the browser can open that section of the guide. Mail attachments dragged or pasted in use `.fm-extract-…` folders under `%TEMP%`, removed when done; those for remote uploads and after crashes are cleaned at the next start.

Temporary items that may appear in the user's folders during work (removed or renamed when done; may remain after interruptions):

| Name | Feature |
|---|---|
| `.fm-extract-…` folder (with `.fm-part-…` inside) | Extract |
| `.fm-compress-….tmp` | Compress |
| `.fm-….tmp` | Images, encodings, split/join |
| `name.fmdl`, `name.fmdl.json` | Downloads |
| `name.<code>.fmpart` (local and server), `name.fmold<N>` (server, while replacing) | Remote transfers |

All other writes are results the user (or an AI tool with "AI access") asked for. `fm-ai.exe` writes no files itself.

**Archive formats**

| Action | Formats |
|---|---|
| View and extract | ZIP, 7z, RAR, TAR, TAR.GZ (TGZ), TAR.BZ2, TAR.XZ, TAR.ZST, GZ, BZ2, XZ, ZST, ISO (UDF 2.50 and similar can't be extracted; mount instead) |
| Create | ZIP, 7z, TAR.GZ; RAR needs WinRAR |

**Functions you'll see in the import tables** (those endpoint protection often watches; the executables' import tables are complete):

| Function | Why |
|---|---|
| `RegCreateKeyEx`, `RegSetValueEx` (`fm.exe`) | Brought in by the UI library's system notification feature; the download notification uses `Shell_NotifyIcon` |
| `SetThreadExecutionState` (`fm-dl.exe`) | Keeps the PC from sleeping while downloading |
| `Shell_NotifyIcon` (`fm.exe`) | Windows notification when a download finishes |
| `RegGetValue`, `RegOpenKeyEx`, `RegEnumKeyEx` | Reads only, see "Reads the registry" (in `fm-net.exe`, Recycle Bin settings) |
| `CreateProcess` (`fm.exe`) | Starts `fm-dl.exe`, `fm-net.exe`, its workers, the terminal |
| `CreateProcess`, `CreateJobObject` (`fm-net.exe`) | Come with file code shared with `fm.exe`; `fm-net.exe` starts no programs |
| `ShellExecute` (`fm.exe`) | Open with default program, run as administrator |
| `CreateJobObject`, `AssignProcessToJobObject`, `TerminateJobObject`, `TerminateProcess` | Managing its own workers (memory limit, end with parent); `TerminateProcess` also comes from the runtime |
| `CreateToolhelp32Snapshot`, `Process32First`, `Process32Next` (`fm-ai.exe`) | See "Lists processes" |
| `GetNamedPipeServerProcessId`, `WaitNamedPipe`, `ConnectNamedPipe` | Local AI access pipe |
| `EnumProcesses`, `ProcessIdToSessionId`, `GetFileVersionInfo`, `VerQueryValue` (`fm.exe`) | Finding Task Manager TM, see above |
| `EnumWindows`, `GetProp`/`SetProp`, `SetWindowSubclass`, `SendMessageTimeout` (`fm.exe`) | Handing `--select` to an open window |
| `CreateMutex` | The mutexes above, and the runtime |
| `RmStartSession`, `RmGetList` (`fm.exe`) | "What's using this file" (Restart Manager, query only) |
| `DeviceIoControl` | Lock and dismount before ejecting ISO or cards, read disk information; `fm-dl.exe` makes multi-connection temporary files sparse (`FSCTL_SET_SPARSE`) |
| `CM_Request_Device_EjectW`, `CM_Get_Parent`, `SetupDi…` (`fm.exe`) | Eject USB devices |
| `GetFileInformationByHandleEx` (`fm-dl.exe`) | Actual disk space of temporary files |
| `ReadDirectoryChangesW`, `SHChangeNotifyRegister` | Watch folder changes and drive insertion |
| `SetFileInformationByHandle` | Rename files whose identity was checked, delete its own temporary files |
| `SendInput`, `GetKeyState`, `GetKeyboardState`, `SetForegroundWindow`, `AllowSetForegroundWindow` | Keyboard input and window switching. No `SetWindowsHookEx` or `GetAsyncKeyState` |
| `GetClipboardData`, `SetClipboardData` | Copy, cut, paste |
| `LoadLibrary`, `GetProcAddress`, `IsDebuggerPresent` | Ordinary use by UI and runtime libraries |
| `WinHttp…` (`fm-dl.exe`) | Downloads, including `WinHttpQueryAuthSchemes`, `WinHttpSetCredentials` for proxy authentication |
| `MultiByteToWideChar` (`fm-dl.exe`) | Decodes non-UTF-8 file names from servers |
| `Cert…` (`fm-net.exe`) | FTPS certificate checks |
| `connect`, `bind`, `listen`, `accept`, `getaddrinfo` (`fm-net.exe`) | From the networking library; the program only makes outgoing connections |
| `CredRead`, `CredWrite`, `CredDelete` | `fm-net.exe` for remembered passwords; in `fm.exe` from the UI library |
| `NetShareEnum`, `WNet…` | Lists the user's network drives and shares, checks whether a path is on the network; `WNetConnectionDialog` |
| `RegisterDragDrop`, `RevokeDragDrop`, `SHDoDragDrop`, `SHCreateDataObject`, `OleGetClipboard`, `StgCreateDocfile` (`fm.exe`) | Drag and drop, pasting mail attachments |
| `CryptProtectData`, `CryptUnprotectData` (`fm.exe`) | Only for its own `recent.dat`; reads no other program's data |
| `CreateNamedPipe`, `OpenProcess`, `OpenProcessToken` | AI access pipe and checking the other side's identity (`fm-ai.exe` also uses `OpenProcess`) |
| `AttachVirtualDisk`, `DetachVirtualDisk` | Mount and eject ISO |

## 5. Verifying hashes

Each release comes with `SHA256SUMS.txt`: SHA-256 of the installer and the portable ZIP. The files are currently **not signed**, so Windows may show "Unknown publisher". Check what you receive:

`Get-FileHash -LiteralPath .\file-manager-fm-1.8.0-x64.msi | Format-List`

The reference is `SHA256SUMS.txt` on the GitHub release page.

Since 1.4.2 the installer and portable version on the GitHub release page are built by GitHub's machines from the public source and carry a build provenance attestation. With GitHub CLI installed and signed in (the four executables can be checked the same way):

`gh attestation verify .\file-manager-fm-1.8.0-x64.msi --repo edward-tools/file-manager --signer-workflow edward-tools/file-manager/.github/workflows/release.yml --source-ref refs/tags/v1.8.0 --deny-self-hosted-runners`

It proves where the file came from. It isn't a digital signature and doesn't show the program is free of problems.

Hashes change with every version; the list is with each release on the Releases page.

1.5.0 adds one third-party package, `regex` (regular expressions in batch rename; MIT/Apache-2.0). Source code and dependency versions are locked and available to IT. Third-party packages use permissive licenses (MIT, Apache-2.0, BSD, Zlib and the like), plus one small unmodified MPL-2.0 package, `option-ext`; there is no GPL or AGPL. The character frequency table used to guess file name encodings in old archives is documented in `crates\fm-archive\src\data\NOTICE.md` (jieba: MIT; OpenCC: Apache-2.0).

## 6. If antivirus or endpoint protection blocks it

1. Stop using it and report the version, hash, detection name and time. Don't rename, move or rewrite it to get around the block.
2. To allow it during a **trial**: test group only, this version's hashes only. Don't allow a whole folder or turn detection off.
3. **Once stable**: sign with the company's code signing certificate and allow by certificate.

We can't promise there will be no false positives.

## 7. What to check on a test PC (one week)

- Ordinary browsing, copying, renaming, undo.
- The first "This PC" search: does protection software react?
- Right-click "Show more options": does protection software react?
- Extract, compress and mount an ISO once each.
- Open the company's usual network drives; no hang when the network drops.
- Drag or paste an attachment from mail into a folder and drag a file into mail; watch protection and data loss prevention.
- Use downloads, remote connections and AI access once each (block what the company doesn't allow with firewall or policy; the program has no company-level switch).
- Display and input methods over Remote Desktop.
- Pass: no detections in a week.
