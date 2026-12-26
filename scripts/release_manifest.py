"""Bind the tag, source commit/tree, checksum list and four release archives."""
import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path

ARCHIVES = tuple(sorted((
    "ironmem-aarch64-apple-darwin.tar.gz",
    "ironmem-x86_64-apple-darwin.tar.gz",
    "ironmem-x86_64-pc-windows-msvc.zip",
    "ironmem-x86_64-unknown-linux-gnu.tar.gz",
)))


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def render(tag, directory, *, candidate=False):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("expected a semantic version tag")
    files = {name: digest(directory / name) for name in ARCHIVES}
    lines = (directory / "SHA256SUMS").read_text(encoding="ascii").splitlines()
    if sorted(lines) != sorted(f"{value}  {name}" for name, value in files.items()):
        raise ValueError("SHA256SUMS does not exactly match the four platform archives")
    files["SHA256SUMS"] = digest(directory / "SHA256SUMS")
    ref = f"refs/tags/{tag}"
    identity = {"tag": tag}
    if candidate:
        import tomllib
        with open("Cargo.toml", "rb") as stream:
            if tag != "v" + tomllib.load(stream)["package"]["version"]:
                raise ValueError("candidate version does not match Cargo.toml")
        ref = "HEAD"
        identity = {"candidate": tag}

    def rev(kind):
        return subprocess.check_output(["git", "rev-parse", "--verify", f"{ref}^{{{kind}}}"], text=True).strip()
    return (json.dumps({"format": 1, "repository": "https://github.com/BMC-INC/Iron-mem",
                        **identity, "commit": rev("commit"), "tree": rev("tree"), "sha256": files},
                       indent=2, sort_keys=True) + "\n").encode("ascii")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["create", "check"])
    parser.add_argument("tag")
    parser.add_argument("directory", type=Path)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--candidate", action="store_true",
                        help="bind the package version and HEAD without claiming a release tag")
    args = parser.parse_args()
    manifest = render(args.tag, args.directory, candidate=args.candidate)
    if args.operation == "create":
        args.manifest.write_bytes(manifest)
    elif args.manifest.read_bytes() != manifest:
        raise ValueError("release files or tagged source differ from the manifest")


if __name__ == "__main__":
    main()
