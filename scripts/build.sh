#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
base=$PWD
w=$base/work
mkdir -p "$w" out
jobs=$(nproc)
kernel=a4295508e48e8e8110d29f4f2984c45db6f65c62
br=0141ca3fa5302c0c3c583cb898bd3f8792bced69
ui=590ead91eecdbcd8f69690f6ef1052a6576bf501
ports=d51b3a30d6f04be867ba68a4e5888fc125deecb6

fetch() {
    local repo=$1 rev=$2 target=$3
    echo "Fetching $repo at $rev"
    git init -q "$w/$target"
    (
        cd "$w/$target"
        git remote add origin "https://github.com/$repo.git"
        git fetch -q --depth=1 --no-tags origin "$rev"
        git checkout -q --detach FETCH_HEAD
        test "$(git rev-parse HEAD)" = "$rev"
    )
}

root=$w/root
build_kernel() (
    cp -r overlay "$root"
    fetch georgewhewell/nixos-nanokvm "$ports" ports
    fetch RevySR/linux "$kernel" linux
    cd "$w/linux"
    python3 "$base/scripts/port.py" "$w/ports"
    export ARCH=riscv CROSS_COMPILE=riscv64-linux-gnu-
    local_make=(make)
    if [[ ${NANOKVM_KERNEL_CCACHE:-0} == 1 ]]; then
        local_make+=("CC=ccache ${CROSS_COMPILE}gcc" "HOSTCC=ccache gcc" "HOSTCXX=ccache g++")
        ccache --zero-stats
    fi
    dts=arch/riscv/boot/dts/sophgo
    cp "$base/board/"{sg2002-nanokvm.dts,capture.dtsi} "$dts/"
    echo 'dtb-$(CONFIG_ARCH_SOPHGO) += sg2002-nanokvm.dtb' >> "$dts/Makefile"
    KCONFIG_ALLCONFIG="$base/board/linux.config" "${local_make[@]}" alldefconfig
    for opt in ARCH_SOPHGO PINCTRL_SOPHGO_SG2002 CLK_SOPHGO_CV1800 CMDLINE_FORCE \
        MMC_SDHCI_OF_DWCMSHC EXT4_FS MUX_MMIO TUN IP_MULTIPLE_TABLES DMA_CMA DWMAC_SOPHGO USB_CONFIGFS_F_HID \
        VIDEO_LT6911UXE VIDEO_SOPHGO_SG2002_CSI GPIO_DWAPB I2C_DESIGNWARE_PLATFORM; do
        grep -qx "CONFIG_$opt=y" .config || { echo "Missing $opt"; exit 1; }
    done
    grep -qx CONFIG_VIDEO_CODA=m .config
    grep -qx CONFIG_VIDEO_WAVE4_VPU=m .config
    grep -qx CONFIG_PM=y .config
    grep -qx CONFIG_VIDEO_SOPHGO_SG2002_VPSS=m .config
    "${local_make[@]}" -j"$jobs" sophgo/sg2002-nanokvm.dtb Image modules
    if [[ $1 == --bridge || $1 == --kernel-with-bridge ]]; then
        # Alternative name lets an existing 7.4-rc4 system rebind without reflashing.
        mkdir "$w/bridge"
        sed 's/\.name = "lt6911uxe"/.name = "nano-lt6911c"/' \
            drivers/media/i2c/lt6911uxe.c > "$w/bridge/nano_lt6911c.c"
        echo 'obj-m := nano_lt6911c.o' > "$w/bridge/Makefile"
        "${local_make[@]}" M="$w/bridge" modules
        cp "$w/bridge/nano_lt6911c.ko" "$base/out/"
    fi
    if [[ ${NANOKVM_KERNEL_CCACHE:-0} == 1 ]]; then
        ccache --show-stats
    fi
    if [[ $1 == --bridge ]]; then exit 0; fi
    "${local_make[@]}" INSTALL_MOD_PATH="$root" INSTALL_MOD_STRIP=1 modules_install
    release=$("${local_make[@]}" -s kernelrelease)
    test -f "$root/lib/modules/$release/kernel/drivers/media/platform/sophgo/sg2002-vpss.ko"
    unlink "$root/lib/modules/$release/build" || :
    depmod -b "$root" "$release"
    cp arch/riscv/boot/Image "$w/"
    cp "$dts/sg2002-nanokvm.dtb" "$w/nanokvm.dtb"
    cp .config "$base/out/linux.config"
)
case ${1:-} in
    '') build_kernel '' ;;
    --bridge|--kernel-with-bridge) build_kernel "$1"; exit 0 ;;
    --userspace) test -s "$w/Image" && test -s "$w/nanokvm.dtb" && test -s out/linux.config || exit 1 ;;
    *) echo "Unknown build mode: $1" >&2; exit 2 ;;
esac
fetch leafkvm/controller "$ui" controller
(
    cd "$w/controller"
    # This firmware is not distributed through LeafKVM's prod server; hide
    # the updater that would only fail there.
    git apply "$base/board/ota-off-ui.patch"
    git apply "$base/board/system-info-ui.patch"
    git apply "$base/board/no-wlan-ui.patch"
    python3 "$base/backend/patch.py"
    cd ui
    npm ci --no-audit --no-fund
    npm run build
    test -s dist/index.html
)
mkdir -p "$root/www"
cp -r "$w/controller/ui/dist" "$root/www/static"
cp "$w/controller/ui/LICENSE" "$root/www/static/LICENSE-UI"
cp "$w/controller/crates/LICENSE" "$root/www/static/LICENSE-SERVER"
printf 'SW_VERSION=%s\nFIRMWARE_LABEL=nanokvm-%s\n' "$(git show -s --format=%ct)" "$(git rev-parse --short=12 HEAD)" > "$root/etc/nanokvm-version"
chmod +x "$root/usr/bin/get-system-version" "$root/etc/init.d/"S* "$root/usr/bin/"kvm-*

fetch buildroot/buildroot "$br" buildroot
cp board/buildroot.config "$w/defconfig"
echo "BR2_ROOTFS_OVERLAY=\"$root\"" >> "$w/defconfig"
echo "BR2_PACKAGE_BUSYBOX_CONFIG_FRAGMENT_FILES=\"$base/board/busybox.config\"" >> "$w/defconfig"
if [[ -n ${BR2_CCACHE_DIR:-} ]]; then
    printf '%s\n' 'BR2_CCACHE=y' 'BR2_CCACHE_INITIAL_SETUP="--max-size=750M --zero-stats"' >> "$w/defconfig"
fi
make -C "$w/buildroot" BR2_DEFCONFIG="$w/defconfig" defconfig
if [[ -n ${BR2_CCACHE_DIR:-} ]]; then
    grep -qx BR2_CCACHE=y "$w/buildroot/.config"
fi
make -C "$w/buildroot" BR2_JLEVEL="$jobs" libopenssl
bash scripts/server.sh

# VPN clients are shipped preinstalled; image builds do not depend on
# the target being online.
(
    cd "$w"
    curl -fsSL --retry 4 https://pkgs.tailscale.com/stable/tailscale_1.106.6_riscv64.tgz -o tailscale.tgz
    test "$(sha256sum tailscale.tgz | cut -d' ' -f1)" = "7412ded7d6a69540fd677395d421c843413c5d1d498005ff07a6608c2057e61a"
    mkdir -p tailscale
    tar -xzf tailscale.tgz -C tailscale --strip-components=1
    install -Dm755 tailscale/tailscaled "$root/usr/bin/tailscaled"
    install -Dm755 tailscale/tailscale "$root/usr/bin/tailscale"
    curl -fsSL --retry 4 https://get.latchet.dev/0.2.0/latchet-linux-riscv64.tar.gz -o latchet.tgz
    test "$(sha256sum latchet.tgz | cut -d' ' -f1)" = "1a8dbdc37e120dea50a4f9858d7d68fc93637450c2c3b6c8afa073f4251a2afe"
    mkdir -p latchet
    tar -xzf latchet.tgz -C latchet
    install -Dm755 latchet/latchet "$root/usr/bin/latchet"
)

fw=https://raw.githubusercontent.com/sophgo/ramdisk/1ec8fcb63a358c17c369bac38eb42dc16f30a3bb/rootfs/common_musl_riscv64/usr/share/fw_vcodec
(
    cd "$w"
    for blob in coda980.bin monet.bin; do
        curl -fsSL --retry 4 "$fw/$blob" -o "$blob"
    done
    sha256sum -c "$base/board/firmware.sha256"
    install -Dm644 coda980.bin "$root/lib/firmware/cnm/coda980.bin"
    install -Dm644 monet.bin "$root/lib/firmware/cnm/wave420l_codec_fw.bin"
)

make -C "$w/buildroot" BR2_JLEVEL="$jobs"
if [[ -n ${BR2_CCACHE_DIR:-} ]]; then
    make -C "$w/buildroot" ccache-stats
fi
cp "$w/buildroot/.config" out/buildroot.config
test -x "$w/buildroot/output/target/usr/bin/v4l2-ctl"
test -x "$w/buildroot/output/target/usr/bin/media-ctl"
target=$w/buildroot/output/target
test -x "$target/usr/sbin/dropbear"
test -x "$target/etc/init.d/S50dropbear"
test -x "$target/usr/bin/leafkvm-server"
test -x "$target/usr/bin/nanokvm-capture"
for bin in tailscaled tailscale latchet; do
    test -x "$target/usr/bin/$bin"
done
test -r "$target/etc/vpn-service.sh"
test -x "$target/etc/init.d/S90tailscale"
test -x "$target/etc/init.d/S91latchet"
grep -qx 'BR2_TARGET_GENERIC_ROOT_PASSWD="root"' out/buildroot.config
bash scripts/image.sh
