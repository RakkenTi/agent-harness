"""Inspect a pinned Apple Silicon candidate offline. Never install or launch it."""
import argparse
import hashlib
from pathlib import Path
import plistlib
import re
import stat
import struct
import zipfile


APP = "Agent Harness Desktop"
IDENTIFIER = "dev.agentharness.universal"
EXE = "agent-harness-desktop"
PREFIX = f"{APP}.app/Contents/"
BINARY = PREFIX + "MacOS/" + EXE
INFO = PREFIX + "Info.plist"
ICON = PREFIX + "Resources/AppIcon.icns"
RESOURCES = PREFIX + "_CodeSignature/CodeResources"
MIB = 1024 * 1024
NOTICES = (PREFIX + "Resources/LICENSE", PREFIX + "Resources/THIRD-PARTY-NOTICES.txt")
LIMITS = {BINARY: 512 * MIB, INFO: 64 * 1024, ICON: 16 * MIB, RESOURCES: MIB,
          **{name: 10 * MIB for name in NOTICES}}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def metadata(version):
    require(re.fullmatch(r"(?:0|[1-9][0-9]{0,4})(?:\.(?:0|[1-9][0-9]{0,4})){2}", version)
            and max(map(int, version.split("."))) <= 65535, "Invalid version")
    return dict(CFBundleName=APP, CFBundleDisplayName=APP, CFBundleIdentifier=IDENTIFIER,
                CFBundleShortVersionString=version, CFBundleVersion=version, CFBundlePackageType="APPL",
                CFBundleExecutable=EXE, CFBundleIconFile="AppIcon.icns", CFBundleInfoDictionaryVersion="6.0",
                NSHighResolutionCapable=True)


def executable(stream, length):
    # arm64 is also used for other Apple platforms. Inspect the platform in
    # LC_BUILD_VERSION and the executable type, not just the first CPU bytes.
    header = stream.read(32)
    require(len(header) == 32 and header[:8] == b"\xcf\xfa\xed\xfe\x0c\x00\x00\x01", "Expected arm64 Mach-O")
    kind, count, size = struct.unpack_from("<III", header, 12)
    require(kind == 2 and 1 <= count <= 4096 and count * 8 <= size <= min(MIB, length - 32),
            "Invalid Mach-O executable header")
    commands = stream.read(size)
    require(len(commands) == size, "Truncated load commands")
    offset, platform, signature = 0, False, False
    for _ in range(count):
        require(offset + 8 <= size, "Missing load command")
        command, width = struct.unpack_from("<II", commands, offset)
        require(width >= 8 and width % 8 == 0 and offset + width <= size, "Malformed load command")
        if command == 0x32:  # LC_BUILD_VERSION
            require(not platform and width >= 24 and struct.unpack_from("<I", commands, offset + 8)[0] == 1,
                    "Expected the macOS platform")
            platform = True
        elif command == 0x1D:  # LC_CODE_SIGNATURE points to bytes checked by native codesign
            require(not signature and width == 16, "Invalid signature command")
            start, amount = struct.unpack_from("<II", commands, offset + 8)
            require(start >= size + 32 and amount > 0 and start + amount == length, "Missing signature bytes")
            signature = True
        offset += width
    require(offset == size and signature and platform, "Missing macOS platform or signature command")
    while stream.read(MIB):
        pass  # Validate the ZIP member CRC without retaining the image in memory.


def inspect_archive(path, version, sha256, size):
    expected = plistlib.dumps(metadata(version))
    require(path.name == f"Agent-Harness-{version}-arm64.app.zip" and not path.is_symlink()
            and path.is_file(), "Unexpected candidate name or type")
    require(re.fullmatch("[a-fA-F0-9]{64}", sha256) and type(size) is int
            and 22 <= size <= 540 * MIB, "Missing or invalid expected digest or size")
    with path.open("rb") as source:
        require(source.seek(0, 2) == size, "Unexpected package size")
        source.seek(0)
        require(hashlib.file_digest(source, "sha256").hexdigest() == sha256.lower(), "Digest mismatch")
        # This packager emits exactly six ordinary files and no ZIP64, disk
        # spanning, comments or extras. Bound the directory before parsing.
        source.seek(-22, 2)
        end, disk, first, local, total, directory, offset, comment = struct.unpack("<4s4H2IH", source.read(22))
        require(end == b"PK\x05\x06" and disk == first == comment == 0 and local == total == len(LIMITS)
                and directory <= 4096 and offset + directory == size - 22, "Unexpected ZIP directory")
        with zipfile.ZipFile(source) as archive:
            require(sorted(archive.namelist()) == sorted(LIMITS), "Unexpected application inventory")
            require(sum(archive.getinfo(name).file_size for name in NOTICES) <= 10 * MIB,
                    "Oversized license text")
            position = 0
            for item in sorted(archive.infolist(), key=lambda entry: entry.header_offset):
                name = item.filename
                mode = item.external_attr >> 16
                allowed = (0o755,) if name == BINARY else (0o644, 0o444)
                require(item.orig_filename == name and item.create_system == 3 and stat.S_ISREG(mode)
                        and stat.S_IMODE(mode) in allowed and not item.extra and not item.comment
                        and item.flag_bits == 0 and item.compress_type == zipfile.ZIP_DEFLATED
                        and 0 < item.file_size <= LIMITS[name], "Unsafe application member")
                require(item.header_offset == position, "Unexpected gap in package")
                source.seek(position)
                header = struct.unpack("<4s5H3I2H", source.read(30))
                require(header[0] == b"PK\x03\x04" and header[2:4] == (0, item.compress_type)
                        and header[6:] == (item.CRC, item.compress_size, item.file_size, len(name), 0),
                        "Inconsistent local ZIP header")
                position += 30 + len(name) + item.compress_size
                with archive.open(item) as stream:
                    if name == BINARY:
                        executable(stream, item.file_size)
                    elif name == INFO:
                        require(stream.read() == expected, "Bundle identity, configuration or version mismatch")
                    elif name in NOTICES:
                        text = stream.read().decode("utf-8-sig")
                        require(text.strip() and "\0" not in text, "Invalid license text")
                    elif name == ICON:
                        icon = stream.read()
                        require(len(icon) > 8 and icon[:4] == b"icns" and int.from_bytes(icon[4:8], "big") == len(icon),
                                "Invalid icon container")
                    else:
                        require(bool(stream.read()), "Missing code resources")
            require(position == offset, "Unexpected data before ZIP directory")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--sha256", required=True, help="Digest obtained independently of the ZIP and sidecar")
    parser.add_argument("--size", required=True, type=int, help="Expected ZIP size in bytes")
    args = parser.parse_args()
    inspect_archive(args.package, args.version, args.sha256, args.size)
    print("Digest and bundle structure matched. Signature trust and installation eligibility remain unverified.")
