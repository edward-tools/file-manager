# Changelog

[繁體中文](CHANGELOG.md)

## 1.8.0 (2027-01-02)

- **Copy within the same server** (SFTP, FTPS, FTP): copy and paste, drag while holding `Ctrl`, or "Copy to other pane" in dual pane; files and folders both work. On recent OpenSSH the server does the copying itself; on other servers the data is read and written back as it goes, with no temporary file on your PC. You're asked about name conflicts, and an old file is replaced only once the new one is complete.
- **Search remote subfolders**: type in the search box, then press `Enter` or "Search subfolders". Results appear as they are found and can be downloaded, renamed, deleted or shown in their folder. Searching doesn't use up transfer slots.
- **Folder sizes on servers**: right-click a folder and choose "Calculate size". The result goes in the Size column, and you can stop part-way.

**Please note**

- Remote search looks at names only, not file contents.
- FTP servers that allow only one connection can't copy within the server; the screen says so.
- Files still can't go straight from one server to another: download first, then upload.

## 1.7.2 (2027-01-02)

- **Open a terminal in a remote folder** (SFTP): right-click a folder or empty space and choose "Open in Terminal". It connects with the `ssh` built into Windows and starts in that folder. You type the password in the terminal yourself; File Manager never hands a saved password to another program.
- **Preview remote pictures and text directly** (SFTP, FTPS, FTP): press Space, no download needed. Pictures up to 20 MB show automatically, larger ones after you press "Fetch and show"; only the first 256 KB of a text file is fetched; PDF, Office, audio, video and archives are not fetched and show only size and time. The content stays in memory.

**Please note**

- FTP and FTPS servers have no terminal to connect to, so the menu item isn't there. Windows `ssh` can't read PuTTY (PPK) keys; convert them to OpenSSH format first.
- On a Windows server the terminal starts in the home folder.

## 1.7.1 (2027-01-01)

- This PC (Details view) now shows how full each drive is, free and total space, format and disk model; every column sorts.
- Select a drive on This PC and press Space: model, SSD or HDD, connection, capacity, other drive letters on the same disk, and the health Windows reports.
- Hover over a drive in the sidebar to see free and total space.
- Archives and disc or disk images downloaded from a server (SFTP, FTPS, FTP) are marked as from the internet, and so is what you extract from them. A notice only; nothing is blocked.

## 1.7.0 (2027-01-01)

**Finding things**

- File contents search now finds words inside PDF files: it shows the page number, and with the preview open a click goes to that page (on the development PC, a 300-page PDF takes about 0.45 s). Scanned PDFs are pictures with no text, so nothing is found in them; the screen says how many there were.
- Command search (Ctrl+Shift+P): type to find a command, a pinned folder or a tab, with shortcuts shown.

**The file list**

- New columns: date created, date taken, dimensions and video length; drag to reorder, remembered per folder. Cloud files that aren't downloaded and remote files aren't read (on the development PC, 1,000 photos take about 0.35 s).
- Ctrl+mouse wheel changes the view size: details, list, thumbnails from small to large.
- Invert selection and select the same type.
- Synced browsing in dual pane: open a subfolder or go up in one pane and the other follows (off by default; nothing is created).
- When only a few files in a folder change, only those are updated instead of reading the whole folder again (about 8% less processor time).

**Custom right-click commands**

- Run your own program or script (`.exe`, `.com`, `.bat`, `.cmd`, `.ps1`) on the selected files; add them in Settings. File names are passed as they are, with normal privileges. AI cannot see, add or run them.

**For AI**

- Disk space can be compared with last time: which folders are new or bigger. The record holds only folder paths, sizes, file counts and time, and can be cleared in the AI access window (on the development PC, 100,000 files take about 1 s).
- AI can ask for just a few fields.
- The tool descriptions AI reads are shorter: 36% in Chinese, 46% in English.

**Other**

- "Language" in the Help menu is now called "Settings".

## 1.6.0 (2027-01-01)

**Works with Task Manager TM** (needs TM 1.3.0 or later; without it nothing looks different)

- When a file is in use there is a "See who in Task Manager TM" button: next to the message when deleting, renaming and so on didn't work, under the in-place rename hint, and on each row of "What's using this file".
- TM can "Open folder in File Manager FM" with the file selected. It only selects; nothing is opened or run.
- Installed versions don't need to be open first; portable versions are found only while running.

**For AI**

- One OK for a whole plan: several steps are shown in one table and run in order after you press OK. You can untick steps (the table is worked out again and says what each file will be called), stop halfway, and a failed step stops the plan. If things later differ from the table it stops to ask instead of overwriting or renaming on its own. Remote delete and overwrite are not put in plans.
- Disk space and folder summaries: just ask what is filling your drive.
- Undo what AI did itself (only after you press OK).
- For longer jobs AI can wait and answer when the job is done (in a test, compressing 4.8 GB took 2 status checks instead of 74).
- Two ready-made requests: drive full and a file that won't delete (in Claude Code type `/mcp__fm__disk_full` or `/mcp__fm__cannot_delete`).
- The activity log records time and a shared id (when AI supplies one, the actions of one job form a group); TM 1.3 reads it read-only and shows them on its timeline.

Plans and undo use the "Propose renames, moves, deletions" box (off by default).

## 1.5.2 (2027-01-01)

This release is about safety notices. The notices **only inform you: nothing is blocked, locked or deleted, there is no switch, and they don't replace antivirus**. Windows itself may still warn about or block a file marked as coming from the internet when you open it.

**Security fix**

- In 1.5.1 and earlier, the portable version could load a fake DLL of the same name placed beside the program. This version fixes it. Keep the portable version in a folder of its own, and update to this version.

**New**

- Programs and shortcuts posing as documents or pictures are marked next to their names, as are characters that reverse the reading order.
- Press Space on a shortcut to see its target and arguments; those that run a command, hide a lot of blank space or are unusually long get a "Caution" line.
- Programs, scripts, installers and shortcuts downloaded over SFTP, FTPS or FTP get the "from the internet" mark. Documents, pictures and archives don't, and programs extracted from an archive fetched from a server have no mark; FAT32 and exFAT can't store it.
- FTP connections are marked "Unsecured"; FTP/FTPS connections without a user are marked "Anonymous".
- You are told when AI uploads through a connection for the first time, or uploads 20 or more files within a minute.
- When an archive item tries to write outside the destination, the result report adds a warning (the item was never extracted).
- A notice appears when another program changes many file names in the local folder you are viewing to an unfamiliar extension (conversions to common formats such as webp or mp4 don't count). It watches only the folder in view and isn't ransomware protection; it also appears when you use another program to change files to an uncommon extension.

## 1.5.1 (2026-12-31)

**Faster**

- Extracting many small files, moving many files within one disk and sending things to the Recycle Bin are much faster (in our test, extracting 5,000 small files went from 32.8 s to 5.6 s, and moving 2,000 files within one disk from 21.8 s to 1.6 s).
- Batch rename opens quickly with thousands of files, and a long download list is much smoother.

**Improved**

- Sorting by date modified mixes folders and files by time (sorting by name, type or size still puts folders first).
- In a very short window the panels at the bottom fold into one line each; choose Show more to open one.
- The status bar shows what is paused and how many are queued; when closing with paused jobs you can choose "Resume and finish".
- Ctrl+P (Go to) now finds Desktop, Downloads and the other Quick access places.
- "Add to shelf" is always on the first level of the right-click menu.
- Largest files shows which subfolder each one is in; a failed download keeps its file name, and 404 says the server doesn't have the file.

**Security**

- While you browse, shortcuts, `.url` files and custom folder icons that point to another computer are no longer read on their own; a plain icon is shown. Icons on the same server as the file, network drives with a drive letter and servers currently connected under Network locations work as before.

**Note**

- When many files are sent to the Recycle Bin, the operation log is written after each batch of up to 50. If the program crashes midway, up to 50 items can be missing from the operation log; look for them in the Recycle Bin.

## 1.5.0 (2026-12-31)

**New**

- Reopen a closed tab (Ctrl+Shift+T or the tab menu); hold a dragged file over a folder to open it; Ctrl+P goes to tabs, pinned and recent folders, remote connections and drives.
- Search inside files: text, Word, Excel and PowerPoint (not PDF).
- Batch rename can add dates (modified or date taken), use regular expressions, edit the whole list and save presets.
- Find the largest files; after folder sizes are calculated, the Size column shows bars.
- Shelf: collect files over several visits, then copy, move or compress them together.
- Copies, moves and remote transfers can be paused and resumed; copies to the same disk wait their turn.
- Right-click a remote file and choose Edit; after saving you're asked whether to upload it back.
- Downloads: start times and time ranges, extract when done, speed limit, how many at once, folders by type, paste many addresses, change the address, paste a cookie for files behind a sign-in, completion notification, drag links from a browser, SHA-256 check, a hint when a file address is copied.
- AI can propose renaming, moving and recycling local files and ask to download an address; nothing happens until you press OK (off by default). What AI did is logged.

**Changed**

- AI writing into a Windows Startup folder used to be refused; now a window opens and it's written only if you choose "Allow once" (asked every time). File Manager's settings folder, its program folder and `%LOCALAPPDATA%\Programs` are still refused.

**Limitations**

- In file contents search all words must be on one line; PDF isn't searched; the Word preview doesn't jump to the paragraph.
- Scheduled downloads need File Manager open; "Several URLs" downloads send no cookie.

## 1.4.3 (2026-12-31)

The security fixes in this version come from an external security review. **Reported by Edward.dw.Hsieh**. Thank you.

**New**

- **English interface**: choose English or Traditional Chinese during setup and change it any time under Help > Language; the portable version asks on first start. The user guide, the notes and replies for AI tools are also in English. Silent installs can add `FMLANG=en` or `FMLANG=zh`.

**Improved**

- **Copying many small files is much faster** (in our test, 5,000 files of 4 KB went from 48 s to 5.4 s, and 500 files of 1 MB from 5.5 s to 0.6 s).
- **Automatic downloads are faster on poor networks** (test setup with 200 ms delay and 2% packet loss: 8 MB from 21.7 s to 8.5 s, 64 MB from 55 s to 38 s).
- FTP servers without `MLST` are asked to list folders less often.

**Security fixes**

- A remote connection added by an AI tool now asks you before its first use (before connecting), showing host, port, user and type.
- AI tools can't write into the Windows Startup folders, File Manager's settings folder, `%LOCALAPPDATA%\Programs\` or the program's own folder.
- Clicks and keys in the first 0.8 seconds after an AI prompt appears don't count, so you can't approve by accident.
- System components that the programs need at startup are loaded only from the Windows system folder.

**Upgrading**

- You're asked for the language once; all other settings stay as they are.
- Keep the portable version in a folder of its own. If it sits directly in Downloads, AI tools can't save anything under Downloads.

## 1.4.2 (2026-12-30)

**New**

- **Folder tree in the navigation pane**: disks, pins and network locations have an arrow to expand; right-click "Expand to current folder". From the keyboard, `Shift+Tab` or `F6` moves to the pane, `→` expands, `←` collapses, `Enter` opens.
- **Recycle Bin**: at the bottom of "Local disks". See original location and date deleted, restore (undo with `Ctrl+Z`), delete permanently, empty; permanent deletion and emptying ask first. Dragging files onto it deletes them, and that can be undone.
- **Separate AI permissions**: view local files, create local files, download from remote, upload and change remote; each remote connection has "AI can use it" and "AI can only use this folder". Nothing to reset after upgrading (all on, no limits).

**Fixed**

- With short-name paths (such as `PROGRA~1`), a replace or a move across disks couldn't be undone.

**How releases are built**

- The installer and portable version are now built by GitHub's machines with a provenance attestation (see the README); every push runs the tests.

**Good to know**

- On this PC, only the Recycle Bin page and "Empty Recycle Bin" in the navigation pane delete permanently. On that page `Delete` and `Shift+Delete` both delete permanently (after asking); in other local folders `Delete` sends to the Recycle Bin and `Shift+Delete` still does nothing.
- After other programs delete or empty, press `F5` to update the Recycle Bin page.
- SFTP and FTP connections can't be expanded in this version; expansion isn't remembered after restarting.

## 1.4.1 (2026-12-30)

**New**

- **Box selection** in all four views; hold `Ctrl` to add, the list scrolls at its edges, `Esc` cancels.
- **Grouping**: right-click the empty area, "Group by" name, date modified, type or size, with collapsing.
- **Folders remember how you set them up** (view, sorting, grouping); unchanged ones follow the default. "Apply view to all folders" applies one setup everywhere. New tabs, new windows and the second pane follow the destination folder's view ("Duplicate tab" copies the current one).
- **Drag and drop with other programs**: dragging out normally copies, `Shift` moves (done by the other program; search results and Recent only copy); dragging in asks about duplicates and can be undone; mail attachments can be dragged in or pasted. Remote files can't be dragged out. Dragging in with `Shift` from a temporary folder recycles the originals once copied; if only some can be recycled it can't be undone, and the message lists which are where. Large attachments take a while and can be canceled.
- **Search subfolders**: results appear as found, can be stopped and filtered by type, date and size.
- **Path autocomplete**, and address bar arrows to jump to neighboring folders.
- **Recent**: files opened and folders visited. Stored only on this PC, encrypted; can be cleared (asks first) or turned off.
- **Map network drive**: the `+` beside "Network locations", using Windows' own dialog.
- The new buttons are reached with `Tab` and pressed with `Enter`. `Ctrl+Shift+F` still searches the whole PC.

**Improved**

- When the toolbar is narrow, the search scope folds into a drop-down, leaving more room for the address bar.

**Good to know**

- Clearing Recent doesn't clear the remembered folder views, which include folder paths (unencrypted).
- Size groups follow Windows (Empty to Gigantic); the first day of the week follows regional settings.
- If the network drops while copying to or from a network location, half a file may be left.
- Remote folders don't support subfolder search or path autocomplete, and files can't be dragged out.

**Not yet tried in a real environment**

- Mouse dragging to and from mail programs and browsers.
- "Map network drive" end to end with a real server.

Please open an issue if you run into problems.

## 1.4.0 (2026-12-30)

**New**

- **Type to jump**: click the list and type the start of a name. Characters composed with Chinese input methods show at the bottom left.
- **Tabs**: drag to reorder; right-click to duplicate, close, close others or those to the right.
- **"Sort by" and "New"** in the empty-area menu; "New" lists the document types registered on the PC.
- **List view and a "Hidden" switch** at the bottom right.
- **Eject** USB drives, external disks and memory cards from the navigation pane. It won't eject while a program is using the drive and tells you. Not offered for multi-bay enclosures.
- **Shortcuts**: `Ctrl+N` new window, `Ctrl+1` to `9` tabs, `Alt+Enter` properties; `Tab` while renaming moves to the next; double-click a column edge to fit.
- The window position is remembered. Folder shortcuts open inside File Manager.

**Improved**

- **Uploading a folder with the same name merges it**, asking about duplicate files inside.
- **Downloads**: company proxies work with your Windows account; you're told when a site returns a web page instead of a file; fixes for Chinese file names and redirects; downloads that can't resume are marked, and you're asked before pausing or canceling would throw away a lot.
- Long FTPS certificate fingerprints wrap so you can see all of them.
- Folders that keep changing no longer redraw constantly; WSL folders aren't wrongly reported as gone; selection after pasting many files is faster.

**Not yet tried in a real environment**

- Eject has been tested with simulations, not end to end with real drives and cards.
- Type to jump hasn't been tried with a real Chinese input method.

Please open an issue if you run into problems.

## 1.3.0 (2026-12-30)

First public version.

**New**

- **More previews**: PDF, Word, Excel, PowerPoint (including old .doc, .xls, .ppt), web pages, Markdown, CSV and text, without Office.
- **AI can use remote connections**: add, list, download, upload; rename, delete, move and overwrite show a prompt and happen only when you agree.
- **Uploading to servers that block renaming or deleting**: such servers upload straight to the final name; interrupted uploads can't resume, and an interrupted overwrite may leave an incomplete file.
- **Disconnect network locations** from the navigation pane menu.
- **Resizable navigation and preview panes**; double-click the edge for the original width.
- **Help button**: user guide, what's new, about. `F1` opens the guide.

**Improved**

- You can install a new version while the program is open; close and reopen to use it.

## Earlier versions (not published)

- **1.2.1**: the AI access window explains why the current folder can't be added; search says when the list isn't ready.
- **1.2.0**: compress and extract, ISO mounting, new right-click menu and "Show more options", file tools, new look with light and dark.
- **1.1.1**: "Automatic" remote connection type.
- **1.1.0**: remote connections (SFTP, FTPS, FTP, resumable), drag and drop inside the window.
- **1.0.0**: first version. Tabs, dual pane, preview, file operations and undo, PC search, downloads, AI access.
