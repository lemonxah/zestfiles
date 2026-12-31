<p align="center"><img src="images/zestfiles-logo.png" width="320" alt="ZestFiles, file browser for Linux"></p>

# zestfiles

A file browser for Wayland, written in Rust with iced. The interface is small, settings are in one text file, and the colours can come from a theme file that is generated from the wallpaper.

![A folder of pictures with the preview panel](images/zestfiles.webp)

## Features

- Icon, compact and details views, with sorting, grouping, zoom and thumbnails. Every folder can keep its own view
- Details view with folders that open in the list, sizes of folders, and columns for the details of pictures, audio and video
- [Disk usage](#disk-usage): the sizes of folders and files as a ring chart next to the list, and a list of the largest files
- [Duplicate files](#duplicate-files) in a folder and all folders inside it
- [Comparing two folders](#comparing-two-folders) in the split view, and copying what is missing on one side
- [Older versions](#older-versions) of files and folders from btrfs snapshots
- Tabs, split view, folder tree and a preview panel for text, source code, Markdown, office files, pictures, fonts, PDF files, archives and media details
- Large preview at the size of the window with zoom
- Tabs that can move to a window of their own, and folders from other programs as tabs of the open window
- Sidebar with places, bookmarks, devices, network and tags
- Copy, move, link, duplicate and delete, with progress, pause, conflict questions, undo and redo
- File commands for folders in the sidebar, the folder tree and the path bar, and for files in Recent, tag lists and search results
- Copy and move to recent targets, bookmarks and removable drives from the context menu
- Checks for free space, file size and names before copying, and stopped copies that go on where they stopped
- Trash shared with other programs, on every disk, with restore and removal of old items
- Archives: browse them like folders, extract, and create zip, 7z and tar files
- Search by name and contents in a folder, the home folder or all local disks, with regular expressions and filters for type, name ending, size and date
- Search in the text of PDF and office files, and saved searches in the sidebar
- Renaming many files at once: replace text, insert, remove, number, date, change case and templates, with the date of photos and the tags of music
- Drag and drop, also of links and pictures from web browsers, and a clipboard shared with other programs
- Drives: mount, unmount, eject and unlock encrypted disks. Disk images can be mounted too
- Network: SMB, SFTP, NFS, FTP, FTPS and WebDAV servers, and phones with MTP
- Properties with permissions, owner, group and checksums (MD5, SHA-1, SHA-256, BLAKE3)
- Files of root and other users can be changed [as administrator](#changes-as-administrator), with the password for each task
- Own commands in the context menu, with import from Thunar
- Tags with own names and colours, new files from templates, and git status in lists
- Launchers (`.desktop`) with their name and icon, and web links (`.url`)
- Colours, icons and own pictures for folders
- Setting a picture as wallpaper
- Every dialog, the sidebar, toolbar, path bar and tabs can be used by keyboard. Shortcuts for every command can be changed
- File dialogs of other programs through xdg-desktop-portal, and a file chooser for scripts
- Settings, themes and icon themes are read again when their files change

## Install

Packages for 64-bit Intel and AMD are attached to each [release](https://github.com/lemonxah/zestfiles/releases).

| System | How |
| --- | --- |
| Arch | `zestfiles` in the AUR, or `makepkg -si` in `pkg/arch/zestfiles-git` for the latest code |
| Debian 12, Ubuntu 22.04 and newer | `sudo apt install ./zestfiles_*-debian12_amd64.deb` |
| Debian 13, Ubuntu 24.04 and newer | `sudo apt install ./zestfiles_*-debian13_amd64.deb` |
| Ubuntu 24.04 and 26.04, with updates | `sudo add-apt-repository ppa:lemonxah/tools && sudo apt install zestfiles` |
| Fedora | `sudo dnf install ./zestfiles-*.rpm` |
| Nix | `nix profile install github:lemonxah/zestfiles` |
| Other systems | The AppImage: make it executable and run it |
| Without a package manager | Unpack `zestfiles-*-linux-x86_64.tar.xz` and run `./install.sh`, which installs into `~/.local` |

The packages contain the files for ["Show in folder"](#default-file-browser) and for the [file dialogs of other programs](#file-dialogs-of-other-programs). Which program other programs use for these, and which one opens folders, is chosen in the preferences, under Behaviour. The AppImage has no menu entry, so it cannot be the default file browser.

To change from `just install` to a package, run `just uninstall` first. Settings are kept.

fish and bash (with the package bash-completion) find their completions by themselves. For zsh, add this line to `~/.zshrc` after `compinit`. For a build in `~/.local`, the file is `~/.local/share/zestfiles/zestfiles.zsh`:

```sh
source /usr/share/zestfiles/zestfiles.zsh
```

### From source

This needs Rust 1.97 or newer, a C compiler and [just](https://github.com/casey/just).

```sh
just install
```

This builds the program and installs it into `~/.local`. It adds the program, the desktop file, the icon and completions for bash, zsh and fish.

| Command | What it does |
| --- | --- |
| `just install` | Build and install into `~/.local` |
| `sudo just prefix=/usr/local install` | Install for all users |
| `just prefix=/usr destdir=pkg install` | Put the files into the folder `pkg` to make a package |
| `just install-service` | Open zestfiles for "Show in folder" of other programs |
| `just install-portal` | Show the [file dialogs of other programs](#file-dialogs-of-other-programs) |
| `just uninstall` | Remove the installed files. Settings and folder icons are kept |

Use the same `prefix` for all of them. `PREFIX` and `DESTDIR` in the environment do the same.

### Programs it uses

zestfiles starts other programs for some tasks. Without them only that task is missing.

| Program | Arch package | Ubuntu package | Used for |
| --- | --- | --- | --- |
| `bsdtar` | libarchive | libarchive-tools | Archives and ISO files |
| `7z` | 7zip | 7zip | 7z archives and passwords |
| `unrar` | unrar | unrar | RAR archives |
| `gio` | glib2, gvfs | libglib2.0-bin, gvfs | Network addresses and phones |
| `udisksctl`, `lsblk` | udisks2, util-linux | udisks2, util-linux | Drives and disk images |
| `eject` | util-linux | eject | Opening the tray of a disc drive |
| `mount`, `umount`, `fusermount3` | util-linux, fuse3 | mount, fuse3 | Network folders that gvfs did not mount |
| `pdftoppm`, `pdfinfo` | poppler | poppler-utils | Thumbnails and details of PDF files |
| `pdftotext` | poppler | poppler-utils | Searching in PDF files |
| `plocate` | plocate | plocate | Faster searches for names on all disks |
| `rsvg-convert` | librsvg | librsvg2-bin | Thumbnails of SVG files |
| `ffprobe` | ffmpeg | ffmpeg | Details of audio and video, renaming music by its tags |
| `git` | git | git | Git status |
| `pkexec` | polkit | pkexec, or policykit-1 on Ubuntu 22.04 | Changes as administrator |
| `zesthue`, `awww`, `swww` or `hyprctl` | awww, hyprland with hyprpaper | not packaged | Setting the wallpaper |
| `curl` | curl | curl | Saving the file of a dropped link or picture |
| `avahi-browse` | avahi | avahi-utils | Finding servers on the local network |
| `gsettings` | glib2 | libglib2.0-bin | Name of the system icon theme |
| `xdg-open` | xdg-utils | xdg-utils | Web links when no default web browser is set |

Thumbnails of PNG, JPEG, GIF, WebP, BMP, ICO, TIFF, QOI, TGA and PNM pictures and of TTF, OTF and TTC fonts are built in. For other types, such as video, the `.thumbnailer` files of installed programs are used, for example those of ffmpegthumbnailer. A program that makes a thumbnail is stopped after 20 seconds, one that reads the details of a file after 10. Both get at most 4 GiB of memory. Thumbnails are stored in `~/.cache/thumbnails`, which other programs share.

## Use

```
Usage: zestfiles [OPTIONS] [LOCATION]...

Opens a window with one tab for each location. A location is a folder, a file
to show in its folder, a file:// address, a network address such as
smb://server/share, or one of trash:, recent:, network:, tag:NAME,
largest:/FOLDER and duplicates:/FOLDER.

Options:
  -n, --new-window       Always open a window, without the last tabs
  -s, --select PATH      Open the folder of PATH and select it
  -p, --properties PATH  Show the properties of PATH
      --choose           Choose a file, see zestfiles --choose --help
      --service          Answer org.freedesktop.FileManager1 on the session bus
      --portal           Show the file dialogs of other programs, for the portal
  -h, --help             Print this text
  -V, --version          Print the version
```

`--select` and `--properties` can be given more than once. Use `--` before a name that starts with `-`. The exit code is 2 when an option is wrong. A call opens a new window. With `open-folders-in = "tab"`, a call with a location adds tabs to the window that was used last instead. `--new-window` always opens a window.

The location bar takes the same locations. `Ctrl+L` starts editing it, and it completes folder names.

### Mouse

| Action | Result |
| --- | --- |
| Double click | Open. A single click with `single-click = true` |
| Middle click on a folder | Open in a new tab, or in a new window with `middle-click-opens-tab = false` |
| Middle click on Back, Forward, Up or Home in the toolbar | Open the target in a new tab behind the present one, or in a new window with `middle-click-opens-tab = false` |
| Right click | Context menu, also while another one is open |
| Drag a bookmark in the sidebar | Put the bookmarks in another order. `Escape` cancels |
| Drop a folder between two bookmarks | Add a bookmark at that place, or move the bookmark of the folder there |
| Drag on empty space | Select items inside the frame. In the details view, the part of a row beside the icon and the name counts as empty space when the row is not selected |
| Click on the arrow before a folder | Show or hide its contents below it in the details view |
| Drag a column header | Move the column. `Escape` cancels. A click sorts, and dragging the line between two headers changes the width |
| Rest on a shortened name | Show the whole name. This also works for the values of the columns |
| `Ctrl` click, `Shift` click | Add one item, add everything up to the item |
| `Ctrl` and wheel, `Ctrl` and touchpad scrolling | Zoom |
| Middle click on a tab, drag a tab | Close the tab, put the tabs in another order |
| Wheel or touchpad scrolling on the tabs | Scroll the tabs when they do not fit |
| Back and forward buttons | Back and forward |
| Right click or long press on Back or Forward in the toolbar | List of the visited places. A click opens one and keeps the others |

Dropping files moves them on the same disk and copies them to another disk or the network. Hold `Shift` to move, `Ctrl` to copy, and `Ctrl+Shift` or `Alt` to link. With `ask-on-drop = true`, a menu asks when no key is held. Holding files over a tab shows it, and resting on a folder for a second opens it. `Escape` cancels. Files that another program offers only as copies are never moved. Nothing can be dropped while a dialog is open.

### Copying and moving

Before anything is written, the target is checked:

- When the free space is too small, a question shows how much is needed and how much is free. Moves on the same file system and copies on the same btrfs or XFS file system need no space. For extracting, the sizes in the list of the archive are added up. For creating an archive, the sizes of the files are added up, although a compressed archive can be smaller
- Files of 4 GiB and more are listed when the target is FAT32, and can be left out. An archive with such a file is not extracted there
- Names that FAT, exFAT or NTFS do not allow can be changed one by one, or all at once with "Do this for all"

A question about a conflict, a failure, a program that is to be started, a file that is to be replaced by saving, or old items in the trash takes no answer in the first 0.4 seconds, so that a key or a click meant for something else does not answer it.

Items on a drive without a trash can be deleted permanently instead. The question appears before the task starts and only its button confirms it, not `Enter` or a held `Delete` key. When the drive has a usable trash by then, the items go there.

When a name is taken, a question offers to replace the existing item, to keep both, to skip the new one, and to merge two folders. Replaced items go to the trash, and Undo brings them back. On a drive without a usable trash, such as a server, they are removed for good, and the question says which of the two happens. With `trash-replaced = false` they are always removed. Items that the same task has just put there are replaced only after a question of their own, also after "Do this for all". An item that another program put there while the new one was copied is not replaced, and the task reports it.

Moving to another drive removes the original after its copy is complete and written to the drive.

Tasks that write to the same hard disk or removable drive run one after another, also those of other windows, see `one-at-a-time`. "Start now" in the task list starts a waiting task at once. A task that is paused or waits for an answer does not hold up the others.

At the end of copying, extracting or compressing to a removable or network drive the task shows "Writing to the drive" until all data is on the drive. Cancelling this leaves the files in place, but the drive has to be ejected before it is removed.

A folder copy that is cancelled after 100 items or 32 MiB can be kept. "Continue" then copies what is missing. Copying the folder again and choosing Merge does the same, because files with the same size and modification time are not copied again. "Retry" repeats items that failed.

Unfinished copies have hidden names that end in `.zestfiles-part`, and folders that are being replaced have names that end in `.zestfiles-old`. If the program was killed, they are offered for removal when their folder is opened, and a replaced folder without a replacement is offered for restoring. Items that swap their names in a bulk rename have names that end in `.zestfiles-renamed` for a moment. They are offered for restoring too, never for removal.

When the window is closed while tasks run, they can be stopped or go on in a small window. The small window closes when all tasks are finished, and "Show files" makes it a normal window again. Folders from other programs do not open in it. Extracting items to open, copy or drag them stops with the window without a question, because the extracted copies are removed then. The file chooser has no small window, see [File chooser](#file-chooser).

### Links and pictures from a browser

A link that is dropped on a folder opens a question:

| Answer | Result |
| --- | --- |
| Save the file | `curl` downloads the address into the folder. Only offered when `curl` is installed |
| Save a link | Writes a `.url` file with the address, see [Opening files](#opening-files) |
| Cancel | Nothing is written |

A picture that is dragged out of a page is written to the folder without a question. Chromium sends the file itself. Firefox sends a converted copy and the address of the file, so `curl` downloads the file. When that fails, or the answer is not a picture, the copy is saved and a message gives the reason. A copy can have up to 64 MiB. Dropped text is written to `Dropped text.txt`. Read-only folders, archives, the trash and lists such as Recent and search results take none of these.

A download is a task like copying, with progress, pause and cancel. It waits for other tasks on the same disk, and the free space and the largest file size of the target are checked when the server tells the size. "Retry" starts a failed download again from the beginning. A server that sends nothing for a minute ends it, for a picture 15 seconds.

Only `http` and `https` addresses are taken, also after a redirect. The name of the file comes from the server or the address, without folders, control characters and leading dots. A file that exists is not replaced, the new one gets a number. Saved files are not opened and not made executable. `curl` runs without the cookies of the browser and without its own settings file, so a file behind a login cannot be saved this way.

### Views

The "View" menu sets the view of the open folder, which is remembered for that folder with `remember-folders = true`. The last entries work on more than one folder:

| Entry | Result |
| --- | --- |
| Use as default view | Folders without a view of their own use this view |
| Use this view for all folders | The same, and the remembered views of all folders are removed |
| Forget the views of all folders | The remembered views are removed, and all folders use the default view |

The message that appears after the last two has an "Undo" button.

### Preview

`F11` shows the preview panel next to the list, with a picture or the contents of the selected file and its details. `Shift+Space` shows the same file in the [large preview](#large-preview).

- Source code has colours for comments, keywords, texts and names. The language comes from the name of the file or its first line
- Markdown files are shown with headings, lists, tables and code blocks. Pictures appear as their description, and links cannot be clicked. `format-markdown = false` shows the source
- Of docx, odt, xlsx, ods, pptx and odp files, the headings, text, lists and tables are shown, without pictures, colours and page layout. Each slide starts with its number, and speaker notes are left out. Sheets show the stored results of formulas
- Fonts (ttf, otf, ttc) show a sample with their letters, and their family, style, version and designer
- Text stops after 64 KiB, documents after 600 parts, and tables after 100 rows and 20 columns. "Only the beginning is shown" appears then

### Large preview

`Shift+Space` shows the selected file at the size of the window: pictures, the first page of PDF files, stills of videos, font samples, text, documents, media details, and lists of archives and folders. When several files are selected, it goes through those.

| Key or action | Result |
| --- | --- |
| Arrow keys | Next and previous file |
| `Enter` | Open the file |
| `Escape`, `Space`, `Shift+Space` | Close |
| `+`, `-`, wheel, `Ctrl` and touchpad scrolling | Zoom |
| `0`, `1`, double click | Fit into the window, full size |
| Drag, touchpad scrolling | Move a zoomed picture |
| `PageUp`, `PageDown`, `Home`, `End` | Scroll text and lists |

Pictures larger than 4096 pixels are scaled down, pages and stills larger than 3072 pixels too. Pictures of more than 512 MiB in memory cannot be shown. The programs are those for [thumbnails](#programs-it-uses). Text and documents stop at the limits of the [preview](#preview), archives after 200 and folders after 100 items. Files on network folders are read also without `remote-thumbnails`. For files in an archive, the sizes under [Archives](#archives) apply.

### Folders in the details view

The arrow before a folder shows its contents below it, at any depth. Every level is sorted and filtered like the list, and the filter keeps the folders of the items it finds. Selecting, dragging, renaming, deleting and all other commands work across the levels. When a folder and items inside it are selected, copying, moving, deleting and dragging use the folder only.

- Dropping on a file inside a folder puts the files into that folder. New items and pasted files go to the folder of the tab
- Grouping, and the numbers in the status bar, use the items of the first level only
- The open folders are forgotten when the tab goes to another folder. Renaming the folder of the tab, or a folder above it, in zestfiles keeps them open. Search results, archives, the trash, recent files and tags have no levels

### Folder sizes

With `folder-sizes = "size"`, the size column shows the size of everything inside a folder, and sorting by size uses it. The sizes are added up in the background, two folders at a time, when the size column is shown or the folder is sorted by size. "…" stands for a folder that is not done. Leaving the folder stops the work.

- Links are not followed, and links to folders have no size. A file with several hard links counts once
- Other file systems and btrfs subvolumes inside a folder are not counted. Folders that cannot be read count as empty
- Folders on the network and below an automount have no size
- In an archive, the sizes and the numbers of items come from its list of contents
- A change deep inside a folder is seen after a reload (`F5`), after a file operation in the same window, or when the folder is opened again after a minute

### Disk usage

`Ctrl+4` shows what takes up space in the open folder: a ring chart, and next to it the list of the folder with the largest items first. The same command closes it. It is also in the "View" menu, in the menus of folders, drives and bookmarks, and behind the free space in the status bar. `disk-usage` puts a button into the [toolbar](#interface).

The inner ring of the chart is the open folder, and each ring outside shows the contents of the folder below it. The eight largest items have a colour of their own, which the bars in the list share. Parts that are too small for the chart are put together in a grey part.

| Action | Result |
| --- | --- |
| Rest on a part of the chart | Its name, size, percentage and number of files appear below the chart |
| Click on a folder in the chart | Open it. The files are not counted again |
| Click on a file in the chart | Select it, in its own folder |
| Click on the centre | Go to the folder above |
| Middle click on a folder in the chart | Open it in a new tab |
| Right click | Context menu |
| "Largest files" | List the 500 largest files of the folder and all folders inside it |
| `F5` | Count the open folder again |

Selecting, deleting, moving, dragging and all other commands work in both lists. After a file operation in the same window, and after changes of other programs in the open folder, only the changed folders are read again. `largest:/FOLDER` as an address opens the list of the largest files.

- Sizes are the space on the disk, which can differ from the length of a file: less for files with holes, more for small files. The space of the folders themselves is not added
- Data that btrfs or XFS shares between copies and snapshots counts for every file, and compression by the file system is not subtracted
- A file with several hard links counts once, at the place where it is found first. Links are not followed
- Other drives, network folders and btrfs subvolumes that are not mounted are not counted. The number of them is shown below the chart, and the list shows "Not counted" for them and for folders with nothing else inside. Opening such a folder counts it
- Folders that cannot be read show "No access", and their number is shown below the chart
- Hidden files are counted and listed, whatever `show-hidden` says
- In a folder with more than 400,000 files, files below 1 MiB are counted but not listed one by one in the chart
- Not available in archives, the trash, Recent, tag lists, search results and file dialogs

### Duplicate files

"Find duplicate files" lists the files that have the same contents, in the open folder and all folders inside it. The command is in the "View" menu, in the menus of folders, drives and bookmarks, and in the bar above the [disk usage](#disk-usage). `duplicates:/FOLDER` as an address opens the list too. `find-duplicates` can get a shortcut.

The copies of a file are one group. Its header shows the size of one copy and the space that is free when only one of them is left. The files with the most space to free come first. Sorting by another column puts the groups into that order, and the filter keeps the whole group of a file that matches.

| Button | Result |
| --- | --- |
| "Select older copies" | Select all but the newest file of each group |
| "Select newer copies" | Select all but the oldest file of each group |
| `F5` | Search again |

Nothing is deleted by the search. The selected files are deleted, moved and tagged like in every other list. A text in the bar tells when every copy of a file is selected.

- Files of the same size are compared by a checksum (BLAKE3) of their first 64 KiB, and then of their whole contents. Names and dates do not matter
- Hidden files and folders are left out unless `show-hidden` is on. The trash is always left out
- Empty files, links and further names of the same file (hard links) do not count as copies
- Other drives, network folders and btrfs subvolumes that are not mounted are left out, like in the disk usage. Opening such a folder and searching there works
- Copies that share their data on btrfs or XFS are listed, although deleting them frees no space
- Files that cannot be read are left out, and their number is shown in the bar
- After changes, the listed files are checked by their size and modification time, and those that are gone or different leave the list. New copies appear when the search runs again
- Leaving the list stops a search that is not done. A list that is done is kept until the tab closes or shows the duplicates of another folder

### Comparing two folders

"Compare both sides" in the "View" menu compares the folders of the split view with all folders inside them. With two folders selected, "Compare the two folders" in their menu opens them side by side and compares them. `compare-sides` can get a shortcut, and ends the comparison when it is used again.

| Mark | Meaning |
| --- | --- |
| `+` | Only on this side |
| `N` | Newer than on the other side |
| `O` | Older than on the other side |
| `≠` | Different, and neither side is newer |
| `…` | A folder with differences inside |

The marks take the place of the git status. The status bar says the same in words for the selected item. The bar above both sides shows the number of differences in the open folder and has these controls:

| Control | Result |
| --- | --- |
| "Only differences" | Hide the items that are the same on both sides |
| "Replace older files" | The copy buttons also replace files that are older on the other side |
| "Copy to left", "Copy to right" | Copy what is missing on that side, in the open folder and all folders inside it |
| `F5` | Compare again |

Opening a folder on one side opens the same folder on the other side, if it exists there. Leaving the compared folders or closing the split view ends the comparison.

- Files of different sizes are different. Files of the same size and time are taken as the same, and times that differ by less than two seconds count as equal. Files of the same size with different times are compared by their contents
- Links are compared by their target, not by the file behind it. Permissions, owners and tags are not compared
- A folder that exists on one side only counts as one difference
- Hidden files are left out unless `show-hidden` is on
- Nothing is deleted. Replaced files go to the trash like in every other copy, and Undo brings them back
- Files marked with `≠` are not copied by the buttons
- Changes made by zestfiles in these folders are seen at once, those of other programs in the shown folders too. Changes of other programs in other folders are seen after `F5`
- Folders inside each other, and folders in an archive or in the trash cannot be compared

### Older versions

"Older versions" in the menu of a file or folder lists its versions in the snapshots of the btrfs file system. In the menu of the background it lists those of the open folder. The entry is shown only for folders on btrfs. `older-versions` can get a shortcut.

| Button | Result |
| --- | --- |
| "Open", double click | Open the old file, or show the old folder in the window |
| "Show in folder" | Show the item in the snapshot |
| "Restore", `Enter` | Copy the version to the original folder. When the item still exists, a question offers to replace it or to keep both |

A replaced item goes to the trash, and Undo brings it back.

- Snapshots are found by asking the file system, so their names and folders do not matter. Those of snapper, btrbk and `btrfs subvolume snapshot` are found
- Only snapshots below a mounted subvolume are found. Timeshift mounts its snapshots only while it runs
- Snapshots in folders that you may not read are not listed, and the dialog tells how many folders that are. snapper makes its folder readable with `ALLOW_USERS` and `SYNC_ACL`
- A version of a file that is the same in several snapshots is listed once, with the newest of them. Versions are told apart by size and modification time. Folders are listed for every snapshot
- A file that was deleted or renamed is found by opening an older version of its folder
- A subvolume as a whole can be opened, but not restored

zestfiles does not make or delete snapshots.

### Media columns

The columns `dimensions`, `duration`, `taken`, `artist`, `title` and `album` are chosen in the menu of the column header. The files are read in the background for the rows on the screen, or for up to 5000 more files when the folder is sorted by one of these columns. With `remote-thumbnails = false` the files on network folders are not read. The size of common pictures and the date in their EXIF data are read without another program, everything else needs `ffprobe`. Files in an archive show none of these details.

New sizes and details change the order of the rows only after the pointer and the keyboard rest for about a second.

### Folder icons

"Change icon" in the menu of a folder offers the folder colours of the icon theme, its other folder icons, a filter for all icons of the theme, which lists up to 300, and an own picture. "Reset" shows the standard icon again. Folders in an archive or in the trash cannot get an icon.

The choice belongs to the path. It is kept when zestfiles renames or moves the folder or a folder above it, but not when another program does. Own pictures are copied at up to 512 pixels, so the original can be deleted. An `Icon` entry in the `.directory` file of a folder is shown too when nothing else was chosen. zestfiles does not write these files, and does not read them on network folders with `remote-thumbnails = false`.

### Wallpaper

"Set as wallpaper" in the menu of a picture runs `wallpaper-command`. `{file}` in it is replaced by the path of the picture. Without `{file}` the path is added at the end. The command is not run by a shell, so quotes group words but `|` and `$` have no meaning. With `sh -c '…'` they have, and `{file}` in it is quoted for the shell. `{file}` in `fish -c '…'` is refused, pass it as an argument there, like in `fish -c 'feh --bg-fill $argv' {file}`.

When the setting is empty, these are tried in order until one works: `zesthue set`, `swww img`, `awww img`, and hyprpaper through `hyprctl` for every monitor. hyprpaper must be version 0.8 or newer. A picture in an archive or in the trash has to be extracted or restored first.

### Trash

The trash starts with the newest deletion first. In the details view it has its own columns, among them the original folder and the time of deletion. Items that were deleted on another drive are in a trash folder on that drive, and are listed while it is mounted. Items in another subvolume of the btrfs file system of the home folder go to the trash of the home folder. They are copied there, on btrfs without using more space for their contents, and then removed from their folder.

An item that is being restored or moved to the trash is left alone by "Empty trash". An item whose original folder is now a link to a place outside its drive is not restored. A trash folder of a drive that contains links in place of its own folders is not used.

With `trash-days = 30`, items that were deleted 30 days ago or earlier are removed for good. This happens in the background when a window opens, and when it gets the focus six hours or more after the last time. The first time there is something to remove, and again after the number of days was made smaller, a question says how many items that are. `Enter` answers it only when a button has the ring. "Cancel" removes nothing and the question comes again later, "Turn off" sets the option to 0. Items whose date of deletion cannot be read stay in the trash.

### Main menu

New folder, New file, Paste, Add bookmark, Open terminal here and Properties in the menu of the toolbar are for the open folder, also when items are selected. In the trash the menu has Empty trash in their place. In an archive it has Extract all here, Extract all to a folder with the name of the archive and Extract all to a chosen folder, and Properties are those of the archive.

"About Zestfiles" shows the version, the licence and the address of the project.

### Renaming

`F2` with more than one selected item opens a window that shows the old and new names. Nothing is renamed while a name is taken, is used twice or cannot be made. `Ctrl+Z` brings the old names back.

"Insert date" can use the last change, the creation, today or the date a photo was taken. "Template" makes the whole name out of text and these fields:

| Field | Value |
| --- | --- |
| `{name}`, `{ext}` | Old name without extension, old extension |
| `{n}`, `{n:3}` | Number of the item, filled up with zeros to 3 digits |
| `{date}` | Date of the last change |
| `{parent}` | Name of the folder |
| `{taken}` | Date a photo was taken |
| `{title}`, `{artist}`, `{album}` | Tags of music. `/` becomes `-` |
| `{track}`, `{track:2}` | Track number, filled up with zeros to 2 digits |

The date taken is `DateTimeOriginal` of the EXIF data, then `DateTimeDigitized` (called CreateDate by some programs), then the last change. The list says which names use one of the other dates. Photos larger than 64 MiB and photos that take longer than 10 seconds to read use the last change. EXIF data is read from JPEG, TIFF, HEIF, PNG and WebP files and from raw files that are based on TIFF.

Tags are read with `ffprobe`. A file without the tag is shown as a problem.

### File commands

Paste into folder is in the menu of a selected folder, of places, bookmarks, mounted drives and shares, and of folders in the tree and the path bar. It is grey when the clipboard is empty or the folder is read-only. The menus of folders in the tree and the path bar also have New folder, Rename folder, Move to trash and Properties. The home folder and the folders above it cannot be renamed or moved to the trash there.

Copy to and Move to list the last 5 folders used there, then the first 12 bookmarks and mounted removable drives.

New file lists the files of the templates folder, which is `~/Templates` when `user-dirs.dirs` does not name another one. The chosen one is copied. Without templates it makes an empty file.

A context menu is for the files, the folder and the tab it was opened for. It closes when one of them changes, and when a dialog appears.

A tab whose folder is deleted, or is gone after Undo or Redo, goes to the nearest folder above it that is left. When zestfiles moves the folder or a folder above it, the tab goes with it. A folder that another program deletes stays open with an error.

When a task ends, the files it made are selected in the folder that is shown. A selection that was changed since the start of the task is kept.

Copy to other pane and Move to other pane need a folder there, not a search in "Home" or "Everywhere".

In Recent, tag lists and search results, a command that changes files works when the folder of every selected file is writable. Create link and New folder with selection also need all of them to be in one folder. Compress puts the archive next to the first selected file. Remove from recent and Clear recent files change only the list, which other programs share. The files stay. Web addresses and entries that other programs marked as private are not removed.

### Opening files

- Opening more than 10 items at once asks first
- Open with also works for folders and, from the menu of the background, for the open folder. Folders in an archive have to be extracted first
- Opening a broken link shows where it points and offers to move the link to the trash
- Opening a launcher (`.desktop`) shows the command it runs and asks. This also applies with `executables = "run"`. Nothing in the file has to be marked as trusted or executable
- Opening a web link (`.url`, or `.desktop` with `Type=Link`) shows the address and asks. Only http and https addresses are opened
- With `executables = "open"`, launchers and web links are opened like other files, without running them

### Archives

Opening an archive shows its contents in the same tab. `archives` in [`[behaviour]`](#behaviour) changes this to extracting it or to starting the default application, and the context menu always has "Browse", "Extract here", "Extract to" and "Open with". In the location bar, the path of an archive with a `/` at the end shows its contents, and `/path/files.zip/docs` shows the folder `docs` in it.

| Action in an archive | Result |
| --- | --- |
| Open a file | It is extracted to a private folder in `~/.cache/zestfiles/archives` and opened from there. The copy is read-only |
| Extract here, Extract to | The selected items are extracted. Without a selection, everything is |
| Extract all here and trash the archive | Everything is extracted next to the archive, then the archive is moved to the trash. Works without a selection |
| Copy and paste, Copy to, drag | The selected items are extracted to the target. Undo moves them to the trash |
| Search | Filters the names in the shown folder |

"Extract here and trash the archive" in the context menu of one or more archives extracts like "Extract here" and then moves the archives to the trash. Each archive is moved when its own extraction has finished.

- All parts of a split archive are moved: `.part1.rar`, `.7z.001`, `.zip` with `.z01`, `.rar` with `.r00`
- An archive stays where it is when the extraction failed or was cancelled, when an item was left out, or when a removable or network drive has not written all data yet. A message names it
- Undo restores the archive and moves the extracted items to the trash
- On a drive without a trash folder a question comes before the archive is deleted permanently
- The space is free again when the trash is emptied
- It is not available as administrator, in read-only folders, and for archives in the trash or in another archive

Limits:

- Archives are read-only here. Nothing can be added, renamed or deleted in them, and items in them have no tags, bookmarks or own commands
- Copied items can be pasted when "Copy" has finished extracting them, and until the window is closed. The private folder is removed then, also when a program still shows a file from it. "Paste as link" does not work with them
- An archive whose list of contents has more than 256 MiB of text is not shown
- Text files in the mtree format, which name files of the computer, are not opened as archives
- Launchers and web links in an archive are extracted and then ask like others. Programs and scripts in an archive are not run
- With `archives = "extract"`, archives in the trash and in a read-only folder are browsed. "Extract here" is grey for them
- Items of up to 256 MiB can be dragged to other programs. For larger ones use "Extract to"
- Files of up to 8 MiB are shown in the preview and the large preview. In formats other than zip and ISO, the archive itself can have up to 64 MiB
- The password of an archive is asked once and forgotten when no tab shows the archive. Dragging to other programs works after it was entered
- Links that point out of the archive, or to an item that is not extracted with them, are left out and named in a message
- The last session keeps the folder of an archive that is itself inside an archive, not the place in it

"Compress" makes an archive of the selected items. A password for a zip or 7z file has to be typed twice.

### Disk images

"Mount" in the context menu of an `.iso` or `.img` file attaches it read-only with `udisksctl` and opens its first volume. It is shown under Devices until it is ejected there. An `.iso` file can also be browsed as an archive, which needs no mounting.

### Search

`Ctrl+F` opens the search bar. The results are shown while you type.

| Item | What it does |
| --- | --- |
| Text | All words must be in the name. `*`, `?`, `[abc]` and `{a,b}` match whole names |
| "This folder", "Home", "Everywhere" | Where to search. "Everywhere" means all mounted local disks. Without a folder, as in Recent or Trash, the search starts with "Home". In an archive, `Ctrl+F` filters the names in the shown folder |
| "Contents" | Search for lines with all words in text, PDF and office files (docx, xlsx, pptx, odt, ods, odp). A second field limits the names |
| "Subfolders" | Search below the folder too |
| "Filters" | Match case, regular expression, hidden files, kind, time of change and size |
| "Name endings" in Kind | Own list of endings, such as `jpg, png, tar.gz` |
| "Between dates" in Changed | First and last day, such as `2026-05-31`, `2026-05` or `2026`. Either can be empty |
| Bookmark button | Save the search under a name |

Saved searches are below the bookmarks in the sidebar. A click searches again. The context menu renames and removes them. To change one, open it, change it and save it with the same name.

With "Everywhere", names come from the database of plocate when it can be read. It has no files that are newer than its last update, and the search bar shows that time. "Read the disks" searches without it. Disks that are missing in the database are read. Searches for contents, for regular expressions and with filters alone always read the disks.

Results follow files that are renamed, moved or deleted. "Show in folder" in the context menu of a result opens its folder.

### Shortcuts

The names in the first column are used in `[keys]`.

| Command | Title | Keys |
| --- | --- | --- |
| `open` | Open | `Enter` |
| `open-in-new-tab` | Open in new tab | `Ctrl+Enter` |
| `open-in-new-window` | Open in new window | `Shift+Enter` |
| `open-in-other-pane` | Open in other pane | |
| `open-with` | Open with | |
| `open-terminal` | Open terminal here | `F4` |
| `back` | Back | `Alt+Left`, `Backspace` |
| `forward` | Forward | `Alt+Right` |
| `up` | Parent folder | `Alt+Up` |
| `home` | Home | `Alt+Home` |
| `reload` | Reload | `F5`, `Ctrl+R` |
| `edit-location` | Edit location | `Ctrl+L`, `Alt+D` |
| `search` | Search | `Ctrl+F` |
| `save-search` | Save this search | |
| `filter` | Filter | `Ctrl+I`, `/` |
| `new-tab` | New tab | `Ctrl+T` |
| `close-tab` | Close tab | `Ctrl+W` |
| `reopen-tab` | Reopen closed tab | `Ctrl+Shift+T` |
| `next-tab` | Next tab | `Ctrl+Tab`, `Ctrl+PageDown` |
| `previous-tab` | Previous tab | `Ctrl+Shift+Tab`, `Ctrl+PageUp` |
| `tab-one` | Go to tab 1 | `Alt+1` |
| `tab-two` | Go to tab 2 | `Alt+2` |
| `tab-three` | Go to tab 3 | `Alt+3` |
| `tab-four` | Go to tab 4 | `Alt+4` |
| `tab-five` | Go to tab 5 | `Alt+5` |
| `tab-six` | Go to tab 6 | `Alt+6` |
| `tab-seven` | Go to tab 7 | `Alt+7` |
| `tab-eight` | Go to tab 8 | `Alt+8` |
| `tab-nine` | Go to tab 9 | `Alt+9` |
| `move-tab-left` | Move tab left | `Ctrl+Shift+PageUp` |
| `move-tab-right` | Move tab right | `Ctrl+Shift+PageDown` |
| `move-tab-to-window` | Move tab to new window | |
| `new-window` | New window | `Ctrl+N` |
| `close-window` | Close window | `Ctrl+Q` |
| `compare-sides` | Compare both sides | |
| `copy-missing-left` | Copy missing files to the left | |
| `copy-missing-right` | Copy missing files to the right | |
| `split-view` | Split view | `F3` |
| `other-pane` | Switch pane | `F6` |
| `move-split-left` | Move the split left | `Ctrl+Alt+Left` |
| `move-split-right` | Move the split right | `Ctrl+Alt+Right` |
| `narrow-sidebar` | Make the sidebar narrower | `Alt+Shift+Left` |
| `widen-sidebar` | Make the sidebar wider | `Alt+Shift+Right` |
| `widen-preview` | Make the preview wider | `Ctrl+Alt+Shift+Left` |
| `narrow-preview` | Make the preview narrower | `Ctrl+Alt+Shift+Right` |
| `next-area` | Next area of the window | `F8` |
| `previous-area` | Previous area of the window | `Shift+F8` |
| `cut` | Cut | `Ctrl+X` |
| `copy` | Copy | `Ctrl+C` |
| `paste` | Paste | `Ctrl+V` |
| `paste-link` | Paste as link | `Ctrl+Shift+V` |
| `paste-into` | Paste into folder | |
| `copy-path` | Copy path | `Ctrl+Shift+C` |
| `copy-name` | Copy name | |
| `copy-to-other-pane` | Copy to other pane | `Shift+F5` |
| `move-to-other-pane` | Move to other pane | `Shift+F6` |
| `copy-to` | Copy to | |
| `move-to` | Move to | |
| `duplicate` | Duplicate | `Ctrl+D` |
| `create-link` | Create link | |
| `rename` | Rename | `F2` |
| `new-folder` | New folder | `Ctrl+Shift+N`, `F10` |
| `new-folder-with-selection` | New folder with selection | |
| `new-file` | New file | `Ctrl+Alt+N` |
| `trash` | Move to trash | `Delete` |
| `delete` | Delete permanently | `Shift+Delete` |
| `restore` | Restore from trash | |
| `empty-trash` | Empty trash | |
| `remove-recent` | Remove from recent | |
| `clear-recent` | Clear recent files | |
| `undo` | Undo | `Ctrl+Z` |
| `redo` | Redo | `Ctrl+Shift+Z`, `Ctrl+Y` |
| `select-all` | Select all | `Ctrl+A` |
| `select-none` | Select none | `Ctrl+Shift+A` |
| `invert-selection` | Invert selection | `Ctrl+Shift+I` |
| `select-pattern` | Select by pattern | `Ctrl+S` |
| `select-older-copies` | Select older copies | |
| `select-newer-copies` | Select newer copies | |
| `extract-here` | Extract here | `Ctrl+E` |
| `extract-to-folder` | Extract to own folder | |
| `extract-to` | Extract to | |
| `extract-and-trash` | Extract here and trash the archive | |
| `compress` | Compress | `Ctrl+Shift+E` |
| `properties` | Properties | `Alt+Enter` |
| `icon-view` | Icon view | `Ctrl+1` |
| `compact-view` | Compact view | `Ctrl+2` |
| `details-view` | Details view | `Ctrl+3` |
| `disk-usage` | Disk usage | `Ctrl+4` |
| `largest-files` | Largest files | |
| `older-versions` | Older versions | |
| `find-duplicates` | Find duplicate files | |
| `zoom-in` | Zoom in | `Ctrl+=`, `Ctrl++` |
| `zoom-out` | Zoom out | `Ctrl+-` |
| `zoom-reset` | Reset zoom | `Ctrl+0` |
| `administrator` | Act as administrator | |
| `toggle-hidden` | Show hidden files | `Ctrl+H`, `Alt+.` |
| `toggle-sidebar` | Show sidebar | `F9` |
| `toggle-tree` | Show folder tree | `F7` |
| `toggle-preview` | Show preview | `F11` |
| `quick-look` | Large preview | `Shift+Space` |
| `toggle-status-bar` | Show status bar | |
| `toggle-thumbnails` | Show thumbnails | |
| `set-wallpaper` | Set as wallpaper | |
| `change-icon` | Change icon | |
| `add-bookmark` | Add bookmark | `Ctrl+B` |
| `mount` | Mount or unmount drive | `Ctrl+M` |
| `connect-server` | Connect to server | `Ctrl+K` |
| `preferences` | Preferences | `Ctrl+,` |
| `shortcuts` | Keyboard shortcuts | `F1` |
| `about` | About Zestfiles | |
| `menu` | Context menu | `Menu`, `Shift+F10` |
| `cancel` | Cancel | `Escape` |

`mount` acts on the drive or share with the ring in the sidebar, and otherwise on the drive or share of the folder or archive shown. A drive that can be ejected is ejected.

### Fixed keys

These keys cannot be changed. The shortcut page of the preferences (`F1`) lists them too, and finds commands and keys by name.

| What it does | Keys |
| --- | --- |
| Move the selection | Arrow keys, Home, End, PageUp, PageDown |
| Extend the selection | Shift with the keys that move the selection |
| Move the current item without the selection | Ctrl with the arrow keys, Home and End |
| Select or unselect the current item | Ctrl+Space |
| Show or hide the preview | Space |
| Go to a name | Letters and digits |
| Open a folder in the details view and go into it, close it and go out of it | Right, Left |
| Go from the filter or search field to the files | Down, Enter |
| Rename the next or previous file | Tab, Shift+Tab in the name field |
| Move inside an area of the window | Arrow keys, Home, End, Tab, Shift+Tab |
| Go back to the files | Escape in another area |
| Open or close a folder of the tree or a section of the sidebar | Right, Left |
| Move the column with the ring in the headers of the details view | Shift+Left, Shift+Right |
| Change the width of the column with the ring | Ctrl+Left, Ctrl+Right |
| Go to the next or previous control of a dialog | Tab, Shift+Tab |
| Press the control with the ring | Space, Enter |
| Change a list or a slider with the ring | Arrow keys, Home, End, PageUp, PageDown |

The current item has a thin outline when it is not selected or when several items are selected.

### Keyboard use without a mouse

- `F8` and `Shift+F8` go to the next and previous area: sidebar, toolbar, path bar, tabs, search and filter bar, buttons of the disk usage, headers of the columns, running tasks, status bar, messages, files. Areas that are not shown are left out. In the small window for running tasks, `Tab` also goes to the buttons
- A ring in the accent colour marks the control that takes the keys. It appears after a key and goes with a click
- In the sidebar, `Enter` opens a row, and `Ctrl+Enter`, `Shift+Enter`, `Menu` and `Ctrl+M` open it in a tab or window, show its menu, and mount or unmount it. `F2` renames a bookmark, a saved search, a folder of the tree or a tag. A saved search opens in a tab in place of a window
- In the toolbar, `Menu` on Back or Forward shows the list of visited places
- In the path bar, `Enter` opens the folder, `Menu` shows its menu, and `F2` renames it
- In the tabs, `Enter` goes to the tab, `Ctrl+W` closes the tab with the ring, and `Menu` shows its menu
- In the headers of the details view, `Enter` sorts by the column, `Shift` with `Left` or `Right` moves it, `Ctrl` with `Left` or `Right` changes its width, and `Menu` shows the columns to choose from
- In the status bar, `Left` and `Right` change the icon size, and `Tab` goes to the free space and to the marks for the filter and hidden files. `Enter` on the free space shows the [disk usage](#disk-usage), and on a mark turns it off
- Outside the files, keys that act on selected files do nothing, so that a file is not deleted by mistake
- The button with the eye beside a password shows and hides what was typed, for the passwords of servers, archives and drives. `Tab` goes to it from the field, and `Space` presses it. The next dialog hides the password again
- In a dialog, a button that deletes or replaces files is never the first one that `Tab` or `Shift+Tab` reaches. `Enter` in a text field confirms the dialog
- `Tab` in the name field stores the name and goes to the next file. The files are sorted again when renaming ends. If the name is taken, the field stays open

## Settings

Settings are in `~/.config/zestfiles/config.toml`, or in `$XDG_CONFIG_HOME/zestfiles/config.toml` when that variable is set. The file is not needed, and keys that are missing have their default. The preferences window (`Ctrl+,`) changes the same file and keeps the comments in it. Only the settings that were changed in the window are written, so changes made in the file at the same time are kept.

A wrong value is reported and the default or the nearest allowed value is used. A file with broken syntax is reported and never overwritten, and so is a file larger than 4 MiB.

```toml
[appearance]
theme = "zesthue"
font-size = 13

[view]
mode = "details"
sort = { key = "modified", descending = true }
columns = ["name", { column = "size", width = 90 }, "modified"]
date-style = { custom = "%Y-%m-%d" }

[keys]
open-terminal = ["F4", "Ctrl+Alt+T"]
trash = []

[[servers]]
name = "Media"
uri = "smb://media/films"
```

### `[appearance]`

| Key | Default | Meaning |
| --- | --- | --- |
| `theme` | `"zesthue"` | Name of a file in the themes folder without `.toml`, or `dark` or `light`. See [Themes](#themes) |
| `icon-theme` | `"auto"` | Name of an icon theme. `auto` follows the system. See [Icon themes](#icon-themes) |
| `font` | `"auto"` | Name of a font family. `auto` uses the system font |
| `font-size` | `14` | Text size, from 8 to 32 |
| `scale` | `1` | Size of the whole window contents, from 0.5 to 3. The smallest window is 420 x 300, and up to twice as large with a larger scale |
| `radius` | not set | Rounding of corners, from 0 to 64. When not set, the theme decides |
| `opacity` | `1` | Opacity of the window background, from 0.2 to 1. The large preview, menus and dialogs are always opaque |
| `compact-rows` | `false` | Less space between rows in the details and compact views |

### `[behaviour]`

| Key | Default | Meaning |
| --- | --- | --- |
| `start-in` | `"home"` | What a start without a location opens: `home`, `last-session` or `folder` for the one in `start-folder` |
| `start-folder` | `""` | Location for `start-in = "folder"`, such as `"~/Work"`. When it is empty or missing, the home folder opens |
| `open-folders-in` | `"window"` | Where folders from other programs and from the command line open: in a new `window`, or in a `tab` of the window that was used last |
| `confirm-close-tabs` | `true` | Ask before closing a window with several tabs |
| `single-click` | `false` | Open with one click |
| `confirm-trash` | `false` | Ask before moving to the trash |
| `confirm-delete` | `true` | Ask before deleting permanently |
| `executables` | `"ask"` | What opening a program or script does: `ask`, `run` or `open`. For launchers and web links, `run` asks as well |
| `archives` | `"browse"` | What opening an archive does: `browse` shows its contents, `extract` extracts it to a new folder beside it, `open` starts the default application. A `.jar` file always starts its application |
| `terminal` | `"auto"` | Command of the terminal, such as `"foot"`. `auto` uses `$TERMINAL`, then the first one installed of zestterm, kitty, ghostty, foot, alacritty, wezterm, konsole, gnome-terminal, xfce4-terminal and xterm |
| `wallpaper-command` | `""` | Command of "Set as wallpaper", such as `"feh --bg-fill {file}"`. See [Wallpaper](#wallpaper) |
| `remember-folders` | `true` | Remember view, sorting and zoom for each folder |
| `middle-click-opens-tab` | `true` | Middle click opens a tab. When false, it opens a window |
| `open-extracted` | `false` | Open the folder after extracting an archive |
| `ask-on-drop` | `false` | Ask whether to move, copy or link on every drop without a key |
| `trash-days` | `0` | Remove items from the trash this many days after they were deleted, from 0 to 3650. 0 turns it off. See [Trash](#trash) |
| `trash-replaced` | `true` | Move files that are replaced to the trash instead of removing them |
| `one-at-a-time` | `"auto"` | Whether tasks that write to the same disk wait for each other: `auto` for hard disks and removable drives, `always` or `never` |
| `keep-awake` | `"computer"` | What stays awake while a task runs: `computer` prevents suspend, `screen` also prevents what happens when the user is idle, such as locking, `no` prevents nothing |
| `notify-after-seconds` | `10` | Send a notification for tasks that took at least this long when the window has no focus. 0 turns it off |
| `on-connect` | `"show"` | What happens with a drive that is connected while a window is open: `nothing`, `show` for a message with buttons to open and mount it, `mount`, or `open` to mount it and open it in a new tab. See [Drives](#drives) |

### `[view]`

These are the defaults for folders without a remembered view.

| Key | Default | Meaning |
| --- | --- | --- |
| `mode` | `"icons"` | `icons`, `compact` or `details` |
| `show-hidden` | `false` | Show hidden files |
| `group` | `"none"` | Group items by `name`, `type`, `modified` or `size`, or `none` |
| `icon-size` | `64` | Icon size in the icon view, from 16 to 256 |
| `compact-icon-size` | `24` | Icon size in the compact view, from 16 to 256 |
| `details-icon-size` | `24` | Icon size in the details view, from 16 to 256 |
| `columns` | `["name", "size", "type", "modified"]` | Columns of the details view. Each is a name, or `{ column = "size", width = 90 }` with a width from 40 to 1200. Names: `name`, `size`, `modified`, `created`, `accessed`, `type`, `extension`, `owner`, `group`, `permissions`, `link-target`, `location`, `git-status`, `dimensions`, `duration`, `taken`, `artist`, `title`, `album`, `deleted`. `name` is always shown. A column without a width of its own gets wider with a larger `font-size`. See [Media columns](#media-columns) |
| `trash-columns` | `["name", "location", "deleted", "size"]` | Columns of the details view in the trash, written like `columns`: a name, or a name with a width from 40 to 1200. Names: `name`, `size`, `modified`, `created`, `accessed`, `type`, `extension`, `owner`, `group`, `permissions`, `link-target`, `location`, `git-status`, `dimensions`, `duration`, `taken`, `artist`, `title`, `album`, `deleted`. There, `location` is the original folder |
| `thumbnails` | `true` | Show thumbnails |
| `remote-thumbnails` | `true` | Also read thumbnails, item counts, tags, media columns and the contents of a selected folder in network folders and automounts |
| `thumbnail-limit-mb` | `200` | No thumbnails for files larger than this, in MiB |
| `folder-previews` | `true` | Show up to four pictures of a folder on its icon in the icon view. Only on local disks, and not in folders below an automount |
| `format-markdown` | `true` | Show Markdown files with formatting in the preview. `false` shows their source |
| `git-status` | `true` | Show changes in git repositories |
| `folder-sizes` | `"items"` | What the size column shows for folders: `items` for the number of items, `size` for the size of everything inside, or `off`. See [Folder sizes](#folder-sizes). `folder-counts = false` of older versions means `off` |
| `date-style` | `"relative"` | `relative`, `iso`, `long` or `{ custom = "%Y-%m-%d" }` with [these codes](https://docs.rs/chrono/latest/chrono/format/strftime/) |
| `units` | `"binary"` | Sizes in `binary` (KiB), `decimal` (kB) or `bytes` |
| `show-extensions` | `true` | Show file name extensions |

### `[view.sort]`

This can also be written as `sort = { key = "size" }` in `[view]`.

| Key | Default | Meaning |
| --- | --- | --- |
| `key` | `"name"` | `name`, `size`, `modified`, `created`, `accessed`, `type`, `extension`, `owner`, `group`, `permissions`, `dimensions`, `duration`, `taken`, `artist`, `title`, `album` or `deleted` |
| `descending` | `false` | Reverse the order |
| `folders-first` | `true` | Put folders before files |
| `natural` | `true` | Compare numbers in names by value, so that 2 comes before 10 |
| `case-sensitive` | `false` | Sort capital and small letters apart |

### `[interface]`

| Key | Default | Meaning |
| --- | --- | --- |
| `sidebar` | `true` | Show the sidebar |
| `sidebar-width` | `210` | Width of the sidebar, from 120 to 480 |
| `sidebar-icon-size` | `20` | Icon size in the sidebar, from 16 to 256 |
| `sections` | `["places", "bookmarks", "devices", "network", "tags"]` | Sections of the sidebar in order: `places`, `bookmarks`, `devices`, `network`, `tags` |
| `hidden-places` | `[]` | Places hidden from the sidebar. "Hide" in the menu of a place fills this list |
| `hidden-devices` | `[]` | Drives, servers and shares hidden from the sidebar. "Hide" in their menu fills this list. An entry is the UUID of a drive (its device node when it has none) or the address of a server or share, and can be followed by a space and a name |
| `toolbar` | `["back", "forward", "up", "location", "search", "view-mode", "split-view", "preview", "menu"]` | Buttons in order: `back`, `forward`, `up`, `home`, `reload`, `location`, `search`, `new-folder`, `view-mode`, `disk-usage`, `split-view`, `preview`, `hidden`, `undo`, `terminal`, `menu` |
| `toolbar-labels` | `false` | Show text next to the icons of the toolbar |
| `tree` | `false` | Show the folder tree |
| `preview` | `false` | Show the preview panel |
| `preview-width` | `280` | Width of the preview panel, from 180 to 700 |
| `status-bar` | `true` | Show the status bar |
| `always-show-tabs` | `false` | Show the tab bar also with a single tab |

### `[keys]`

Each line gives a command its shortcuts and replaces the default ones: `reload = ["F5", "Ctrl+R"]`, or `reload = "F5"` for one. An empty list removes them. The commands are in the [table of shortcuts](#shortcuts).

A shortcut is a key with any of `Ctrl`, `Alt`, `Shift` and `Super` before it, joined with `+`. Keys are letters, digits, symbols, `F1` to `F24`, and names such as `Enter`, `Escape`, `Space`, `Delete`, `Home`, `PageUp` and `Left`. While the keyboard is set to another alphabet, a shortcut with a letter or digit is on the key that has it on an English keyboard. Where digits need `Shift`, press it too for a shortcut with a digit.

A key that is held repeats only the commands that go through folders, tabs, areas and zoom steps. All other commands run once for each press.

### `[[servers]]`

Each block adds a server to the network section of the sidebar. "Connect to server" can save them too.

| Key | Default | Meaning |
| --- | --- | --- |
| `name` | `""` | Text in the sidebar |
| `uri` | `""` | Address, such as `sftp://user@host/folder`. Needed |

### `[[actions]]`

Each block adds a command to the context menu. See [Own commands](#own-commands).

| Key | Default | Meaning |
| --- | --- | --- |
| `name` | `""` | Text in the menu. Needed |
| `command` | `""` | Command line with [placeholders](#own-commands). Needed |
| `icon` | `""` | Name of an icon or path of a picture |
| `patterns` | `[]` | File names it is for, such as `["*.jpg", "*.png"]`. Empty means all |
| `mimes` | `[]` | Types it is for, such as `["image/*"]`. Empty means all |
| `files` | `true` | Show it for files |
| `folders` | `true` | Show it for folders |
| `background` | `false` | Show it in the menu of the folder itself |
| `min` | `1` | Smallest number of selected items |
| `max` | not set | Largest number of selected items. No limit when not set |
| `submenu` | `""` | Name of a submenu to put it in |
| `shortcut` | `""` | Shortcut, such as `"Ctrl+Alt+R"`. One that a command or an earlier block uses is reported and does nothing |
| `terminal` | `false` | Run it in the terminal |

### `[[tags]]`

Each block is a tag in the menu of files and in the sidebar. Without any block there are seven tags: `red`, `orange`, `yellow`, `green`, `blue`, `purple` and `grey`. The first block replaces them. `tags = []` before the first group leaves the list empty. See [Tagging files](#tagging-files).

| Key | Default | Meaning |
| --- | --- | --- |
| `name` | `""` | Name of the tag, up to 255 bytes and without commas. Needed |
| `colour` | `"grey"` | `red`, `orange`, `yellow`, `green`, `blue`, `purple`, `grey`, `accent`, or a value such as `"#3daee9"` |

```toml
[[tags]]
name = "to do"
colour = "accent"

[[tags]]
name = "invoice 2026"
colour = "#3daee9"
```

## Own commands

```toml
[[actions]]
name = "Rotate right"
command = "mogrify -rotate 90 %F"
icon = "object-rotate-right"
mimes = ["image/*"]
folders = false
submenu = "Pictures"
```

The command is run by `sh` in the current folder. These placeholders are replaced:

| Placeholder | Value |
| --- | --- |
| `%f` | Path of the first item |
| `%F` | Paths of all items |
| `%u` | URI of the first item |
| `%U` | URIs of all items |
| `%n` | Name of the first item |
| `%N` | Names of all items |
| `%d` | Path of the current folder |
| `%D` | Paths of the folders that hold the items |
| `%%` | A percent sign |

Values are quoted for the shell, with or without quotes around the placeholder. In the menu of the folder itself, the folder is the only item. A command is refused when a placeholder stands where a file name could be run as code: inside `$(( ))`, next to a comparison like `-gt`, and in the program text of `awk`, `sed`, `perl`, `python`, `ruby`, `node`, `php`, `lua` and `fish`. Pass the file as an argument there, like in `python3 -c "import sys; print(sys.argv[1])" %f`. For `sh -c`, `eval`, `trap`, `watch`, `ssh` and the `exec` of `hyprctl` and `swaymsg`, the value is quoted for the second shell as well. Other programs that run a part of their arguments are not recognised.

The preferences window can import the custom actions of Thunar from `~/.config/Thunar/uca.xml`.

## Tagging files

The Tags menu of the selected files lists the [tags of the settings](#tags). A tag that all selected files have is ticked. Choosing it takes it off, choosing another one puts it on all of them. "New tag" at the end asks for a name and a colour and puts the tag on the files.

A click on a tag in the sidebar lists its files in the home folder, without those in the trash. The menu of a tag there and the sidebar page of the preferences edit, add and remove tags.

- Renaming a tag also renames it on the files, unless "Rename it on the files" is switched off
- Removing a tag takes it off the list. The files keep it, unless "Remove it from the files" is chosen
- Both work on files in the home folder and on those shown in open tabs. Links in the home folder are not followed. Files elsewhere keep the tag as it was
- Tags of other programs, such as Dolphin, are shown in the menu and the preview panel of the files that have them, with a grey dot. The menu takes them off. They stay as they are when other tags of the file change
- A name cannot contain a comma, because commas separate the tags of a file, and no line breaks. It can have 255 bytes, which is fewer letters in scripts that need several bytes for a letter
- Upper and lower case are different. The seven standard tags are stored in lower case and shown with a capital
- `Ctrl+Z` undoes changes to the tags of files. The list of tags in the settings stays as it is. A file whose tags were changed again since is left alone

## Themes

Themes are files in `~/.config/zestfiles/themes`. `theme = "ocean"` loads `ocean.toml`:

```toml
base = "dark"
name = "Ocean"
background = "#0f1a20"
sidebar = "#13212a"
toolbar = "#13212a"
surface = "#182a35"
surface-raised = "#203642"
text = "#e2edf2"
text-muted = "#8fa9b5"
accent = "#4fb8d8"
accent-text = "#04202a"
selection = "#1f4f63"
selection-text = "#f2fafd"
hover = "#1b2f3a"
border = "#29414e"
success = "#7fcf8f"
warning = "#e8c15a"
danger = "#ee6a6a"
shadow = "#00000080"
radius = 8
```

| Key | Used for |
| --- | --- |
| `base` | `dark` or `light`: the theme that gives the colours that are missing. When not set, the background decides |
| `name` | Name in messages. The file name when not set |
| `background` | File area |
| `sidebar` | Sidebar |
| `toolbar` | Toolbar, tabs and status bar |
| `surface` | Text fields and panels |
| `surface-raised` | Menus and dialogs |
| `text` | Text |
| `text-muted` | Less important text |
| `accent` | Buttons, focus and progress |
| `accent-text` | Text on the accent colour |
| `selection` | Background of selected items |
| `selection-text` | Text of selected items |
| `hover` | Background under the pointer |
| `border` | Lines |
| `success` | Finished tasks and added files |
| `warning` | Warnings and changed files |
| `danger` | Errors and deleting |
| `shadow` | Shadows of menus and dialogs |
| `radius` | Rounding of corners, from 0 to 64 |

All keys can be left out. When `accent-text` or `selection-text` is left out, a colour is used that can be read on `accent` or `selection`. A theme with text that cannot be told apart from what is below it is reported and not used. Colours are `#rgb`, `#rrggbb` or `#rrggbbaa`. The built-in themes are `dark` and `light`. A file with the same name replaces them.

### zesthue

[zesthue](https://github.com/lemonxah/zesthue) makes colours from the wallpaper and writes them to `~/.config/zestfiles/themes/zesthue.toml`. The default theme `zesthue` reads that file, so open windows change with the wallpaper. Without the file the `dark` theme is used until it appears.

Other programs can write the same file.

### Icon themes

`icon-theme = "auto"` asks `gsettings` for the icon theme of the system, then reads `gtk-3.0/settings.ini` and `gtk-4.0/settings.ini`, and uses `hicolor` when neither has one. Icon themes are searched in `~/.icons`, `~/.local/share/icons` and the `icons` folders of `$XDG_DATA_DIRS`. Icons that are missing are replaced by built-in ones.

### Hot reload

Open windows follow changes of these without a restart:

- the settings file and the theme file
- the icon theme and the GTK settings that name it
- bookmarks, saved searches, drives and mounted network folders
- the folders that are open
- the chosen folder icons

The system limits how many folders can be watched. When the limit is used up, a message names it, and `F5` shows the changes.

## Drives

A drive that is connected while a window is open is announced with a message that has buttons to open and to mount it. The setting `on-connect` changes this. With several windows, one of them does it, the one with the focus if there is one. Every volume of the drive is mounted. These are only announced, also when `on-connect` is `mount` or `open`:

- encrypted volumes
- drives with the udev property `UDISKS_AUTO=0`

Volumes with the udev property `UDISKS_IGNORE=1`, internal disks, disk images and drives that were connected before the window opened are not announced. Phones are noticed when the window gets the focus.

"Eject" unmounts every volume of the drive, writes what is not written yet and switches the drive off. Remove it when the message "Finished. It is safe to remove" is shown. A desktop notification is sent too when the window does not have the focus, unless `notify-after-seconds` is 0. When a program uses the drive, the message names the program and has a button to try again. Only programs of the same user can be named.

## Permissions and group

The page "Permissions" of the properties changes the permissions and the group of one or several files that belong to you. The groups in the list are the groups that you are in. For a folder, "Apply to everything inside" sets the permissions of its contents, and "Change the group of everything inside" sets the group of its contents without changing their permissions. Links are left alone. "Undo" puts everything back, but a group that you are not in cannot be set again. The owner is shown and can only be changed as administrator.

## Changes as administrator

"Act as administrator" is in the context menu of a folder that you may not write to, and of files that belong to others. A click on the lock in the status bar does the same. The status bar shows a shield while it is on. It applies to the folder of that tab, and to the folders inside that you may not write to. It ends when the tab opens a folder that is yours.

While it is on, these are done with the rights of root: copy, move, link, duplicate, delete, rename, new files and folders, extract, compress, and changes of owner, group and permissions. zestfiles itself keeps running with your rights. For each task it starts `pkexec`, which asks for the password through the polkit agent of the desktop, for example hyprpolkitagent. The started program gets the list of changes, does them and ends. When a task fails because of missing rights, the message has a button that runs the rest of it as administrator.

- zestfiles has to be installed by a package, or with `sudo just prefix=/usr/local install`. A program in `~/.local` or an AppImage could be exchanged without the password, so it is not started as root
- There is no trash and no undo. Files are deleted permanently
- New files get the owner and group of the folder they are put into. Moved files keep theirs. "Set user" and "Set group" are not copied
- Links on the way to a file are not followed
- System folders such as `/etc` and `/usr/bin`, home folders and mount points cannot be deleted, moved or changed as a whole. The files in them can
- A folder that you may not read is not listed
- It works for folders on this computer, not on servers. Root cannot read the folders that gvfs mounts, so copy files from a server to a folder of your own first

## Sidebar

"Hide" in the menu of a place, a drive, a server or a share takes it out of the sidebar. "Show hidden" in the same menu, and in the menu of the title of a section or of an empty part of the sidebar, lists what is hidden and brings it back. A hidden drive stays hidden when it is connected again, and nothing happens when it is connected, whatever `on-connect` says. It is also left out of Copy to and Move to.

A folder that is dropped on the title of the bookmarks is added at the end. Dropped between two bookmarks, where a line is shown, it is added there. Dropped on the middle of a bookmark, it is moved or copied into that folder.

## Network

Type an address into the location bar, or use "Connect to server" (`Ctrl+K`). Addresses are opened by gvfs, which shows them as folders in `$XDG_RUNTIME_DIR/gvfs`, so other programs can open the files too. The packages are those of Arch.

| Protocol | Address | Packages |
| --- | --- | --- |
| SMB (Windows shares) | `smb://server/share`, `//server/share` | gvfs-smb |
| SFTP | `sftp://user@server/folder` | gvfs, openssh |
| NFS | `nfs://server/folder` | gvfs-nfs |
| FTP, FTPS | `ftp://server/folder`, `ftps://server/folder` | gvfs |
| WebDAV | `dav://server/folder`, `davs://server/folder` | gvfs-dnssd |
| MTP (phones) | `mtp://`, or the devices in the sidebar | gvfs-mtp |
| PTP (cameras), AFC (iPhone) | the devices in the sidebar | gvfs-gphoto2, gvfs-afc |

On Ubuntu they are all in gvfs-backends and gvfs-fuse, and SFTP needs openssh-client.

An SSH server that is not known yet is shown with its fingerprint. Only the button "Trust and connect" accepts it. `Enter` in one of the fields does not.

A server that does not answer does not stop the window. A folder on it shows "Loading" and can be left, and other commands show "Waiting for" with a button to cancel them. When a folder contains a link to such a server or the place where it is mounted, the folder is listed after a second with an entry without size and date. A drive or server that does not answer shows no free space. Limits:

- A search in a folder on such a server keeps running until it is stopped. A search that comes to one from a local folder leaves it out and says so.
- A task that copies from or to it ends when the server answers again or the system gives up.
- Files with a tag are not searched on servers.
- Servers have no trash. Deleting there, and undoing a copy or a new item that is not empty, asks whether to delete permanently.
- An archive on a server is copied to `~/.cache/zestfiles` before it is opened when the server only allows reading a file in order, as FTP does. A new archive for a server is made there first and then copied. Both need free space for the archive on the local drive.
- A server can refuse the modification time of a copied or extracted file, as WebDAV servers do. The file then has the time of the copy.
- Folders on servers are not watched. Press `F5` to see changes that other programs made.

An address, a server or a drive opens in the tab where it was chosen, also when another tab is shown by then. When that tab is closed, a new one opens.

The network section also lists network entries of `/etc/fstab`, mounted network folders, hosts in `~/.ssh/config`, servers that Avahi finds, and saved servers. Passwords are not written to the settings file.

Tick "Save the password" when a server asks for it to keep it in the password store of the desktop, such as KeePassXC, GNOME Keyring or KWallet. Any program that answers to the D-Bus name `org.freedesktop.secrets` works, and without one the tick is not shown. A password is saved only after the server accepted it. It is used the next time without asking, and asked for again when the server refuses it. One password is kept for each server, or for each user name in an address such as `smb://user@server`. "Forget the password" in the menu of a server in the sidebar removes it. Pass phrases of encrypted drives are not saved.

## Default file browser

"Use zestfiles" under Behaviour in the preferences makes programs open folders with zestfiles. The row shows which program opens them now. The button is off when `zestfiles.desktop` is not installed, and when a list for one desktop, such as `~/.config/hyprland-mimeapps.list`, names another program, because that list is read first. This command does the same as the button:

```sh
xdg-mime default zestfiles.desktop inode/directory
```

"Show in folder" in web browsers and other programs uses the D-Bus name `org.freedesktop.FileManager1`. Packages contain the service file for it. When another file browser is installed too, the bus takes one of them in no fixed order.

"Use zestfiles" next to "Show in folder" in the preferences makes sure that zestfiles is taken. It adds `zestfiles.FileManager1.service` to `~/.local/share/dbus-1/services`, which is read first, and tells the bus. "Stop using zestfiles" removes it. The row shows which program the bus starts, and which one answers now. A file browser that already answers keeps the name until it ends. `just install-service` and `just uninstall-service` add and remove the same file.

The service starts when it is called, opens a window for each call, or tabs with `open-folders-in = "tab"`, and ends after 60 seconds without one. The windows stay open. The bus must know the Wayland display, which most desktops arrange. If no window opens, run this when the compositor starts:

```sh
dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP
```

## File dialogs of other programs

Programs that use xdg-desktop-portal, such as browsers and Flatpak programs, can show zestfiles to open, save and upload files. Hyprland has no file dialog of its own, so these come from the GTK or KDE portal otherwise.

"Use zestfiles" next to "File dialogs of other programs" under Behaviour in the preferences chooses zestfiles for them. The row shows which portal is used now. The button

- adds `zestfiles.portal` and its service file to `~/.local/share`, unless a package or `just install-portal` did
- puts zestfiles first in the settings file of xdg-desktop-portal in `~/.config/xdg-desktop-portal`. When the settings come from the system, they are copied there first
- restarts the portal, which ends screen sharing

"Stop using zestfiles" undoes this. To do it by hand, run `just install-portal` with the `prefix` of `just install`, or install a package, and put this into `~/.config/xdg-desktop-portal/hyprland-portals.conf`:

```ini
[preferred]
default=hyprland;gtk
org.freedesktop.impl.portal.FileChooser=zestfiles;gtk
```

This file takes the place of the one in `/usr/share/xdg-desktop-portal`, so keep the other lines of that one. On other desktops the file is named after the desktop, or `portals.conf`. Then log in again, or run:

```sh
dbus-send --session --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig
systemctl --user restart xdg-desktop-portal
```

To check the service alone, run this. It opens the window and prints the answer: 0 for a file, 1 when nothing was chosen, 2 for a failure.

```sh
gdbus call --session --timeout 600 --dest org.freedesktop.impl.portal.desktop.zestfiles --object-path /org/freedesktop/portal/desktop --method org.freedesktop.impl.portal.FileChooser.OpenFile /test '' '' Test '{}'
```

Then open a file in a program. Some programs have to be told to use the portal:

| Program | Setting |
| --- | --- |
| Firefox | `widget.use-xdg-desktop-portal.file-picker` is 1 in `about:config` |
| GTK 3 programs | `GTK_USE_PORTAL=1` in the environment |
| Qt programs | `QT_QPA_PLATFORMTHEME=xdgdesktopportal` in the environment |

The window has the class `zestfiles-chooser`. To let it float in Hyprland:

```lua
hl.window_rule({ name = "zestfiles-chooser", match = { class = "zestfiles-chooser" }, float = true })
```

To go back by hand, remove the line with `zestfiles` from the settings file and restart the portal as above. `just uninstall-portal` removes the files.

Limits:

- The window is not attached to the window of the other program and does not block it, because Hyprland does not offer the protocol for it (xdg-foreign)
- The bus must know the Wayland display, as for [the service that shows files](#default-file-browser)
- Programs with their own file dialog do not use the portal
- The files are given with read and write access. A sandbox gets them through the document portal
- `~/.local` is searched by xdg-desktop-portal 1.22. If an older version does not find the portal, install with `prefix=/usr`

### File chooser

The same window can be used in scripts:

```sh
zestfiles --choose --multiple --filter=Pictures '--mime=image/*' ~/Pictures | jq -r '.uris[]'
```

```
Usage: zestfiles --choose [OPTIONS] [FOLDER]

Opens a window to choose a file, starts in FOLDER, and prints the result as one
line of JSON. The exit code is 0 for a result, 1 when nothing was chosen and 2
when an option is wrong or the window cannot be opened.

What to choose, one existing file when none of these is given:
      --multiple        Any number of files, or of folders with --folders
      --folders         A folder
      --save            A name to save a file
      --save-file NAME  A folder to save a file called NAME, once for each file

The window:
      --title TEXT      Title
      --accept TEXT     Text of the button that accepts
      --name NAME       Suggested name for --save
      --file PATH       Suggested folder and name for --save
      --attached        Close without a result when the standard input ends

Filters, which can be given more than once:
      --filter NAME     Add a filter. The next --glob and --mime belong to it
      --glob PATTERN    Show files with such a name, as in '*.txt'
      --mime TYPE       Show files of such a type, as in 'image/*'
      --current NUMBER  Start with this filter, counted from 1

Additional choices, which can be given more than once:
      --choice ID       Add a check box
      --option ID       Make the last choice a list and add an entry to it
      --label TEXT      Text of the last --choice or --option
      --value ID        Start of the last choice: an entry, or true or false
```

The line has `uris` with the chosen files as percent-encoded `file://` addresses, `choices` with the ID and value of each choice, and `filter` with the number of the filter or `null`. `--choose` must be the first option.

It is the normal window without tabs, split view, trash, preferences, folder icons and wallpaper, with a bar for the name, filter and choices. Files that do not match the filter are hidden.

| Key or action | Result |
| --- | --- |
| Double click, `Enter` | Choose the file, or open the folder |
| `Ctrl+Enter` | Same as the button in the bar |
| `Escape` | Close a menu, search or filter, or go back to the files from another area, then cancel |
| `Tab`, `Shift+Tab` | From the name to the files and back. `Tab` in the files goes to the first list or button of the bar |
| `~/name`, `/folder/name` or `file://` in the name field | A file in another folder. A folder opens |

- Choosing a folder without a selected one returns the folder that is shown. In results from other folders, a folder has to be selected
- When the window is closed while tasks run, they can be stopped, or the window waits until they are finished and then returns the result. It stays open when a task fails
- Saving over an existing file asks first. With `--save-file`, a file whose name is taken gets a number instead
- Dropping a file from another window selects it. It is not copied or moved. Links, pictures and text from a browser are saved in the folder as in the normal window
- Only files on this computer and in mounted network folders can be chosen. The contents of an archive can be looked at but not chosen
- `F8` reaches the bar after the running tasks
- A saved search opens in the window. Tags can be set on files, but not made, changed or removed
- A middle click on Back, Forward, Up or Home does the same as a click
- A drive that is connected is shown in the sidebar but not announced or mounted. Entries of the sidebar cannot be hidden
- Size, last folder, views and targets of Copy to and Move to are kept in their own file. The last session and `config.toml` are not changed, and `trash-days` does nothing

## Files

| Path | Contents |
| --- | --- |
| `~/.config/zestfiles/config.toml` | Settings |
| `~/.config/zestfiles/themes/` | Themes |
| `~/.config/zestfiles/searches.toml` | Saved searches |
| `~/.local/state/zestfiles/session.toml` | Last session, the views of up to 500 folders, the last 5 targets of Copy to and Move to, and the number of days that was accepted for `trash-days` |
| `~/.local/state/zestfiles/chooser.toml` | Size, last folder, views and targets of the file chooser |
| `~/.local/share/zestfiles/folder-icons.json` | Chosen folder icons |
| `~/.local/share/zestfiles/folder-icons/` | Copies of own pictures for folders |
| `~/.config/gtk-3.0/bookmarks` | Bookmarks, shared with GTK programs |
| `~/.local/share/recently-used.xbel` | Recent files, shared with GTK programs |
| `~/.local/share/Trash` | Trash, shared with other programs |

Tags are stored in the extended attribute `user.xdg.tags` of each file, separated by commas. Dolphin uses the same attribute.

## Build and test

```sh
just build
just check
just test
```

`just check` runs rustfmt and clippy. The tests need no display. Some use the programs listed above, `dbus-run-session`, `desktop-file-validate`, bash, zsh and fish, and are skipped when those are missing.

```sh
just test-real
```

This runs the tests with real drives and servers: USB sticks with FAT, exFAT, NTFS, ext4 and LUKS, a stick that is pulled out during a copy, SMB, SFTP, FTP, WebDAV and NFS servers, the password store, and changes as administrator with `pkexec`. It starts an Arch Linux virtual machine with QEMU, installs what the tests need, and removes the drives of the machine at the end. It needs `/dev/kvm`, qemu, curl and ssh, 4 GB of memory, about 3 GB in `target/real` and an internet connection, and takes about five minutes. `just test-real NAME` runs the tests whose names contain NAME. With `ZESTFILES_TEST_KEEP=1` the machine keeps running after the tests, and the command to log in is shown. The tests do nothing to the computer they are started on.

| Folder | Contents |
| --- | --- |
| `crates/zestfiles-core` | File operations, settings, themes and everything else without a window |
| `crates/zestfiles-dnd` | Drag and drop with other programs |
| `src/app` | Application logic |
| `src/ui` | Widgets |
| `tests/ui` | Tests of the interface without a display |
| `tests/real` | The virtual machine for `just test-real` |
| `data` | Desktop file, service files, portal file, icon and completions |
| `pkg` | Packages |

### Packages

The scripts in `pkg` build the packages in containers and need podman or docker. The results are in `target/packages`.

| Command | What it does |
| --- | --- |
| `pkg/build-all.sh` | Build the AppImage, the tarball, both Debian packages and the Fedora package |
| `pkg/try.sh debian:13 fedora:latest` | Install the built packages on clean systems and start the program |
| `just release` | Set the version, tag it and push it. GitHub then tests it, builds the packages and publishes the release. After that the AUR is updated. `--alpha`, `--beta`, `--dry-run` and a version such as `0.2.0` can be added |
| `just aur` | Update only the AUR, for a release that is already published |
| `just ppa` | Sign the released version and upload it to the Ubuntu PPA `ppa:lemonxah/tools`, where Launchpad builds it for Ubuntu 24.04 and 26.04. `--rev 2` uploads the same version again, `--no-upload` only builds and signs |
| `pkg/deb/test-source-build.sh ubuntu:24.04` | Try the build of the PPA on this computer |

## Limits

- Made for Wayland. The clipboard needs a compositor with the data control protocol
- Interface in English only
- AFP servers cannot be opened
- Tags need a file system with extended attributes, which FAT and most network addresses do not have. A message says so
- Undo knows the last 100 changes made in the window. It does not bring back files that were deleted permanently, also when an undo deleted them, and files that were replaced on a drive without a trash
- Recent lists the last 200 files
- Characters in names that turn the direction of the text are shown as `�`
- Tag lists follow changes of other programs in the folders of the files shown, up to 256 folders. A file that another program tags in another folder appears after a reload (`F5`)
- Launchers show their name in the list, but sorting, search and renaming use the file name. The file name is shown when the name in the launcher looks like that of another type of file. On network folders the file name is always shown
- An icon file named by a launcher is shown only when it belongs to an installed program
- Tasks of different windows wait for each other only when `$XDG_RUNTIME_DIR` is set and the windows belong to the same user
- For extracting tar files and other archives without a list of contents, the free space is checked only while a tab shows them
- A cancelled move of one folder to another drive starts again from the beginning. The original stays until its copy is complete
- Files are compared by size, modification time, and their first and last 64 KiB when a copy goes on
- Leftovers on network drives and in read-only folders are not offered for removal
- `keep-awake` needs logind. It does not stop the computer from sleeping when the lid is closed
- A window has at most 100 tabs
- A search shows at most 100000 results
- A search for contents reads the first 64 MiB of text of each file and stops after 20 seconds for a PDF or office file. doc, xls, ppt and files with a password are not read
- The preview does not show the contents of doc, xls, ppt and rtf files, of office files with a password, and of woff and woff2 fonts
- Colours in source code stop at a line longer than 16 KiB, and after 0.7 seconds of work. The rest of the text is shown in one colour
- "Everywhere" leaves out network folders and file systems in memory
- Results follow changes of other programs in the folders of the results, up to 256 folders. All results are checked when the window gets the focus. Other new files of other programs appear when the search runs again (`F5`)
- Remembered views are stored when a view changes or a window closes. Of several open windows, the last one that stores them wins
- A tab that moves to a new window keeps its folder or archive, history, view, filter, selection and opened folders. A search runs again there, and the password of an archive is asked again. A tab that shows an archive inside an archive cannot move
- The activation token of other programs is passed on. A window that gets new tabs uses it to ask for the focus, new windows do not use it. The compositor decides about the focus

## Licence

MIT. The symbols in `assets/symbols` are from [Lucide](https://lucide.dev) and have the ISC and MIT licences in `assets/symbols/LICENSE`.
