use super::dialog::{Dialog, Password, PasswordFor, PreferencesPage};
use super::effect::Effect;
use super::ids;
use super::menu::Menu;
use super::message::{OpenIn, SidebarItem, SidebarMessage};
use super::{App, ToastKind, drives};
use std::path::{Path, PathBuf};
use zestfiles_core::devices::Device;
use zestfiles_core::nav::Location;
use zestfiles_core::network::{Host, Protocol};
use zestfiles_core::places::Bookmark;
use zestfiles_core::search::SearchChange;

impl App {
    pub fn discover(&mut self) {
        if self.sidebar.discovering {
            return;
        }
        self.sidebar.discovering = true;
        self.effects.push(Effect::Discover);
    }

    pub fn servers(&self) -> Vec<Host> {
        self.config
            .servers
            .iter()
            .map(|server| Host {
                name: if server.name.is_empty() {
                    server.uri.clone()
                } else {
                    server.name.clone()
                },
                uri: server.uri.clone(),
                protocol: match server.uri.split(':').next().unwrap_or_default() {
                    "smb" => Protocol::Smb,
                    "sftp" | "ssh" => Protocol::Sftp,
                    "nfs" => Protocol::Nfs,
                    "ftp" => Protocol::Ftp,
                    "ftps" => Protocol::Ftps,
                    "afp" => Protocol::Afp,
                    "mtp" => Protocol::Mtp,
                    "dav" => Protocol::Dav,
                    "davs" => Protocol::Davs,
                    _ => Protocol::Other,
                },
            })
            .collect()
    }

    pub(super) fn save_bookmarks(&mut self, bookmarks: Vec<Bookmark>) {
        if let Some(problem) = self.sidebar.bookmarks_problem.clone() {
            self.toast(ToastKind::Error, problem);
            return;
        }
        let before = std::mem::replace(&mut self.sidebar.bookmarks, bookmarks.clone());
        self.sidebar.bookmark_saves += 1;
        self.effects.push(Effect::SaveBookmarks(before, bookmarks));
    }

    pub fn can_eject(&self, device: &Device) -> bool {
        device.ejectable && !device.system && (device.mount.is_none() || self.can_unmount(device))
    }

    pub fn can_unmount(&self, device: &Device) -> bool {
        !device.system
            && device
                .mount
                .as_ref()
                .is_some_and(|mount| !self.env.home.starts_with(mount))
    }

    pub fn shows_place(&self, location: &Location) -> bool {
        if self.chooser.is_some() && *location == Location::Trash {
            return false;
        }
        !self
            .config
            .interface
            .hidden_places
            .contains(&location.to_text())
    }

    pub fn tree_roots(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = [self.env.home.clone(), PathBuf::from("/")]
            .into_iter()
            .filter(|root| self.shows_place(&Location::Path(root.clone())))
            .collect();
        roots.dedup();
        roots
    }

    pub fn tree_root_of(&self, folder: &Path) -> Option<PathBuf> {
        self.tree_roots()
            .into_iter()
            .find(|root| folder.starts_with(root))
    }

    pub(super) fn follow_in_tree(&mut self) -> bool {
        let folder = self
            .pane()
            .folder()
            .filter(|_| self.config.interface.tree)
            .map(Path::to_path_buf);
        if folder == self.sidebar.followed {
            return false;
        }
        self.sidebar.followed = folder;
        self.reveal_in_tree()
    }

    fn reveal_in_tree(&mut self) -> bool {
        let Some(folder) = self.sidebar.followed.clone() else {
            return false;
        };
        let Some(root) = self.tree_root_of(&folder) else {
            return false;
        };
        let hidden = self.config.view.show_hidden;
        let mut opened = false;
        for ancestor in folder
            .ancestors()
            .take_while(|ancestor| ancestor.starts_with(&root))
            .filter(|ancestor| *ancestor != folder || folder == root)
        {
            let ancestor = ancestor.to_path_buf();
            if self.sidebar.tree_open.insert(ancestor.clone()) {
                opened = true;
                self.effects.push(Effect::Tree(ancestor, hidden));
            }
        }
        opened
    }

    pub(super) fn sidebar_message(&mut self, message: SidebarMessage) {
        let hidden = self.config.view.show_hidden;
        match message {
            SidebarMessage::Open(open, item) => {
                self.menu = None;
                self.open_sidebar(open, item);
            }
            SidebarMessage::OpenBehind(item) => {
                self.menu = None;
                let open = if self.config.behaviour.middle_click_opens_tab {
                    OpenIn::NewTab
                } else {
                    OpenIn::NewWindow
                };
                let active = self.active;
                self.open_sidebar(open, item);
                self.active = active;
                self.thumbs_stale = true;
            }
            SidebarMessage::Menu(item, point) => {
                self.menu = Some(Menu::new(point, self.sidebar_menu(&item)));
            }
            SidebarMessage::ToggleSection(section) => self.toggle_section(section),
            SidebarMessage::Hidden(message) => self.hidden_message(message),
            SidebarMessage::Preferences => {
                self.menu = None;
                self.open_preferences(PreferencesPage::Sidebar);
            }
            SidebarMessage::AddBookmark(path) => {
                let bookmark = Bookmark::for_path(&path);
                if !self
                    .sidebar
                    .bookmarks
                    .iter()
                    .any(|known| known.uri == bookmark.uri)
                {
                    let mut bookmarks = self.sidebar.bookmarks.clone();
                    bookmarks.push(bookmark);
                    self.save_bookmarks(bookmarks);
                }
            }
            SidebarMessage::RemoveBookmark(uri) => {
                let mut bookmarks = self.sidebar.bookmarks.clone();
                bookmarks.retain(|bookmark| bookmark.uri != uri);
                self.save_bookmarks(bookmarks);
            }
            SidebarMessage::RenameBookmark(uri) => {
                if let Some(bookmark) = self
                    .sidebar
                    .bookmarks
                    .iter()
                    .find(|bookmark| bookmark.uri == uri)
                {
                    let name = bookmark.title();
                    self.dialogs.push(Dialog::BookmarkName { uri, name });
                    self.effects
                        .push(Effect::SelectText(ids::dialog(), usize::MAX));
                }
            }
            SidebarMessage::MoveBookmark { uri, by } => {
                let mut bookmarks = self.sidebar.bookmarks.clone();
                if let Some(at) = bookmarks.iter().position(|known| known.uri == uri) {
                    let to = (at as i32 + by).clamp(0, bookmarks.len() as i32 - 1) as usize;
                    let bookmark = bookmarks.remove(at);
                    bookmarks.insert(to, bookmark);
                    self.save_bookmarks(bookmarks);
                }
            }
            SidebarMessage::RenameSearch(name) => {
                self.dialogs.push(Dialog::SearchName {
                    from: name.clone(),
                    name,
                });
                self.effects
                    .push(Effect::SelectText(ids::dialog(), usize::MAX));
            }
            SidebarMessage::RemoveSearch(name) => {
                self.effects
                    .push(Effect::ChangeSearches(SearchChange::Remove(name)));
            }
            SidebarMessage::PlaceBookmark(uri, place) => self.place_bookmark(&uri, &place),
            SidebarMessage::Mount(device) => {
                self.menu = None;
                self.open_sidebar(OpenIn::Here, SidebarItem::Device(device));
            }
            SidebarMessage::Unmount(device) => {
                self.leave_mount(device.mount.as_deref());
                if self.sidebar.busy.insert(device.node.clone()) {
                    self.effects.push(Effect::Unmount(device));
                }
            }
            SidebarMessage::Eject(device) => {
                self.menu = None;
                let devices = self.sidebar.devices.iter().map(|(device, _)| device);
                for mount in drives::mounts_of_disk(devices, &device) {
                    self.leave_mount(Some(&mount));
                }
                if self.sidebar.busy.insert(device.node.clone()) {
                    self.effects.push(Effect::Eject(device));
                }
            }
            SidebarMessage::Disconnect(share) => {
                self.leave_mount(Some(&share.path));
                if self.sidebar.busy.insert(share.path.clone()) {
                    self.effects.push(Effect::Disconnect(share));
                }
            }
            SidebarMessage::RemoveServer(uri) => {
                self.change_config(|config| config.servers.retain(|server| server.uri != uri));
            }
            SidebarMessage::Discover => self.discover(),
            SidebarMessage::Refresh => {
                self.effects
                    .extend([Effect::LoadPlaces, Effect::LoadDevices, Effect::LoadShares]);
                let open: Vec<PathBuf> = self.sidebar.tree_open.iter().cloned().collect();
                if self.config.interface.tree {
                    self.effects
                        .extend(open.into_iter().map(|folder| Effect::Tree(folder, hidden)));
                }
            }
            SidebarMessage::Resized(width) => {
                self.config.interface.sidebar_width = width.clamp(120.0, 480.0);
                self.thumbs_stale = true;
            }
            SidebarMessage::PreviewResized(width) => {
                self.config.interface.preview_width = width.clamp(180.0, 700.0);
                self.thumbs_stale = true;
            }
            SidebarMessage::ResizeDone => self.save_config(),
            SidebarMessage::TreeToggle(folder) => {
                if self.sidebar.tree_open.remove(&folder) {
                    self.sidebar.tree.remove(&folder);
                } else {
                    self.sidebar.tree_open.insert(folder.clone());
                    self.effects.push(Effect::Tree(folder, hidden));
                }
                self.effects.push(Effect::Watch(self.watched()));
            }
        }
    }

    fn leave_mount(&mut self, mount: Option<&Path>) {
        self.menu = None;
        let Some(mount) = mount else {
            return;
        };
        let home = Location::Path(self.env.home.clone());
        let inside: Vec<u64> = self
            .panes()
            .filter(|pane| {
                self.real_folder(pane)
                    .is_some_and(|folder| folder.starts_with(mount))
            })
            .map(|pane| pane.id)
            .collect();
        self.sidebar
            .tree_open
            .retain(|folder| !folder.starts_with(mount));
        self.sidebar
            .tree
            .retain(|folder, _| !folder.starts_with(mount));
        self.close_folders_in(mount);
        for id in inside {
            let elsewhere = self
                .find_pane(id)
                .is_some_and(super::pane::Pane::searches_elsewhere);
            if !(elsewhere && self.search_follows(id, home.clone())) {
                self.navigate(id, home.clone());
            }
        }
        self.effects.push(Effect::Watch(self.watched()));
    }

    fn open_sidebar(&mut self, open: OpenIn, item: SidebarItem) {
        match item {
            SidebarItem::Place(location) => self.go(open, location),
            SidebarItem::Tag(tag) => self.go(open, Location::Tag(tag)),
            SidebarItem::Folder(folder) => self.go(open, Location::Path(folder)),
            SidebarItem::Bookmark(bookmark) => match bookmark.path() {
                Some(path) => self.go(open, Location::Path(path)),
                None => self.connect(bookmark.uri, None, open),
            },
            SidebarItem::Share(share) if share.mounted => {
                self.go(open, Location::Path(share.path));
            }
            SidebarItem::Share(share) => {
                if self.sidebar.busy.insert(share.path.clone()) {
                    let open = self.asked_here(open);
                    self.effects.push(Effect::MountShare(share, open));
                }
            }
            SidebarItem::Host(host) => self.connect(host.uri, None, open),
            SidebarItem::Search(search) => self.open_saved_search(open, &search),
            SidebarItem::Device(device) if self.sidebar.busy.contains(&device.node) => {}
            SidebarItem::Device(device) => {
                if let Some(mount) = &device.mount {
                    self.go(open, Location::Path(mount.clone()));
                } else if device.locked {
                    self.dialogs.push(Dialog::Password(Password {
                        purpose: PasswordFor::Unlock(device),
                        password: String::new(),
                        shown: false,
                        wrong: false,
                        busy: false,
                    }));
                    self.effects.push(Effect::Focus(ids::dialog()));
                } else {
                    self.sidebar.busy.insert(device.node.clone());
                    let open = self.asked_here(open);
                    self.effects.push(Effect::Mount(device, open));
                }
            }
        }
    }
}
