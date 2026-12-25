#!/bin/bash
set -euo pipefail

if [ "$(uname -n)" != zestfiles-test ] || ! systemd-detect-virt --quiet --vm; then
  echo "This script formats drives and changes servers. It runs only in the virtual machine of tests/real/run.sh" >&2
  exit 1
fi

packages() {
  local list=(
    7zip avahi cifs-utils cryptsetup curl dosfstools exfatprogs fuse3 gnome-keyring gvfs
    gvfs-dnssd gvfs-mtp gvfs-nfs gvfs-smb libarchive libsecret nfs-utils ntfs-3g ntfsprogs
    polkit poppler python-pyftpdlib rclone samba ttf-fira-sans udisks2 util-linux xdg-utils
  )
  sudo pacman -Syu --noconfirm --noprogressbar --needed "${list[@]}"
}

stick() {
  readlink -f "/dev/disk/by-id/usb-QEMU_QEMU_HARDDISK_$1-0:0"
}

sticks() {
  sudo mkfs.vfat -F 32 -n FATSTICK "$(stick fat)"
  sudo mkfs.exfat -L EXSTICK "$(stick exfat)"
  sudo mkfs.ntfs -Q -F -L NTSTICK "$(stick ntfs)"
  sudo mkfs.ext4 -q -F -L SMALL -E root_owner=1000:1000 "$(stick small)"
  local crypt
  crypt=$(stick crypt)
  printf orange | sudo cryptsetup luksFormat --batch-mode --type luks2 --pbkdf pbkdf2 --label CRYPTED "$crypt" -
  printf orange | sudo cryptsetup open "$crypt" new -
  sudo mkfs.ext4 -q -L SECRET -E root_owner=1000:1000 /dev/mapper/new
  sudo cryptsetup close new
  sudo udevadm trigger --subsystem-match=block --settle
}

servers() {
  sudo mkdir -p /srv/share /srv/nfs /srv/public
  sudo chown tester:tester /srv/share /srv/nfs /srv/public
  echo tester:orange | sudo chpasswd
  sudo tee /etc/samba/smb.conf > /dev/null << 'CONF'
[global]
  server role = standalone server
  map to guest = Bad User
[files]
  path = /srv/share
  valid users = tester
  read only = no
[public]
  path = /srv/public
  guest ok = yes
  read only = no
  force user = tester
CONF
  printf 'orange\norange\n' | sudo smbpasswd -s -a tester
  echo 'PasswordAuthentication yes' | sudo tee /etc/ssh/sshd_config.d/00-test.conf > /dev/null
  echo '/srv/nfs 127.0.0.1(rw,sync,insecure,no_subtree_check,all_squash,anonuid=1000,anongid=1000)' | sudo tee /etc/exports > /dev/null
  sudo systemctl enable --quiet smb nfs-server
  sudo systemctl restart smb nfs-server sshd
  sudo tee /etc/polkit-1/rules.d/00-test.rules > /dev/null << 'CONF'
polkit.addRule(function(action, subject) {
  var known = ["org.freedesktop.udisks2.", "org.freedesktop.login1.inhibit"];
  if (known.some(function(start) { return action.id.indexOf(start) == 0; }))
    return polkit.Result.YES;
  if (action.id == "org.freedesktop.policykit.exec") {
    var program = action.lookup("program");
    if (program == "/usr/local/bin/zestfiles")
      return polkit.Result.YES;
    if (program == "/usr/local/bin/zestfiles-refused")
      return polkit.Result.NO;
  }
});
CONF
  cat > ~/ftp.py << 'CONF'
from pyftpdlib.authorizers import DummyAuthorizer
from pyftpdlib.handlers import FTPHandler
from pyftpdlib.servers import FTPServer

users = DummyAuthorizer()
users.add_user("tester", "orange", "/srv/share", perm="elradfmwMT")
FTPHandler.authorizer = users
FTPServer(("127.0.0.1", 2121), FTPHandler).serve_forever()
CONF
  sudo loginctl enable-linger tester
  systemd-run --quiet --user --unit test-ftp python -I ~/ftp.py
  systemd-run --quiet --user --unit test-dav rclone serve webdav --dir-cache-time 0s \
    --addr 127.0.0.1:8088 --user tester --pass orange /srv/share
  printf login | gnome-keyring-daemon --unlock --components=secrets > /dev/null
}

program() {
  sudo install -m 755 ~/zestfiles /usr/local/bin/zestfiles
  sudo ln -f /usr/local/bin/zestfiles /usr/local/bin/zestfiles-refused
  sudo ln -f /usr/local/bin/zestfiles /usr/local/bin/zestfiles-asks
}

case "${1:-}" in
  packages) packages ;;
  rest)
    sticks
    servers
    sudo touch /etc/zestfiles-test-machine
    ;;
  program) program ;;
  *)
    echo "usage: setup.sh packages|rest|program" >&2
    exit 2
    ;;
esac
