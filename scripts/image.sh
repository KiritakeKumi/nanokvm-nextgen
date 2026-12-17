#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../work"
url=https://github.com/sipeed/NanoKVM/releases/download/v1.4.3/20260610_NanoKVM_Rev1_4_3.img
curl -fsSL --range 0-1048575 --max-filesize 1048576 --retry 4 "$url" -o prefix
python3 ../scripts/fip.py prefix fip.bin
cp ../board/boot.its .
mkimage -f boot.its boot.sd
dumpimage -l boot.sd
test "$(fdtget boot.sd /configurations default)" = config-sg2002_licheervnano_sd
truncate -s 64M boot.fat
mkfs.fat -F 16 -n BOOT boot.fat
mcopy -i boot.fat fip.bin boot.sd ::
mtype -i boot.fat ::fip.bin | cmp - fip.bin
mtype -i boot.fat ::boot.sd | cmp - boot.sd
root=buildroot/output/images/rootfs.ext4
e2fsck -fn "$root"
test "$(stat -Lc %s "$root")" = 201326592
truncate -s 257M nanokvm.img
sfdisk nanokvm.img <<'EOF'
label: dos
unit: sectors

start=2048, size=131072, type=c, bootable
start=133120, size=393216, type=83
EOF
dd if=boot.fat of=nanokvm.img bs=1M seek=1 conv=notrunc
dd if="$root" of=nanokvm.img bs=1M seek=65 conv=notrunc
sfdisk --verify nanokvm.img
xz -T2 -4 -c nanokvm.img > ../out/nanokvm.img.xz
cd ../out
xz -t nanokvm.img.xz
sha256sum nanokvm.img.xz > SHA256SUMS
