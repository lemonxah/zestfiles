# zestfiles

A file browser for Wayland, written in Rust with iced. The interface is small, settings are in one text file, and the colours can come from a theme file that is generated from the wallpaper.

## Features

- Icon, compact and details views, with sorting, grouping, zoom and thumbnails. Every folder can keep its own view
- Details view with folders that open in the list, sizes of folders, and columns for the details of pictures, audio and video
- Tabs, split view, folder tree and a preview panel for text, pictures, PDF files, archives and media details
- Sidebar with places, bookmarks, devices, network and tags
- Copy, move, link, duplicate and delete, with progress, pause, conflict questions, undo and redo
- Trash shared with other programs, on every disk, with restore and removal of old items
- Archives: look inside, extract, and create zip, 7z and tar files
- Search by name or contents, with regular expressions and filters for type, size and date
- Renaming many files at once: replace text, insert, remove, number, date, change case and templates
- Drag and drop, and a clipboard shared with other programs
- Drives: mount, unmount, eject and unlock encrypted disks
- Network: SMB, SFTP, NFS, FTP, FTPS and WebDAV servers, and phones with MTP
- Properties with permissions, owner and checksums (MD5, SHA-1, SHA-256, BLAKE3)
- Own commands in the context menu, with import from Thunar
- Colour tags, new files from templates, and git status in lists
- Shortcuts for every command can be changed
- Settings, themes and icon themes are read again when their files change

## Install

To build, zestfiles needs Rust 1.97 or newer, a C compiler and [just](https://github.com/casey/just).

```sh
just install
```

This builds the program and installs it into `~/.local`. It adds the program, the desktop file, the icon and completions for bash, zsh and fish. The default file browser stays as it is, see [Default file browser](#default-file-browser).

| Command | What it does |
| --- | --- |
| `just install` | Build and install into `~/.local` |
| `sudo just prefix=/usr/local install` | Install for all users |
| `just prefix=/usr destdir=pkg install` | Put the files into the folder `pkg` to make a package |
| `just install-service` | Answer other programs that ask to show a file |
| `just uninstall` | Remove the installed files. Settings are kept |

Use the same `prefix` for all of them. `PREFIX` and `DESTDIR` in the environment do the same.

fish and bash (with the package bash-completion) find their completions by themselves. For zsh, add this line to `~/.zshrc` after `compinit`:

```sh
source ~/.local/share/zestfiles/zestfiles.zsh
```

### Programs it uses

zestfiles starts other programs for some tasks. Without them only that task is missing.

| Program | Arch package | Ubuntu package | Used for |
| --- | --- | --- | --- |
| `bsdtar` | libarchive | libarchive-tools | Archives |
| `7z` | 7zip | 7zip | 7z archives and passwords |
| `unrar` | unrar | unrar | RAR archives |
| `gio` | glib2, gvfs | libglib2.0-bin, gvfs | Network addresses and phones |
| `udisksctl`, `lsblk` | udisks2, util-linux | udisks2, util-linux | Drives |
| `pdftoppm`, `pdfinfo` | poppler | poppler-utils | Thumbnails and details of PDF files |
| `rsvg-convert` | librsvg | librsvg2-bin | Thumbnails of SVG files |
| `ffprobe` | ffmpeg | ffmpeg | Details of audio and video |
| `git` | git | git | Git status |
| `avahi-browse` | avahi | avahi-utils | Finding servers on the local network |
| `notify-send` | libnotify | libnotify-bin | Notifications for long jobs |
| `gsettings` | glib2 | libglib2.0-bin | Name of the system icon theme |

Thumbnails of PNG, JPEG, GIF, WebP, BMP, ICO, TIFF, QOI, TGA and PNM pictures are built in. For other types, such as video, the `.thumbnailer` files of installed programs are used, for example those of ffmpegthumbnailer. Thumbnails are stored in `~/.cache/thumbnails`, which other programs share.

## Use

```
Usage: zestfiles [OPTIONS] [LOCATION]...

Opens a window with one tab for each location. A location is a folder, a file
to show in its folder, a file:// address, a network address such as
smb://server/share, or one of trash:, recent:, network: and tag:NAME.

Options:
  -n, --new-window       Do not restore the last session
  -s, --select PATH      Open the folder of PATH and select it
  -p, --properties PATH  Show the properties of PATH
      --service          Answer org.freedesktop.FileManager1 on the session bus
  -h, --help             Print this text
  -V, --version          Print the version
```

`--select` and `--properties` can be given more than once. Use `--` before a name that starts with `-`. The exit code is 2 when an option is wrong. Every call opens a new window.

The location bar takes the same locations. `Ctrl+L` starts editing it, and it completes folder names.

### Mouse

| Action | Result |
| --- | --- |
| Double click | Open. A single click with `single-click = true` |
| Middle click on a folder | Open in a new tab, or in a new window with `middle-click-opens-tab = false` |
| Right click | Context menu |
| Drag on empty space | Select items inside the frame. In the details view, the part of a row beside the icon and the name counts as empty space when the row is not selected |
| Click on the arrow before a folder | Show or hide its contents below it in the details view |
| Drag a column header | Move the column. `Esc` cancels. A click sorts, and dragging the line between two headers changes the width |
| Rest on a shortened name | Show the whole name. This also works for the values of the columns |
| `Ctrl` click, `Shift` click | Add one item, add everything up to the item |
| `Ctrl` and wheel | Zoom |
| Back and forward buttons | Back and forward |

Dropping files moves them on the same disk and copies them to another disk or the network. Hold `Shift` to move, `Ctrl` to copy, and `Ctrl+Shift` or `Alt` to link. With `ask-on-drop = true`, a menu asks when no key is held.

### Folders in the details view

The arrow before a folder shows its contents below it, at any depth. Every level is sorted and filtered like the list, and the filter keeps the folders of the items it finds. Selecting, dragging, renaming, deleting and all other commands work across the levels. When a folder and items inside it are selected, copying, moving, deleting and dragging use the folder only.

- Dropping on a file inside a folder puts the files into that folder. New items and pasted files go to the folder of the tab
- Grouping, and the numbers in the status bar, use the items of the first level only
- The open folders are forgotten when the tab goes to another folder. Search results, the trash, recent files and tags have no levels

### Folder sizes

With `folder-sizes = "size"`, the size column shows the size of everything inside a folder, and sorting by size uses it. The sizes are added up in the background, two folders at a time, when the size column is shown or the folder is sorted by size. "…" stands for a folder that is not done. Leaving the folder stops the work.

- Links are not followed, and links to folders have no size. A file with several hard links counts once
- Other file systems and btrfs subvolumes inside a folder are not counted. Folders that cannot be read count as empty
- Folders on the network and below an automount have no size
- A change deep inside a folder is seen after a reload (`F5`), after a file operation in the same window, or when the folder is opened again after a minute

### Media columns

The columns `dimensions`, `duration`, `taken`, `artist`, `title` and `album` are chosen in the menu of the column header. The files are read in the background for the rows on the screen, or for up to 5000 more files when the folder is sorted by one of these columns. On network folders this needs `remote-thumbnails = true`. The size of common pictures and the date in their EXIF data are read without another program, everything else needs `ffprobe`.

New sizes and details change the order of the rows only after the pointer and the keyboard rest for about a second.

### Trash

The trash starts with the newest deletion first. In the details view it has its own columns, among them the original folder and the time of deletion.

With `trash-days = 30`, items that were deleted 30 days ago or earlier are removed for good. This happens in the background when a window opens, and when it gets the focus six hours or more after the last time. The first time there is something to remove, and again after the number of days was made smaller, a question says how many items that are. "Cancel" removes nothing and the question comes again later, "Turn off" sets the option to 0. Items whose date of deletion cannot be read stay in the trash.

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
| `filter` | Filter | `Ctrl+I`, `/` |
| `new-tab` | New tab | `Ctrl+T` |
| `close-tab` | Close tab | `Ctrl+W` |
| `reopen-tab` | Reopen closed tab | `Ctrl+Shift+T` |
| `next-tab` | Next tab | `Ctrl+Tab`, `Ctrl+PageDown` |
| `previous-tab` | Previous tab | `Ctrl+Shift+Tab`, `Ctrl+PageUp` |
| `new-window` | New window | `Ctrl+N` |
| `close-window` | Close window | `Ctrl+Q` |
| `split-view` | Split view | `F3` |
| `other-pane` | Switch pane | `F6` |
| `cut` | Cut | `Ctrl+X` |
| `copy` | Copy | `Ctrl+C` |
| `paste` | Paste | `Ctrl+V` |
| `paste-link` | Paste as link | `Ctrl+Shift+V` |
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
| `undo` | Undo | `Ctrl+Z` |
| `redo` | Redo | `Ctrl+Shift+Z`, `Ctrl+Y` |
| `select-all` | Select all | `Ctrl+A` |
| `select-none` | Select none | `Ctrl+Shift+A` |
| `invert-selection` | Invert selection | `Ctrl+Shift+I` |
| `select-pattern` | Select by pattern | `Ctrl+S` |
| `extract-here` | Extract here | `Ctrl+E` |
| `extract-to-folder` | Extract to own folder | |
| `extract-to` | Extract to | |
| `compress` | Compress | `Ctrl+Shift+E` |
| `properties` | Properties | `Alt+Enter` |
| `icon-view` | Icon view | `Ctrl+1` |
| `compact-view` | Compact view | `Ctrl+2` |
| `details-view` | Details view | `Ctrl+3` |
| `zoom-in` | Zoom in | `Ctrl+=`, `Ctrl++` |
| `zoom-out` | Zoom out | `Ctrl+-` |
| `zoom-reset` | Reset zoom | `Ctrl+0` |
| `toggle-hidden` | Show hidden files | `Ctrl+H`, `Alt+.` |
| `toggle-sidebar` | Show sidebar | `F9` |
| `toggle-tree` | Show folder tree | `F7` |
| `toggle-preview` | Show preview | `F11` |
| `toggle-status-bar` | Show status bar | |
| `toggle-thumbnails` | Show thumbnails | |
| `add-bookmark` | Add bookmark | `Ctrl+B` |
| `connect-server` | Connect to server | `Ctrl+K` |
| `preferences` | Preferences | `Ctrl+,` |
| `shortcuts` | Keyboard shortcuts | `F1` |
| `menu` | Context menu | `Menu`, `Shift+F10` |
| `cancel` | Cancel | `Escape` |

These keys are fixed: the arrow keys, `Home`, `End`, `PageUp` and `PageDown` move the selection and extend it with `Shift`. `Space` shows or hides the preview, `Ctrl+Space` adds or removes the current item. In the details view, `Right` shows the contents of a folder below it and then goes to its first item, and `Left` hides them or goes to the folder that holds the item. Typing letters jumps to a name.

## Settings

Settings are in `~/.config/zestfiles/config.toml`, or in `$XDG_CONFIG_HOME/zestfiles/config.toml` when that variable is set. The file is not needed, and keys that are missing have their default. The preferences window (`Ctrl+,`) changes the same file and keeps the comments in it.

A wrong value is reported and the default or the nearest allowed value is used. A file with broken syntax is reported and never overwritten.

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
| `scale` | `1` | Size of the whole window contents, from 0.5 to 3 |
| `radius` | not set | Rounding of corners, from 0 to 64. When not set, the theme decides |
| `opacity` | `1` | Opacity of the window background, from 0.2 to 1 |
| `compact-rows` | `false` | Less space between rows in the details and compact views |

### `[behaviour]`

| Key | Default | Meaning |
| --- | --- | --- |
| `start-in` | `"home"` | What a start without a location opens: `home` or `last-session` |
| `single-click` | `false` | Open with one click |
| `confirm-trash` | `false` | Ask before moving to the trash |
| `confirm-delete` | `true` | Ask before deleting permanently |
| `executables` | `"ask"` | What opening a program or script does: `ask`, `run` or `open` |
| `terminal` | `"auto"` | Command of the terminal, such as `"foot"`. `auto` uses `$TERMINAL`, then the first one installed of zestterm, kitty, ghostty, foot, alacritty, wezterm, konsole, gnome-terminal, xfce4-terminal and xterm |
| `remember-folders` | `true` | Remember view, sorting and zoom for each folder |
| `middle-click-opens-tab` | `true` | Middle click opens a tab. When false, it opens a window |
| `open-extracted` | `false` | Open the folder after extracting an archive |
| `ask-on-drop` | `false` | Ask whether to move, copy or link on every drop without a key |
| `trash-days` | `0` | Remove items from the trash this many days after they were deleted, from 0 to 3650. 0 turns it off. See [Trash](#trash) |
| `notify-after-seconds` | `10` | Send a notification for jobs that took at least this long when the window has no focus. 0 turns it off |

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
| `columns` | `["name", "size", "type", "modified"]` | Columns of the details view. Each is a name, or `{ column = "size", width = 90 }` with a width from 40 to 1200. Names: `name`, `size`, `modified`, `created`, `accessed`, `type`, `extension`, `owner`, `group`, `permissions`, `link-target`, `location`, `git-status`, `dimensions`, `duration`, `taken`, `artist`, `title`, `album`, `deleted`. `name` is always shown. See [Media columns](#media-columns) |
| `trash-columns` | `["name", "location", "deleted", "size"]` | Columns of the details view in the trash, written like `columns`: a name, or a name with a width from 40 to 1200. Names: `name`, `size`, `modified`, `created`, `accessed`, `type`, `extension`, `owner`, `group`, `permissions`, `link-target`, `location`, `git-status`, `dimensions`, `duration`, `taken`, `artist`, `title`, `album`, `deleted`. There, `location` is the original folder |
| `thumbnails` | `true` | Show thumbnails |
| `remote-thumbnails` | `false` | Also make thumbnails in network folders |
| `thumbnail-limit-mb` | `200` | No thumbnails for files larger than this, in MiB |
| `folder-previews` | `true` | Show up to four pictures of a folder on its icon in the icon view. Only on local disks, and not in folders below an automount |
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
| `hidden-places` | `[]` | Entries hidden from the sidebar. The menu of the sidebar fills this list |
| `toolbar` | `["back", "forward", "up", "location", "search", "view-mode", "split-view", "preview", "menu"]` | Buttons in order: `back`, `forward`, `up`, `home`, `reload`, `location`, `search`, `new-folder`, `view-mode`, `split-view`, `preview`, `hidden`, `undo`, `terminal`, `menu` |
| `toolbar-labels` | `false` | Show text next to the icons of the toolbar |
| `tree` | `false` | Show the folder tree |
| `preview` | `false` | Show the preview panel |
| `preview-width` | `280` | Width of the preview panel, from 180 to 700 |
| `status-bar` | `true` | Show the status bar |
| `always-show-tabs` | `false` | Show the tab bar also with a single tab |

### `[keys]`

Each line gives a command its shortcuts and replaces the default ones: `reload = ["F5", "Ctrl+R"]`, or `reload = "F5"` for one. An empty list removes them. The commands are in the [table of shortcuts](#shortcuts).

A shortcut is a key with any of `Ctrl`, `Alt`, `Shift` and `Super` before it, joined with `+`. Keys are letters, digits, symbols, `F1` to `F12`, and names such as `Enter`, `Escape`, `Space`, `Delete`, `Home`, `PageUp` and `Left`.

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
| `shortcut` | `""` | Shortcut, such as `"Ctrl+Alt+R"` |
| `terminal` | `false` | Run it in the terminal |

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

Values are quoted for the shell, with or without quotes around the placeholder. In the menu of the folder itself, the folder is the only item. A command is refused when a placeholder stands where a file name could be run as code, for example inside `$(( ))`.

The preferences window can import the custom actions of Thunar from `~/.config/Thunar/uca.xml`.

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
| `success` | Finished jobs and added files |
| `warning` | Warnings and changed files |
| `danger` | Errors and deleting |
| `shadow` | Shadows of menus and dialogs |
| `radius` | Rounding of corners, from 0 to 64 |

All keys can be left out. Colours are `#rgb`, `#rrggbb` or `#rrggbbaa`. The built-in themes are `dark` and `light`. A file with the same name replaces them.

### zesthue

[zesthue](https://github.com/lemonxah/zesthue) makes colours from the wallpaper and writes them to `~/.config/zestfiles/themes/zesthue.toml`. The default theme `zesthue` reads that file, so open windows change with the wallpaper. Without the file the `dark` theme is used until it appears.

Other programs can write the same file.

### Icon themes

`icon-theme = "auto"` asks `gsettings` for the icon theme of the system, then reads `gtk-3.0/settings.ini` and `gtk-4.0/settings.ini`, and uses `hicolor` when neither has one. Icon themes are searched in `~/.icons`, `~/.local/share/icons` and the `icons` folders of `$XDG_DATA_DIRS`. Icons that are missing are replaced by built-in ones.

### Hot reload

Open windows follow changes of these without a restart:

- the settings file and the theme file
- the icon theme and the GTK settings that name it
- bookmarks, drives and mounted network folders
- the folders that are open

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

The network section also lists network entries of `/etc/fstab`, mounted network folders, hosts in `~/.ssh/config`, servers that Avahi finds, and saved servers. Passwords are not written to the settings file.

## Default file browser

`just install` prints this command, which makes programs open folders with zestfiles:

```sh
xdg-mime default zestfiles.desktop inode/directory
```

"Show in folder" in web browsers and other programs uses the D-Bus name `org.freedesktop.FileManager1`. To let zestfiles answer it:

```sh
just install-service
```

This adds a file to `~/.local/share/dbus-1/services`, which comes before those of other file browsers. The bus reads it at the next login. `just uninstall-service` removes it.

The service starts when it is called, opens a window for each call, and ends after 60 seconds without one. The windows stay open. The bus must know the Wayland display, which most desktops arrange. If no window opens, run this when the compositor starts:

```sh
dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP
```

## Files

| Path | Contents |
| --- | --- |
| `~/.config/zestfiles/config.toml` | Settings |
| `~/.config/zestfiles/themes/` | Themes |
| `~/.local/state/zestfiles/session.toml` | Last session, the views of up to 500 folders, and the number of days that was accepted for `trash-days` |
| `~/.config/gtk-3.0/bookmarks` | Bookmarks, shared with GTK programs |
| `~/.local/share/recently-used.xbel` | Recent files, shared with GTK programs |
| `~/.local/share/Trash` | Trash, shared with other programs |

Tags are stored in the extended attribute `user.xdg.tags` of each file.

## Build and test

```sh
just build
just check
just test
```

`just check` runs rustfmt and clippy. The tests need no display. Some use the programs listed above, `dbus-run-session`, `desktop-file-validate`, bash, zsh and fish, and are skipped when those are missing.

| Folder | Contents |
| --- | --- |
| `crates/zestfiles-core` | File operations, settings, themes and everything else without a window |
| `crates/zestfiles-dnd` | Drag and drop with other programs |
| `src/app` | Application logic |
| `src/ui` | Widgets |
| `data` | Desktop file, service file, icon and completions |

## Limits

- Made for Wayland. The clipboard needs a compositor with the data control protocol
- Interface in English only
- AFP servers cannot be opened
- Tags need a file system with extended attributes
- Undo does not bring back files that were deleted permanently
- A window has at most 100 tabs
- The activation token of other programs is passed on, but new windows do not use it. The compositor decides about the focus

## Licence

MIT
