#!/bin/sh
# Run on the original NanoKVM. Only read existing kernel state.
for f in /etc/kvm/hw /proc/lontium/status /proc/device-tree/model; do
    if [ -r "$f" ]; then
        echo "[$f]"
        tr '\000' '\n' < "$f"
        echo
    fi
done
uname -r
for dir in /sys/bus/i2c/devices/*-*; do
    [ -r "$dir/name" ] || continue
    echo "${dir##*/} $(cat "$dir/name") $(readlink "$dir/driver")"
    for key in compatible reg reset-gpios irq-gpios interrupts; do
        f="$dir/of_node/$key"
        [ -r "$f" ] || continue
        echo "$key"
        od -An -tx1 "$f"
    done
done
for f in /proc/cvitek/vi /proc/cvitek/mipi_rx /proc/cvitek/cif; do
    if [ -r "$f" ]; then
        echo "[$f]"
        head -n 80 "$f"
    fi
done
grep -Ei 'cif|vi_|sns|lontium|vcodec|mipi' /proc/modules || :
