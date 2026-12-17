#!/usr/bin/env python3
"""Test-only source replacing the camera and encoder at their pipe boundary."""
import itertools
import pathlib
import re
import signal
import struct
import sys
import time

signal.signal(signal.SIGUSR1, signal.SIG_IGN)
signal.signal(signal.SIGPIPE, signal.SIG_DFL)
data = pathlib.Path(__file__).with_name("sample.h264").read_bytes()
starts = [m.start() for m in re.finditer(b"\x00\x00\x00\x01\x09", data)]
assert len(starts) == 15
for i in itertools.cycle(range(len(starts))):
    frame = data[starts[i]:starts[i+1] if i+1 < len(starts) else None]
    sys.stdout.buffer.write(struct.pack("<Iq", len(frame), time.monotonic_ns() // 1000))
    sys.stdout.buffer.write(frame)
    sys.stdout.buffer.flush()
    time.sleep(1 / 15)
