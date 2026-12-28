"""Create the Windows x64 ZIP from an already reviewed Gecko launcher."""

import argparse
import gzip
import hashlib
import io
import re
import struct
import zipfile
from pathlib import Path


PACKAGE = Path(__file__).resolve().parent
EXE_NAME = "webrust2-gecko.exe"
ZIP_NAME = "WebRust2-Gecko-windows-x64.zip"
RUST_VERSION = "1.101.0"
RUST_COPYRIGHT_SHA256 = "6ff267b906703be75054cd9148037ad347f3afa78f189108e60bd9933a0e3766"
ZIP_TIMESTAMP = (1980, 1, 1, 0, 0, 0)


def approved_executable(path: Path, expected_sha256: str) -> bytes:
    if path.name.lower() != EXE_NAME:
        raise ValueError(f"Select the reviewed {EXE_NAME}.")
    executable = path.read_bytes()
    if hashlib.sha256(executable).hexdigest() != expected_sha256.lower():
        raise ValueError("The executable SHA-256 differs from the approved value.")
    if len(executable) < 64 or executable[:2] != b"MZ":
        raise ValueError("The launcher must be a Windows x64 PE executable.")

    pe_offset = struct.unpack_from("<I", executable, 60)[0]
    if not 64 <= pe_offset <= len(executable) - 26:
        raise ValueError("The launcher has an invalid PE header offset.")
    signature, machine = struct.unpack_from("<4sH", executable, pe_offset)
    optional_size, flags, magic = struct.unpack_from("<HHH", executable, pe_offset + 20)
    is_executable = (flags & 0x2002) == 0x0002  # The image is executable and is not a DLL.
    is_x64_pe = (signature, machine, magic) == (b"PE\x00\x00", 0x8664, 0x020B)
    has_optional_header = 2 <= optional_size <= len(executable) - pe_offset - 24
    if not (is_executable and is_x64_pe and has_optional_header):
        raise ValueError("The launcher must be a Windows x64 PE executable.")
    return executable


def text_bytes(path: Path) -> bytes:
    return path.read_bytes().replace(b"\r\n", b"\n")


def package_files(executable: bytes) -> dict[str, bytes]:
    notices = text_bytes(PACKAGE / "THIRD-PARTY-NOTICES.txt")
    lock_digest = hashlib.sha256(text_bytes(PACKAGE.parent / "Cargo.lock")).hexdigest()
    lock_record = f"Cargo.lock SHA-256 (LF line endings): {lock_digest}".encode("ascii")
    if lock_record not in notices.splitlines():
        raise ValueError("The dependency notices need to be reviewed against the current Cargo.lock.")

    rust_name = f"rust-{RUST_VERSION}"
    copyright_path = PACKAGE / f"{rust_name}-COPYRIGHT-library.html.gz"
    rust_copyright = gzip.decompress(copyright_path.read_bytes())
    if hashlib.sha256(rust_copyright).hexdigest() != RUST_COPYRIGHT_SHA256:
        raise ValueError("The Rust standard library copyright file failed its integrity check.")

    return {
        EXE_NAME: executable,
        "README.md": text_bytes(PACKAGE / "README.md"),
        "THIRD-PARTY-NOTICES.txt": notices,
        f"licenses/{rust_name}/COPYRIGHT-library.html": rust_copyright,
        f"licenses/{rust_name}/LICENSES.txt": text_bytes(PACKAGE / f"{rust_name}-LICENSES.txt"),
    }


def make_zip(files: dict[str, bytes]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name, contents in sorted(files.items()):
            entry = zipfile.ZipInfo(name, ZIP_TIMESTAMP)
            entry.create_system = 3  # Use fixed Unix permission metadata on every host.
            entry.external_attr = 0o100644 << 16
            # Store bytes directly to avoid variation among zlib versions.
            archive.writestr(entry, contents, compress_type=zipfile.ZIP_STORED)
    return buffer.getvalue()


def write_outputs(output: Path, archive: bytes) -> Path:
    checksum = output.with_suffix(output.suffix + ".sha256")
    checksum_bytes = f"{hashlib.sha256(archive).hexdigest()}  {output.name}\n".encode("utf-8")
    created = []
    try:
        for path, contents in ((output, archive), (checksum, checksum_bytes)):
            with path.open("xb") as destination:
                created.append(path)
                destination.write(contents)
    except (OSError, KeyboardInterrupt):
        for path in reversed(created):
            path.unlink(missing_ok=True)
        raise
    return checksum


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, type=Path, help="reviewed Windows x64 launcher")
    parser.add_argument("--sha256", required=True, help="approved SHA-256 of the launcher")
    parser.add_argument("--output", required=True, type=Path, help="existing directory or new .zip path")
    args = parser.parse_args()
    if re.fullmatch(r"[0-9a-fA-F]{64}", args.sha256) is None:
        parser.error("--sha256 must contain 64 hexadecimal characters")
    output = args.output / ZIP_NAME if args.output.is_dir() else args.output
    if output.suffix.lower() != ".zip":
        parser.error("--output must be an existing directory or a new .zip path")

    try:
        executable = approved_executable(args.exe, args.sha256)
        archive = make_zip(package_files(executable))
        checksum = write_outputs(output, archive)
    except (OSError, ValueError, EOFError) as error:
        parser.error(str(error))
    print(output)
    print(checksum)


if __name__ == "__main__":
    main()
