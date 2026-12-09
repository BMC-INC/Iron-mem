"""Report unique production Rust branch outcomes from cargo-llvm-cov JSON."""
import json
from pathlib import Path
import sys

from tree_sitter import Language, Parser
import tree_sitter_rust

parser = Parser(Language(tree_sitter_rust.language()))


def test_lines(path):
    # Rust attributes apply to the following item, possibly after other attrs.
    tree = parser.parse(path.read_bytes())
    excluded = set()
    stack = [tree.root_node]
    while stack:
        node = stack.pop()
        if node.type == "attribute_item" and node.text == b"#[cfg(test)]":
            item = node.next_named_sibling
            while item.type in ("attribute_item", "line_comment", "block_comment"):
                item = item.next_named_sibling
            excluded.update(range(item.start_point.row + 1, item.end_point.row + 2))
        else:
            stack.extend(node.named_children)
    for line, text in enumerate(path.read_text().splitlines(), 1):
        if text.strip() == "#[cfg(test)]" and not excluded.intersection(range(line + 1, line + 5)):
            raise ValueError(f"Unclassified test item at {path}:{line}")
    return excluded


def report(data):
    root = Path("src").resolve()
    totals = [0, 0]
    exclusions = {}
    entries = {}
    print("### Default-feature Rust branch outcomes\n")
    print("| File | Hit | Total | Percent |\n| --- | ---: | ---: | ---: |")
    for file in data["files"]:
        path = Path(file["filename"]).resolve()
        if not path.is_relative_to(root) or path == root / "e2e.rs":
            continue
        excluded = test_lines(path)
        exclusions[path] = excluded
        outcomes = {}
        for branch in file["branches"]:
            if branch[0] in excluded:
                continue
            # Merge generic instantiations and test/binary copies by source span.
            for side, count in enumerate(branch[4:6]):
                key = (*branch[:4], side)
                outcomes[key] = outcomes.get(key, False) or count > 0
        if outcomes:
            hits, size = sum(outcomes.values()), len(outcomes)
            print(f"| {path.relative_to(root)} | {hits} | {size} | {hits/size:.2%} |")
            totals[0] += hits
            totals[1] += size
    hits, size = totals
    if not size:
        raise SystemExit("No production branches measured")
    print(f"| **Total** | {hits} | {size} | **{hits/size:.2%}** |")
    print("\nExcludes test-only items and src/e2e.rs. Each condition contributes two outcomes.")
    for fn in data["functions"]:
        # A closure can have its own entry. Collapse instantiations at the
        # same location but retain separate entry spans on the same line.
        if not fn["regions"]:
            continue
        region = fn["regions"][0]
        path = Path(fn["filenames"][region[5]]).resolve()
        if path not in exclusions or region[0] in exclusions[path]:
            continue
        key = (path, *region[:4])
        entries[key] = entries.get(key, False) or fn["count"] > 0
    if not entries:
        raise SystemExit("No production function entries measured")
    called = sum(entries.values())
    print(f"\nProduction function and closure entries: {called}/{len(entries)} "
          f"({called/len(entries):.2%}).")
    if called * 2 <= len(entries):
        raise SystemExit("Production entry coverage must exceed 50%")
    if hits * 2 <= size:
        raise SystemExit("Production branch coverage must exceed 50%")


if __name__ == "__main__":
    report(json.loads(Path(sys.argv[1]).read_text())["data"][0])
