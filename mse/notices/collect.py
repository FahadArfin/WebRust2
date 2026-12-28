#!/usr/bin/env python3
"""Collect third-party notices from the locked Windows x64 MSE build inputs."""

import argparse
from collections import defaultdict
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile
import tomllib

TARGET = "x86_64-pc-windows-msvc"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
SERVO_REVISION = "d3c09dcb1e33f1106af961a2bb2e9db953b1edf8"
NOTICE_NAME = re.compile(
    r"^(?:authors|copying|copyrights?|licen[cs]es?|notice|ofl|patents|"
    r"third[-_ ]?party|unlicense)(?:$|[._ -])",
    re.IGNORECASE,
)
LICENSE_NAME = re.compile(
    r"^(?:copying|licen[cs]es?|ofl|unlicense)(?:$|[._ -])", re.IGNORECASE
)
MPL_HEADER = re.compile(
    rb"(?m)^(?:/\*|//) This Source Code Form is subject to the terms of the Mozilla Public\r?\n"
    rb"[ */]+License, v\. 2\.0\. If a copy of the MPL was not distributed with this"
    rb"(?: file,\r?\n[ */]+You|\r?\n[ */]+file, You) can obtain one at "
    rb"https?://mozilla\.org/MPL/2\.0/[^\r\n]*"
)
RUST_COPYRIGHT = "RUST-STANDARD-LIBRARY-COPYRIGHT.html"
NOTICE_DIR = Path(__file__).resolve().parent


def run(command, directory):
    result = subprocess.run(command, cwd=directory, capture_output=True, check=False)
    if result.returncode:
        detail = result.stderr.decode("utf-8", errors="replace").strip()
        raise ValueError(f"{command[0]} exited with {result.returncode}: {detail}")
    return result.stdout


def sha256(contents):
    return hashlib.sha256(contents).hexdigest()


def notice_path(path):
    if path.suffix.lower() in {".c", ".cc", ".cpp", ".h", ".js", ".py", ".rs"}:
        return False
    return NOTICE_NAME.match(path.name) or any(
        part.lower() in {"licenses", "licences"} for part in path.parts[:-1]
    )


def license_path(path):
    return LICENSE_NAME.match(path.name) or any(
        part.lower() in {"licenses", "licences"} for part in path.parts[:-1]
    )


def package_graph(metadata):
    packages = {package["id"]: package for package in metadata["packages"]}
    resolve = metadata["resolve"]
    nodes = {node["id"]: node for node in resolve["nodes"]}
    root = resolve["root"]
    if packages[root]["name"] != "webrust2-mse":
        raise ValueError("The manifest must resolve the webrust2-mse executable.")

    roles = defaultdict(set)
    pending = [(root, "normal dependency")]
    while pending:
        package_id, role = pending.pop()
        if role in roles[package_id]:
            continue
        roles[package_id].add(role)
        for edge in nodes[package_id]["deps"]:
            dependency = edge["pkg"]
            procedural_macro = any(
                "proc-macro" in target["kind"]
                for target in packages[dependency]["targets"]
            )
            kinds = {entry["kind"] for entry in edge["dep_kinds"]}
            if None in kinds and not procedural_macro:
                pending.append((dependency, role))
            if "build" in kinds or (None in kinds and procedural_macro):
                pending.append((dependency, "build dependency"))

    del roles[root]
    return [
        (packages[package_id], sorted(roles[package_id]))
        for package_id in sorted(
            roles,
            key=lambda package_id: (
                packages[package_id]["name"],
                packages[package_id]["version"],
                packages[package_id]["source"] or "",
            ),
        )
    ]


def archive_notices(cache, package, checksum):
    stem = f"{package['name']}-{package['version']}"
    for candidate in sorted(cache.glob(f"*/{stem}.crate")):
        contents = candidate.read_bytes()
        if sha256(contents) == checksum:
            break
    else:
        raise ValueError(f"No checksum-verified {stem}.crate in {cache}.")

    documents = {}
    vcs = None
    manifest = None
    mpl_header = None
    license_file = package["license_file"]
    if license_file:
        license_file = PurePosixPath(license_file).as_posix()
    with tarfile.open(fileobj=io.BytesIO(contents), mode="r|gz") as archive:
        for member in archive:
            path = PurePosixPath(member.name)
            if not member.isfile() or path.parts[0] != stem or len(path.parts) < 2:
                continue
            relative = PurePosixPath(*path.parts[1:])
            name = str(relative)
            if name == license_file or notice_path(relative):
                documents[name] = archive.extractfile(member).read()
            if name == ".cargo_vcs_info.json":
                vcs = json.load(archive.extractfile(member))
            if name == "Cargo.toml":
                manifest = archive.extractfile(member).read()
            if (
                package["license"] == "MPL-2.0"
                and relative.suffix == ".rs"
                and not mpl_header
            ):
                with archive.extractfile(member) as source:
                    match = MPL_HEADER.search(source.read(2048))
                if match:
                    mpl_header = f"{name} (MPL 2.0 source notice)", match[0]
            if package["name"] == "libsqlite3-sys" and name == "sqlite3/sqlite3.c":
                with archive.extractfile(member) as source:
                    sqlite = source.read(4096)
                version = re.search(rb"\bversion ([0-9.]+)\.  By combining", sqlite)
                disclaimer = re.search(
                    rb"\*\* The author disclaims copyright.*?\*\*    May you share freely[^\r\n]*",
                    sqlite,
                    re.DOTALL,
                )
                if version is None or disclaimer is None:
                    raise ValueError(f"Review the embedded SQLite copyright in {stem}.")
                documents[
                    f"{name} (SQLite {version[1].decode()} copyright dedication)"
                ] = disclaimer[0]
    has_license = license_file in documents or any(
        license_path(PurePosixPath(name)) for name in documents
    )
    if manifest is None:
        raise ValueError(f"No Cargo.toml in {stem}.")
    return documents, has_license, vcs, mpl_header, manifest


def supplemental_notices():
    groups = json.loads((NOTICE_DIR / "upstream.json").read_bytes())
    return {package: group for group in groups for package in group["packages"]}


def read_supplemental(group, vcs):
    if not vcs or vcs["git"]["sha1"] != group["crate_revision"]:
        raise ValueError(
            "Pinned upstream notice revision disagrees with crate VCS metadata."
        )
    return {item["url"]: read_pinned(item) for item in group["files"]}


def read_pinned(item):
    data = (NOTICE_DIR / item["path"]).read_bytes()
    if sha256(data) != item["sha256"]:
        raise ValueError(f"Upstream notice checksum mismatch: {item['url']}")
    return data


def diff_blobs(patch):
    # Full blob IDs make comparison independent of diff context and line ending presentation.
    changes = {}
    for section in re.split(rb"(?m)^diff --git ", patch)[1:]:
        path, _, body = section.partition(b"\n")
        blob_ids = re.search(
            rb"(?m)^index ([0-9a-f]{40}\.\.[0-9a-f]{40})(?: |\r?$)", body
        )
        if blob_ids is None or path in changes:
            raise ValueError(
                "The Servo diff must describe each changed file with full blob IDs."
            )
        changes[path] = blob_ids[1]
    if not changes:
        raise ValueError("Expected a nonempty Servo patch.")
    return changes


def servo_inputs(args, workspace):
    upstream = (workspace / "upstream").resolve()
    revision = run(["git", "rev-parse", "HEAD"], upstream).decode().strip()
    if revision != SERVO_REVISION:
        raise ValueError(f"Servo revision is {revision}, expected {SERVO_REVISION}.")
    patch = args.servo_patch or workspace / "servo-mse.patch"
    data = patch.read_bytes()
    patch_blobs = diff_blobs(data)
    checkout_diff = run(
        [
            "git",
            "diff",
            "--binary",
            "--full-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--no-renames",
            "HEAD",
        ],
        upstream,
    )
    actual_blobs = diff_blobs(checkout_diff) if checkout_diff.strip() else {}
    untracked = run(["git", "ls-files", "--others", "--exclude-standard"], upstream)
    mismatches = sorted(
        path
        for path in patch_blobs.keys() | actual_blobs.keys()
        if patch_blobs.get(path) != actual_blobs.get(path)
    )
    gaps = [
        f"Servo checkout and patch blob IDs differ: {os.fsdecode(path)}"
        for path in mismatches
    ]
    if untracked:
        gaps.append("Servo checkout contains untracked source paths.")
    return upstream, sha256(data), gaps


def render(args):
    workspace = args.manifest.parent
    command = [str(args.cargo), f"+{args.toolchain}"]
    metadata = json.loads(
        run(
            command
            + [
                "metadata",
                "--manifest-path",
                str(args.manifest),
                "--locked",
                "--offline",
                "--format-version",
                "1",
                "--filter-platform",
                TARGET,
            ],
            workspace,
        )
    )
    lock = (workspace / "Cargo.lock").read_bytes()
    checksums = {
        (package["name"], package["version"], package.get("source")): package.get(
            "checksum"
        )
        for package in tomllib.loads(lock.decode())["package"]
    }
    upstream, patch_sha, gaps = servo_inputs(args, workspace)
    rustc = args.cargo.with_name("rustc" + args.cargo.suffix)
    rust_version = run(
        [str(rustc), f"+{args.toolchain}", "--version", "--verbose"], workspace
    )
    rust_details = dict(
        line.split(": ", 1) for line in rust_version.decode().splitlines()[1:]
    )
    if rust_details["host"] != TARGET:
        raise ValueError(f"Run the collector with the {TARGET} Rust toolchain.")
    sysroot = run([str(rustc), f"+{args.toolchain}", "--print", "sysroot"], workspace)
    rust_notice = (
        Path(os.fsdecode(sysroot).strip())
        / "share"
        / "doc"
        / "rust"
        / "COPYRIGHT-library.html"
    ).read_bytes()
    rust_notice = rust_notice.replace(b"\r\n", b"\n")

    texts = {}

    def add_document(contents):
        text = contents.decode("utf-8-sig").replace("\r\n", "\n").replace("\r", "\n")
        text = text.rstrip("\n")
        if not text.strip():
            raise ValueError("Found an empty notice document.")
        return texts.setdefault(text, f"Text {len(texts) + 1}")

    servo_files = {}
    for name in ("LICENSE", "LICENSE_WHATWG_SPECS"):
        servo_files[name] = add_document((upstream / name).read_bytes())
    ply = upstream / "components/script_bindings/third_party/ply/ply/lex.py"
    ply_header = ply.read_bytes().split(b"import re", 1)[0]
    ply_license = re.search(
        rb"(?im)^# Copyright .*?\n(?P<body>(?:^#[^\n]*\n)+)",
        ply_header.replace(b"\r\n", b"\n"),
    )
    if ply_license and b"Redistribution and use" in ply_license[0]:
        servo_files[ply.relative_to(upstream).as_posix() + " (PLY header)"] = (
            add_document(ply_license[0])
        )
    else:
        gaps.append("Servo's vendored PLY BSD notice needs review.")

    graph = package_graph(metadata)
    supplements = supplemental_notices()
    declared = json.loads((NOTICE_DIR / "declared-licenses.json").read_bytes())
    for label, item in declared["servo_resource_licenses"].items():
        servo_files[f"{label} ({item['url']})"] = add_document(read_pinned(item))
    inventory = []
    registry_count = 0
    servo_count = 0
    first_party = []
    cache = args.cargo_home / "registry" / "cache"
    for package, roles in graph:
        name, version, source = package["name"], package["version"], package["source"]
        if (name, version, source) not in checksums:
            raise ValueError(
                f"Resolved package {name} {version} is absent from Cargo.lock."
            )
        directory = (
            Path(package["manifest_path"]).resolve().parent if source is None else None
        )
        if (
            name == "webrust2-media"
            and directory == (workspace.parent / "media").resolve()
        ):
            first_party.append(f"{name} {version}")
            continue
        inventory += [
            f"{name} {version}",
            f"  Cargo roles: {', '.join(roles)}",
            f"  Declared license: {package['license'] or '(see license file)'}",
        ]
        if source == REGISTRY:
            registry_count += 1
            checksum = checksums[name, version, source]
            if not checksum:
                raise ValueError(f"No Cargo.lock SHA-256 for {name} {version}.")
            inventory += [
                f"  Source: https://static.crates.io/crates/{name}/{name}-{version}.crate",
                f"  Crate SHA-256: {checksum}",
            ]
            files, has_license, vcs, mpl_header, manifest = archive_notices(
                cache, package, checksum
            )
            license_file = package["license_file"]
            if license_file and PurePosixPath(license_file).as_posix() not in files:
                gaps.append(f"{name} {version}: declared license-file is absent.")
            group = supplements.get(f"{name} {version}")
            if group:
                files.update(read_supplemental(group, vcs))
                has_license = True
            if not has_license and mpl_header:
                path, header = mpl_header
                files[path] = header
                inventory.append(f"  Full MPL 2.0 terms: {servo_files['LICENSE']}")
                has_license = True
            declaration = declared["declarations"].get(f"{name} {version}")
            if not has_license and declaration:
                if sha256(manifest) != declaration["manifest_sha256"]:
                    raise ValueError(
                        f"Declared license manifest changed for {name} {version}."
                    )
                original = tomllib.loads(manifest.decode("utf-8"))["package"]
                chosen = declaration["license"]
                if chosen not in re.split(r"\s*OR\s*|\s*/\s*", original["license"]):
                    raise ValueError(
                        f"The crate manifest does not declare {chosen} for {name}."
                    )
                item = declared["licenses"][chosen]
                inventory += [
                    "  License basis: the verified crate's Cargo.toml declares the SPDX terms.",
                    f"  Manifest SHA-256: {declaration['manifest_sha256']}",
                    f"  Release source: {declaration['released_source']}",
                    "  The crate and release source have no standalone license file.",
                    f"  Standard terms selected: {chosen} ({item['url']})",
                ]
                if original.get("authors"):
                    inventory += [
                        "  Manifest authors: " + ", ".join(original["authors"])
                    ]
                files[f"Standard {chosen} terms"] = read_pinned(item)
                has_license = True
            for relative, data in sorted(files.items()):
                try:
                    if (name, version, relative) == ("rav1e", "0.8.1", "PATENTS"):
                        data = data.decode("cp1252").encode("utf-8")
                    label = add_document(data)
                except ValueError as exc:
                    gaps.append(f"{name} {version}: {relative}: {exc}")
                    continue
                inventory.append(f"  {relative}: {label}")
            if not has_license:
                gaps.append(
                    f"{name} {version}: no license text found in its verified crate."
                )
        elif directory is not None:
            servo_count += 1
            relative = directory.relative_to(upstream).as_posix()
            inventory += [
                f"  Servo source path: {relative}",
                f"  LICENSE: {servo_files['LICENSE']}",
            ]
            for item in sorted(directory.iterdir()):
                if item.is_file() and notice_path(PurePosixPath(item.name)):
                    inventory.append(
                        f"  {item.name}: {add_document(item.read_bytes())}"
                    )
        else:
            raise ValueError(f"Review registry or Git source for {name}: {source}")
        inventory.append("")

    if not args.source_url:
        gaps.append(
            "Provide the public URL to the corresponding modified Servo and host source."
        )
    provenance = []
    if args.mozjs_archive:
        provenance.append(
            f"SpiderMonkey prebuilt archive SHA-256: "
            f"{sha256(args.mozjs_archive.read_bytes())}"
        )
    lines = [
        "WebRust2 MSE third-party notices",
        "================================",
        "",
        "REVIEW COPY — incomplete. See coverage gaps below."
        if gaps
        else "Cargo notices",
        "",
        f"Target: {TARGET}",
        f"Cargo.lock SHA-256: {sha256(lock)}",
        f"Servo upstream revision: https://github.com/servo/servo/tree/{SERVO_REVISION}",
        f"WebRust2 Servo patch SHA-256: {patch_sha}",
        f"Corresponding modified source: {args.source_url or '(pending)'}",
        *(f"Additional first-party source: {name}" for name in first_party),
        f"Rust standard library: {rust_details['release']} ({rust_details['commit-hash']})",
        f"Rust attribution: {RUST_COPYRIGHT}",
        f"Rust attribution SHA-256: {sha256(rust_notice)}",
        *provenance,
        "",
        "The target-filtered Cargo graph includes normal dependencies, build dependencies and",
        "procedural macros. Resolved features can overcount linker inputs. The inventory",
        "also includes texts packaged with crates for components outside this executable.",
        "GStreamer SDK and gstmse binary terms are documented separately in mse/THIRD_PARTY.md.",
        "",
        "Servo workspace notices",
        "-----------------------",
        *(f"  {name}: {label}" for name, label in servo_files.items()),
        "",
        f"Cargo inventory ({registry_count} registry crates, {servo_count} Servo packages)",
        "",
        *inventory,
    ]
    if gaps:
        lines += ["Coverage gaps", "-------------", "", *gaps, ""]
    lines += ["License and notice texts", "------------------------", ""]
    for text, label in texts.items():
        lines += [label, "=" * len(label), text, ""]
    return "\n".join(lines).encode("utf-8"), rust_notice, gaps


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--manifest",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "Cargo.toml",
    )
    default_cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    cargo_name = "cargo.exe" if os.name == "nt" else "cargo"
    parser.add_argument(
        "--cargo",
        type=Path,
        default=shutil.which("cargo") or (default_cargo_home / "bin" / cargo_name),
    )
    parser.add_argument("--cargo-home", type=Path, default=default_cargo_home)
    parser.add_argument("--toolchain", default="1.101.0")
    parser.add_argument(
        "--servo-patch",
        type=Path,
        help="Path to the patch if it is outside the Cargo workspace.",
    )
    parser.add_argument(
        "--source-url",
        help="Public immutable URL of the matching modified Servo and host source.",
    )
    parser.add_argument(
        "--mozjs-archive",
        type=Path,
        help="Record the SHA-256 of the prebuilt SpiderMonkey archive used for this build.",
    )
    parser.add_argument(
        "--output",
        type=Path,
        required=True,
        help="Destination for THIRD_PARTY_NOTICES.txt.",
    )
    parser.add_argument(
        "--allow-incomplete",
        action="store_true",
        help="Write a review copy with an explicit list of unresolved gaps.",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Compare generated bytes to the two existing outputs.",
    )
    args = parser.parse_args()
    args.manifest = args.manifest.resolve()
    if args.output.name == RUST_COPYRIGHT:
        parser.error("--output must use a name distinct from the Rust copyright file.")

    try:
        notices, rust_notice, gaps = render(args)
        if gaps and not args.allow_incomplete:
            raise ValueError("Unresolved coverage gaps:\n" + "\n".join(gaps))
        outputs = {
            args.output: notices,
            args.output.with_name(RUST_COPYRIGHT): rust_notice,
        }
        for path, contents in outputs.items():
            if args.check:
                if path.read_bytes() != contents:
                    raise ValueError(f"Generated notice differs from {path}.")
            else:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(contents)
        print(
            f"{'Verified' if args.check else 'Generated'} {len(outputs)} notice files "
            f"with {len(gaps)} unresolved coverage gaps."
        )
    except (OSError, ValueError, KeyError, tarfile.TarError) as error:
        print(f"notices: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
