#!/usr/bin/env bash
set -euo pipefail
base=$PWD
rustc --edition 2021 --test backend/annex_b.rs -o work/test-annex-b
work/test-annex-b
cd work/controller
for patch in ota-off-ui system-info-ui no-wlan-ui; do
    git apply "$base/board/$patch.patch"
done
python3 "$base/backend/patch.py"
CARGO_PROFILE_DEV_DEBUG=0 CARGO_NET_GIT_FETCH_WITH_CLI=true cargo build --locked -p leafkvm-server --no-default-features
(cd ui && npm ci --no-audit --no-fund && npm run build)
cd "$base/work"
npm install --no-fund --no-audit --ignore-scripts playwright-core@1.56.1
cp "$base/tests/playback.mjs" .
install -m755 "$base/tests/fixture.py" nanokvm-capture
ffmpeg -v error -f lavfi -i testsrc2=size=1920x1080:rate=15 -frames:v 15 \
    -c:v libx264 -profile:v baseline -preset ultrafast -x264-params aud=1:keyint=15 -f h264 sample.h264
export PATH="$PWD:$PATH"
controller/target/debug/leafkvm-server --http-bind 127.0.0.1:8080 \
    --config-dir "$PWD/config" --files-dir "$PWD/files" --control-socket "$PWD/ctl.sock" \
    --frontend-dir "$PWD/controller/ui/dist" > server.log 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT
if ! curl --retry 15 --retry-delay 1 --retry-connrefused -fsS http://127.0.0.1:8080/api/status ||
   ! node playback.mjs; then
    tail -60 server.log
    exit 1
fi
