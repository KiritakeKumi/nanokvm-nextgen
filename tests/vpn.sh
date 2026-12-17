#!/usr/bin/env bash
# Exercise the image's init scripts with fake daemons and private directories.
set -euo pipefail
overlay=$(cd "$(dirname "$0")/../overlay" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
mkdir -p run bin userdata/{latchet,tailscale} logs
for script in "$overlay/etc/vpn-service.sh" "$overlay"/etc/init.d/S9*; do
    sed -e 's|/userdata/|./userdata/|g' -e 's|/usr/bin/|./bin/|g' \
        -e 's|/var/log/|./logs/|g' -e 's|/run/|./run/|g' \
        -e 's|/etc/vpn-service.sh|./vpn-service.sh|' "$script" > "${script##*/}"
done
cat > bin/latchet <<'EOF'
#!/bin/sh
printf '%s' "$LATCHET_JOIN" > received
EOF
printf '#!/bin/sh\ntouch started\n' > bin/tailscaled
chmod +x bin/*
sh S90tailscale start
sh S91latchet start
test ! -e run/tailscaled.pid && test ! -e run/latchet.pid || exit 1
touch userdata/latchet/enabled userdata/latchet/join
sh S91latchet start
test ! -e run/latchet.pid
printf '%s' 'dummy$(touch evaluated)' > userdata/latchet/join
sh S91latchet start
touch userdata/tailscale/enabled
sh S90tailscale start
for i in {1..50}; do
    if test -f started && test -s received; then break; fi
    sleep 0.1
done
cmp received userdata/latchet/join
test ! -e evaluated
test -f started
printf '1\n' > run/latchet.pid
if sh S91latchet status; then exit 1; fi
sh S91latchet stop
test ! -e run/latchet.pid
echo 'VPN init checks passed'
