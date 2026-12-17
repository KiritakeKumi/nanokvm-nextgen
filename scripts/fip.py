"""Extract just the verified first-stage bundle from NanoKVM Rev1 4.3."""
import hashlib
import pathlib
import sys


def extract(prefix):
    # FAT16 first file starts at cluster 2, absolute LBA 101.
    data = prefix[101 * 512:101 * 512 + 440832]
    if hashlib.sha256(data).hexdigest() != (
        "f3e2a0f00b911c6996cabe43d7521fbf1114a01c6f7895cc154d18da3fd60e7a"
    ):
        raise ValueError("unexpected or incomplete NanoKVM v1.4.3 FIP")
    return data


if __name__ == "__main__":
    with open(sys.argv[1], "rb") as source:
        pathlib.Path(sys.argv[2]).write_bytes(extract(source.read(1024 * 1024)))
