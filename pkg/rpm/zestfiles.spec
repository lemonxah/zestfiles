%global debug_package %{nil}
%{!?cargo_target:%global cargo_target target}

Name:           zestfiles
Version:        0.1.2
Release:        1%{?dist}
Summary:        File browser for Wayland desktops

License:        MIT AND ISC
URL:            https://github.com/lemonxah/zestfiles
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  rust >= 1.97
BuildRequires:  cargo >= 1.97
BuildRequires:  gcc
BuildRequires:  desktop-file-utils

Requires:       hicolor-icon-theme
Requires:       libglvnd-egl
Requires:       libwayland-client
Requires:       libwayland-egl
Requires:       libxkbcommon
Requires:       vulkan-loader
Recommends:     7zip
Recommends:     bsdtar
Recommends:     curl
Recommends:     fuse3
Recommends:     gvfs
Recommends:     gvfs-fuse
Recommends:     gvfs-smb
Recommends:     librsvg2-tools
Recommends:     polkit
Recommends:     poppler-utils
Recommends:     udisks2
Recommends:     xdg-utils
Suggests:       avahi-tools
Suggests:       ffmpeg-free
Suggests:       git-core
Suggests:       plocate
Suggests:       unrar
Suggests:       xdg-desktop-portal

%description
Shows folders, archives, drives and network addresses in tabs and split
views. It can also show the file dialogs of other programs.

%prep
%autosetup

%build
export CARGO_TARGET_DIR=%{cargo_target}
export RUSTFLAGS="${RUSTFLAGS/-Cdebuginfo=2/-Cdebuginfo=0}"
cargo build --release --locked

%install
pkg/stage.sh %{buildroot}%{_prefix} %{cargo_target}/release
install -Dm644 assets/symbols/LICENSE LICENSE.symbols

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/zestfiles.desktop

%files
%license LICENSE LICENSE.symbols
%{_bindir}/zestfiles
%{_datadir}/applications/zestfiles.desktop
%{_datadir}/bash-completion/completions/zestfiles
%{_datadir}/dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service
%{_datadir}/dbus-1/services/zestfiles.FileManager1.service
%{_datadir}/fish/vendor_completions.d/zestfiles.fish
%{_datadir}/icons/hicolor/scalable/apps/zestfiles.svg
%{_datadir}/xdg-desktop-portal/portals/zestfiles.portal
%{_datadir}/zestfiles
