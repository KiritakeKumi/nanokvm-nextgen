"""Adapt the selected Linux 7.3 patches to the pinned RevySR tree."""
from pathlib import Path
import subprocess
import sys

patches = Path(sys.argv[1]) / 'pkgs/sg2002/linux-mainline/patches'
# Drop damaged CSI frames without tearing down the capture queue.
# VPSS runs on normal DMA ops so it can import buffers from both devices.
# Include the session/fabric clock and probe IRQ fixes before enabling it.
for number in (13, 14, 15, 31, 32, 33, 34, 35, 37, 38,
               45, 50, 51, 52, 63, 66, 67, 68, 81):
    patch, = patches.glob(f'{number:04}-*.patch')
    text = patch.read_text(encoding='utf-8')
    if number == 13:
        # Keep the target kernel's handling of SG2042 internal RX delay.
        text = text.replace(' #include <linux/mod_devicetable.h>', ' #include <linux/platform_device.h>')
        start = text.index(' \tif (data && data->has_internal_rx_delay)')
        end = text.index('@@ -67', start)
        text = text[:start] + ' \tif (data)\n \t\tplat_dat->has_internal_rx_delay = data->has_internal_rx_delay;\n \n' + text[end:]
    if number == 32:
        text = text.replace('devm_kzalloc(dev, sizeof(*lt6911uxe), GFP_KERNEL)',
                            'devm_kzalloc_obj(dev, *lt6911uxe)')
    print('Applying', patch.name, flush=True)
    subprocess.run(['git', 'apply', '--whitespace=nowarn', '-'],
                   input=text.encode(), check=True)

# A missing or failed fabric clock must stop probe/resume before any MMIO.
subprocess.run(["git", "apply", str(Path(__file__).resolve().parents[1] / "board/vpss-clocks.patch")], check=True)

# Linux 7.4 takes optional client info before the subdevice state.
bridge = Path("drivers/media/i2c/lt6911uxe.c")
source = bridge.read_text()
signature = "static int lt6911uxe_set_format(struct v4l2_subdev *sd,\n"
call = "lt6911uxe_set_format(sd, state, &fmt)"
if source.count(signature) != 2 or source.count(call) != 1:
    raise ValueError("Unexpected LT6911UXE format API")
source = source.replace(signature, signature + "\t\t\t\tconst struct v4l2_subdev_client_info *ci,\n", 1)
bridge.write_text(source.replace(call, "lt6911uxe_set_format(sd, NULL, state, &fmt)"))

subprocess.run(["git", "apply", str(Path(__file__).resolve().parents[1] / "board/lt6911c.patch")], check=True)

# LeafKVM's HID overwrite mode: report writes never block, and only the
# newest state is parked per report ID. The server's configfs backend
# requires the `overwrite` function attribute.
subprocess.run(["git", "apply", str(Path(__file__).resolve().parents[1] / "board/f_hid-overwrite.patch")], check=True)

# SG2002 public eFuse reader: derives Sipeed's stable Ethernet MAC from the
# factory UID (same 48:da:35:6f:xx:xx address as vendor firmware).
subprocess.run(["git", "apply", str(Path(__file__).resolve().parents[1] / "board/mac-efuse.patch")], check=True)
