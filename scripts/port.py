"""Adapt the selected Linux 7.3 patches to the pinned RevySR tree."""
from pathlib import Path
import subprocess
import sys

patches = Path(sys.argv[1]) / 'pkgs/sg2002/linux-mainline/patches'
for number in (13, 14, 15, 31, 32, 33, 34, 35, 37, 38):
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
