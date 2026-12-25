# zestfiles

A file browser for Wayland, written in Rust with iced. The interface is small, settings are in one text file, and the colours can come from a theme file that is generated from the wallpaper.

## Features

- Icon, compact and details views, with sorting, grouping, zoom and thumbnails. Every folder can keep its own view
- Tabs, split view, folder tree and a preview panel for text, pictures, PDF files, archives and media details
- Sidebar with places, bookmarks, devices, network and tags
- Copy, move, link, duplicate and delete, with progress, pause, conflict questions, undo and redo
- Trash shared with other programs, on every disk, with restore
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
- File dialogs of other programs through xdg-desktop-portal, and a file chooser for scripts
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
| `just install-portal` | Show the [file dialogs of other programs](#file-dialogs-of-other-programs) |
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
      --choose           Choose a file, see zestfiles --choose --help
      --service          Answer org.freedesktop.FileManager1 on the session bus
      --portal           Show the file dialogs of other programs, for the portal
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
| Drag on empty space | Select items inside the frame |
| `Ctrl` click, `Shift` click | Add one item, add everything up to the item |
| `Ctrl` and wheel | Zoom |
| Back and forward buttons | Back and forward |

Dropping files moves them on the same disk and copies them to another disk or the network. Hold `Shift` to move, `Ctrl` to copy, and `Ctrl+Shift` or `Alt` to link. With `ask-on-drop = true`, a menu asks when no key is held.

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

These keys are fixed: the arrow keys, `Home`, `End`, `PageUp` and `PageDown` move the selection and extend it with `Shift`. `Space` shows or hides the preview, `Ctrl+Space` adds or removes the current item. Typing letters jumps to a name.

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
| `columns` | `["name", "size", "type", "modified"]` | Columns of the details view. Each is a name, or `{ column = "size", width = 90 }` with a width from 40 to 1200. Names: `name`, `size`, `modified`, `created`, `accessed`, `type`, `extension`, `owner`, `group`, `permissions`, `link-target`, `location`, `git-status`. `name` is always shown |
| `thumbnails` | `true` | Show thumbnails |
| `remote-thumbnails` | `false` | Also make thumbnails in network folders |
| `thumbnail-limit-mb` | `200` | No thumbnails for files larger than this, in MiB |
| `git-status` | `true` | Show changes in git repositories |
| `folder-counts` | `true` | Show the number of items of folders as their size |
| `date-style` | `"relative"` | `relative`, `iso`, `long` or `{ custom = "%Y-%m-%d" }` with [these codes](https://docs.rs/chrono/latest/chrono/format/strftime/) |
| `units` | `"binary"` | Sizes in `binary` (KiB), `decimal` (kB) or `bytes` |
| `show-extensions` | `true` | Show file name extensions |

### `[view.sort]`

This can also be written as `sort = { key = "size" }` in `[view]`.

| Key | Default | Meaning |
| --- | --- | --- |
| `key` | `"name"` | `name`, `size`, `modified`, `created`, `accessed`, `type`, `extension`, `owner`, `group` or `permissions` |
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

## File dialogs of other programs

Programs that use xdg-desktop-portal, such as browsers and Flatpak programs, can show zestfiles to open, save and upload files. Hyprland has no file dialog of its own, so these come from the GTK or KDE portal otherwise.

After `just install`, run this with the same `prefix`:

```sh
just install-portal
```

This adds `zestfiles.portal` and a D-Bus service file. It does not change settings. To choose zestfiles, put this into `~/.config/xdg-desktop-portal/hyprland-portals.conf`:

```ini
[preferred]
default=hyprland;gtk
org.freedesktop.impl.portal.FileChooser=zestfiles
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

To go back, remove the line with `zestfiles` from the settings file, run `just uninstall-portal`, and restart the portal as above.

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

It is the normal window without tabs, split view and trash, with a bar for the name, filter and choices. Files that do not match the filter are hidden.

| Key or action | Result |
| --- | --- |
| Double click, `Enter` | Choose the file, or open the folder |
| `Ctrl+Enter` | Same as the button in the bar |
| `Escape` | Close a menu, search or filter, then cancel |
| `Tab`, `Shift+Tab` | From the name to the files and back |
| `~/name`, `/folder/name` or `file://` in the name field | A file in another folder. A folder opens |

- Choosing a folder without a selected one returns the folder that is shown
- Saving over an existing file asks first. With `--save-file`, a file whose name is taken gets a number instead
- Dropping a file from another window selects it. It is not copied or moved
- Only files on this computer and in mounted network folders can be chosen
- Size, last folder and views are kept in their own file. The last session and `config.toml` are not changed

## Files

| Path | Contents |
| --- | --- |
| `~/.config/zestfiles/config.toml` | Settings |
| `~/.config/zestfiles/themes/` | Themes |
| `~/.local/state/zestfiles/session.toml` | Last session and the views of up to 500 folders |
| `~/.local/state/zestfiles/chooser.toml` | Size, last folder and views of the file chooser |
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
| `data` | Desktop file, service files, portal file, icon and completions |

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
