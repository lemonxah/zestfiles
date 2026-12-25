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

[doc("Answer org.freedesktop.FileManager1 with the installed program")]
install-service:
    install -Dm644 data/org.freedesktop.FileManager1.service {{ share }}/dbus-1/services/zestfiles.FileManager1.service
    sed -i 's|@program@|{{ program }}|' {{ share }}/dbus-1/services/zestfiles.FileManager1.service
    @echo "The session bus uses it after the next login, or after:"
    @echo "  dbus-send --session --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig"

[doc("Stop answering org.freedesktop.FileManager1")]
uninstall-service:
    rm -f {{ share }}/dbus-1/services/zestfiles.FileManager1.service

[doc("Remove the installed files, settings are kept")]
uninstall: uninstall-service
    rm -f {{ bin }}/zestfiles
    rm -f {{ share }}/applications/zestfiles.desktop
    rm -f {{ share }}/icons/hicolor/scalable/apps/zestfiles.svg
    rm -f {{ share }}/bash-completion/completions/zestfiles
    rm -f {{ share }}/fish/vendor_completions.d/zestfiles.fish
    rm -rf {{ share }}/zestfiles
    @if test -z {{ quote(destdir) }} && command -v update-desktop-database > /dev/null && test -d {{ share }}/applications; then update-desktop-database -q {{ share }}/applications; fi
    @echo "Uninstalled {{ program }}"
