#!/bin/bash
set -euo pipefail

source=$(cd "$(dirname "$0")/../.." && pwd)
work="${CARGO_TARGET_DIR:-$source/target}/real"
image=Arch-Linux-x86_64-cloudimg.qcow2
mirror=https://geo.mirror.pkgbuild.com/images/latest
port=${ZESTFILES_TEST_PORT:-2298}

for program in qemu-system-x86_64 qemu-img curl ssh ssh-keygen; do
  command -v "$program" > /dev/null || {
    echo "$program is not installed" >&2
    exit 1
  }
done
[ -w /dev/kvm ] || {
  echo "/dev/kvm cannot be used" >&2
  exit 1
}

mkdir -p "$work/seed"
cd "$work"

checked() {
  [ -f "$image" ] && [ -f "$image.SHA256" ] && sha256sum --check --status "$image.SHA256"
}
checked || {
  echo "Downloading the system image"
  curl -sSfL -o "$image" "$mirror/$image"
  curl -sSfL -o "$image.SHA256" "$mirror/$image.SHA256"
  checked || {
    echo "The checksum of $image is wrong" >&2
    exit 1
  }
}

built() {
  (cd "$source" && cargo "$@" --locked --message-format=json) |
    sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -1
}
tests_program=$(built test --test ui --no-run)
program=$(built build --bin zestfiles)

rm -f disk.qcow2 ./*.img key key.pub
ssh-keygen -q -t ed25519 -N '' -C test -f key
printf 'instance-id: zestfiles-test\nlocal-hostname: zestfiles-test\n' > seed/meta-data
cat > seed/user-data << CONF
#cloud-config
users:
  - name: tester
    sudo: "ALL=(ALL) NOPASSWD:ALL"
    shell: /bin/bash
    ssh_authorized_keys: ["$(cat key.pub)"]
CONF
qemu-img create -q -f qcow2 -b "$image" -F qcow2 disk.qcow2 24G

sticks=()
stick() {
  truncate -s "$2" "$1.img"
  sticks+=(
    -drive "file=$1.img,if=none,id=$1,format=raw,cache=unsafe"
    -device "usb-storage,bus=usb.0,drive=$1,removable=on,serial=$1"
  )
}
stick fat 6G
stick exfat 512M
stick ntfs 512M
stick crypt 64M
stick small 24M

qemu-system-x86_64 -machine q35,accel=kvm -cpu host -smp "$(nproc)" -m 4G \
  -display none -serial file:serial.log \
  -drive file=disk.qcow2,if=none,id=disk,cache=unsafe -device virtio-blk-pci,drive=disk,bootindex=0 \
  -drive if=none,id=seed,format=raw,read-only=on,file.driver=vvfat,file.dir=seed,file.label=CIDATA \
  -device virtio-blk-pci,drive=seed \
  -netdev "user,id=net,hostfwd=tcp:127.0.0.1:$port-:22" -device virtio-net-pci,netdev=net \
  -device qemu-xhci,id=usb,p2=8,p3=8 "${sticks[@]}" &
machine=$!
trap 'kill $machine 2> /dev/null; wait $machine 2> /dev/null; rm -f "$work"/disk.qcow2 "$work"/*.img' EXIT
trap 'exit 130' INT TERM

on() {
  ssh -q -i key -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o ConnectTimeout=5 -o ServerAliveInterval=15 -p "$port" tester@127.0.0.1 "$@"
}
ready() {
  local end=$((SECONDS + 300)) boot
  while [ $SECONDS -lt $end ] && kill -0 $machine 2> /dev/null; do
    boot=$(on cat /proc/sys/kernel/random/boot_id) && [ "$boot" != "${1:-}" ] && {
      echo "$boot"
      return
    }
    sleep 2
  done
  echo "The virtual machine does not answer" >&2
  tail -20 serial.log >&2
  exit 1
}

prepare() {
  on "bash setup.sh $1" > "$1.log" 2>&1 || {
    tail -20 "$1.log" >&2
    echo "Preparing the virtual machine failed at: $1" >&2
    exit 1
  }
}

started=$(ready)
on 'cat > setup.sh' < "$source/tests/real/setup.sh"
on 'cloud-init status --wait > /dev/null || true'
echo "Installing packages in the virtual machine"
prepare packages
on 'sudo systemctl reboot' || true
ready "$started" > /dev/null
echo "Preparing drives and servers"
prepare rest
on 'cat > zestfiles' < "$program"
prepare program
on 'cat > ui && chmod +x ui' < "$tests_program"

tests=${1:-real::}
on "export XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
timeout --kill-after=5 1200 ./ui --ignored --test-threads=1 '$tests' < /dev/null > log 2>&1
code=\$?
cat log
exit \$code" && code=0 || code=$?
if [ -n "${ZESTFILES_TEST_KEEP:-}" ]; then
  echo "The virtual machine runs until this script is stopped. To log in:"
  echo "  ssh -i $work/key -p $port -o UserKnownHostsFile=/dev/null tester@127.0.0.1"
  wait $machine || true
fi
exit "$code"
