prefix := env("PREFIX", home_directory() / ".local")
destdir := env("DESTDIR", "")
binary := "target/release/zestfiles"
program := prefix / "bin/zestfiles"
bin := quote(destdir + prefix / "bin")
share := quote(destdir + prefix / "share")

[doc("Check the format and the lints")]
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings

[doc("Run all tests")]
test:
    cargo test --workspace --locked --no-fail-fast

[doc("Run the tests with real drives and servers in a virtual machine")]
test-real tests="real::":
    tests/real/run.sh {{ quote(tests) }}

[doc("Build the release binary")]
build:
    cargo build --release --locked

[doc("Build and install into the prefix, ~/.local by default")]
install: build
    install -Dm755 {{ quote(binary) }} {{ bin }}/zestfiles
    install -Dm644 data/zestfiles.desktop {{ share }}/applications/zestfiles.desktop
    sed -i 's|Exec=zestfiles|Exec={{ program }}|' {{ share }}/applications/zestfiles.desktop
    install -Dm644 data/icons/zestfiles.svg {{ share }}/icons/hicolor/scalable/apps/zestfiles.svg
    install -Dm644 data/completions/zestfiles.bash {{ share }}/bash-completion/completions/zestfiles
    install -Dm644 data/completions/zestfiles.fish {{ share }}/fish/vendor_completions.d/zestfiles.fish
    install -Dm644 data/completions/zestfiles.zsh {{ share }}/zestfiles/zestfiles.zsh
    touch {{ share }}/icons/hicolor
    @if test -z {{ quote(destdir) }} && command -v update-desktop-database > /dev/null; then update-desktop-database -q {{ share }}/applications; fi
    @echo "Installed {{ program }}"
    @echo "To open folders with zestfiles, run:"
    @echo "  xdg-mime default zestfiles.desktop inode/directory"
    @echo "To show files in zestfiles when other programs ask for it, run:"
    @echo "  just prefix={{ prefix }} install-service"
    @echo "To choose files in zestfiles in other programs, run:"
    @echo "  just prefix={{ prefix }} install-portal"

[doc("Answer org.freedesktop.FileManager1 with the installed program")]
install-service:
    install -Dm644 data/org.freedesktop.FileManager1.service {{ share }}/dbus-1/services/zestfiles.FileManager1.service
    sed -i 's|@program@|{{ program }}|' {{ share }}/dbus-1/services/zestfiles.FileManager1.service
    @echo "The session bus uses it after the next login, or after:"
    @echo "  dbus-send --session --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig"

[doc("Stop answering org.freedesktop.FileManager1")]
uninstall-service:
    rm -f {{ share }}/dbus-1/services/zestfiles.FileManager1.service

[doc("Show the file dialogs of other programs with the installed program")]
install-portal:
    install -Dm644 data/zestfiles.portal {{ share }}/xdg-desktop-portal/portals/zestfiles.portal
    install -Dm644 data/org.freedesktop.impl.portal.desktop.zestfiles.service {{ share }}/dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service
    sed -i 's|@program@|{{ program }}|' {{ share }}/dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service
    @echo "To use it on Hyprland, put these lines into ~/.config/xdg-desktop-portal/hyprland-portals.conf:"
    @echo ""
    @echo "[preferred]"
    @echo "default=hyprland;gtk"
    @echo "org.freedesktop.impl.portal.FileChooser=zestfiles"
    @echo ""
    @echo "If the file exists, add only the last line below [preferred]. On other desktops the file is portals.conf."
    @echo "Then log in again, or run:"
    @echo "  dbus-send --session --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig"
    @echo "  systemctl --user restart xdg-desktop-portal"

[doc("Stop showing the file dialogs of other programs")]
uninstall-portal:
    rm -f {{ share }}/xdg-desktop-portal/portals/zestfiles.portal
    rm -f {{ share }}/dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service
    @echo "Remove the line with zestfiles from the files in ~/.config/xdg-desktop-portal"

[doc("Remove the installed files, settings are kept")]
uninstall: uninstall-service uninstall-portal
    rm -f {{ bin }}/zestfiles
    rm -f {{ share }}/applications/zestfiles.desktop
    rm -f {{ share }}/icons/hicolor/scalable/apps/zestfiles.svg
    rm -f {{ share }}/bash-completion/completions/zestfiles
    rm -f {{ share }}/fish/vendor_completions.d/zestfiles.fish
    rm -f {{ share }}/zestfiles/zestfiles.zsh
    @rmdir {{ share }}/zestfiles 2> /dev/null || true
    @if test -z {{ quote(destdir) }} && command -v update-desktop-database > /dev/null && test -d {{ share }}/applications; then update-desktop-database -q {{ share }}/applications; fi
    @echo "Uninstalled {{ program }}"

[doc("Release a version: just release [--alpha | --beta] [VERSION] [--dry-run]")]
release *args:
    @pkg/release.sh {{ args }}

[doc("Upload the released version to the Ubuntu PPA: just ppa [--rev N] [--no-upload] [--dry-run]")]
ppa *args:
    @pkg/deb/release-ppa.sh {{ args }}

[doc("Push the released version to the AUR, which just release already does for stable versions: just aur [--build] [--no-push]")]
aur *args:
    @pkg/arch/release-aur.sh {{ args }}
