"""Check registry versions in public project lockfiles against OSV, Python 3.11+."""
import json
from pathlib import Path
import subprocess
import tomllib

# Reviewed informational notices for these versions only. New matches fail.
MAINTENANCE = {
    ("chrono", "0.4.44", "RUSTSEC-2026-0543"),
    ("number_prefix", "0.4.0", "RUSTSEC-2025-0119"),
    ("paste", "1.0.15", "RUSTSEC-2024-0436"),
    ("pin-utils", "0.1.0", "RUSTSEC-2026-0441"),
}


def packages():
    for package in tomllib.loads(Path("Cargo.lock").read_text())["package"]:
        if package.get("source", "").startswith("registry+"):
            yield "crates.io", package["name"], package["version"]
    for base in ("sdk/typescript", "deploy/cloudflare-gateway"):
        lock = json.loads((Path(base) / "package-lock.json").read_text())
        for path, package in lock["packages"].items():
            if path:
                name = package.get("name", path.split("node_modules/")[-1])
                yield "npm", name, package["version"]


def main():
    versions = sorted(set(packages()))
    if {v[0] for v in versions} != {"crates.io", "npm"}:
        raise SystemExit("Incomplete lockfile inventory")
    unknown = 0
    for index in range(0, len(versions), 200):
        chunk = versions[index:index + 200]
        queries = [{"package": {"name": name, "ecosystem": eco}, "version": version}
                   for eco, name, version in chunk]
        response = subprocess.check_output(
            ["curl", "--fail", "--silent", "--show-error", "--max-time", "45",
             "--retry", "3", "-H", "Content-Type: application/json",
             "--data-binary", "@-", "https://api.osv.dev/v1/querybatch"],
            input=json.dumps({"queries": queries}).encode(),
        )
        for (eco, name, version), result in zip(chunk, json.loads(response)["results"], strict=True):
            if "error" in result or result.get("next_page_token"):
                raise SystemExit(f"Incomplete OSV response for {name}")
            for finding in result.get("vulns", []):
                advisory = finding["id"]
                known = eco == "crates.io" and (name, version, advisory) in MAINTENANCE
                print("Maintenance" if known else "Review required", eco, name, version, advisory)
                unknown += int(not known)
    print(f"Checked {len(versions)} distinct registry versions, {unknown} unreviewed matches")
    if unknown:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
