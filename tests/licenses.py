#!/usr/bin/env python3
"""Compares THIRD_PARTY_LICENSES with the crates that are in the released programs, or writes it with --write.

The texts come from the license files of the crates in the folder of cargo, so run `cargo fetch --locked` before. Names of targets after the
option limit the crates to these targets. For a crate with a choice of licenses the file has the MIT text.
"""

import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FILE = os.path.join(ROOT, "THIRD_PARTY_LICENSES")
TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]
LICENSE = re.compile(r"licen[cs]e|copying|notice", re.IGNORECASE)


def crates(target):
    """The packages that are linked into the program for a target. Build scripts and macros are not."""
    command = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target, "--manifest-path", os.path.join(ROOT, "Cargo.toml")]
    if os.environ.get("CARGO_NET_OFFLINE") == "true":
        command.append("--offline")
    data = json.loads(subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    found, todo = {}, [p["id"] for p in packages.values() if p["name"] == "docket"]
    while todo:
        p = packages[todo.pop()]
        if p["id"] in found or any("proc-macro" in t["kind"] for t in p["targets"]):
            continue
        found[p["id"]] = p
        todo += [d["pkg"] for d in nodes[p["id"]]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return [p for p in found.values() if p["source"]]


def texts(package):
    folder = os.path.dirname(package["manifest_path"])
    files = sorted(f for f in os.listdir(folder) if LICENSE.search(f) and os.path.isfile(os.path.join(folder, f)))
    choice = re.split(r"\s+OR\s+|/", package["license"] or "")
    if "MIT" in choice and any("mit" in f.lower() for f in files):
        files = [f for f in files if "mit" in f.lower()]
    if not files:
        sys.exit(f"{package['name']} {package['version']} has no license file")
    parts = []
    for f in files:
        with open(os.path.join(folder, f), encoding="utf-8") as file:
            parts.append(file.read().replace("\r\n", "\n").strip("\n"))
    return "\n\n".join(parts)


def main():
    args = sys.argv[1:]
    write = "--write" in args
    targets = [a for a in args if a != "--write"] or TARGETS
    groups = {}
    for p in {p["id"]: p for t in targets for p in crates(t)}.values():
        groups.setdefault(texts(p), []).append(f"{p['name']} {p['version']} ({p['license']})")
    out = "The program docket contains code of these crates.\n"
    for names, text in sorted((sorted(names), text) for text, names in groups.items()):
        out += "\n==== " + "\n==== ".join(names) + "\n\n" + text + "\n"
    if write:
        with open(FILE, "w", encoding="utf-8") as file:
            file.write(out)
        return
    with open(FILE, encoding="utf-8") as file:
        if file.read() != out:
            sys.exit("THIRD_PARTY_LICENSES is old. Run python3 tests/licenses.py --write")


main()
