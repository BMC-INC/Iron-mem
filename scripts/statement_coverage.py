"""Estimate Rust statement execution conservatively using LLVM source segments."""
from bisect import bisect_right
import json
from pathlib import Path
import sys

from coverage import parser, test_lines


def classify(source, segments, excluded):
    # LLVM coordinates are one-based UTF-8 byte offsets. A region can begin
    # after a binding or after the opening tokens of a control expression.
    points = [(s[0], s[1]) for s in segments]
    pending = [parser.parse(source).root_node]
    totals = [0, 0, 0]  # observed, mapped but missed, no usable mapping
    while pending:
        node = pending.pop()
        if node.start_point.row + 1 in excluded:
            continue
        pending.extend(node.named_children)
        if node.type not in ("let_declaration", "expression_statement"):
            continue
        target = node.child_by_field_name("value") or node
        start = tuple(n + 1 for n in target.start_point)
        end = tuple(n + 1 for n in target.end_point)
        idx = bisect_right(points, start) - 1
        if idx < 0 or not segments[idx][3] or segments[idx][5]:
            idx += 1
            while idx < len(points) and points[idx] < end and (
                not segments[idx][3] or segments[idx][5]
            ):
                idx += 1
        if idx >= len(points) or points[idx] >= end:
            totals[2] += 1
        else:
            totals[0 if segments[idx][2] > 0 else 1] += 1
    return totals


def report(data):
    src = Path("src").resolve()
    mapped = {Path(f["filename"]).resolve(): f["segments"] for f in data["files"]}
    counts = [0, 0, 0]
    for path in sorted(src.rglob("*.rs")):
        if path == src / "e2e.rs":
            continue
        row = classify(path.read_bytes(), mapped.get(path, []), test_lines(path))
        counts = [a + b for a, b in zip(counts, row)]
    observed, missed, unknown = counts
    total = sum(counts)
    if not total or not observed:
        raise SystemExit("No measured production statements")
    print(f"Rust statement estimate: {observed}/{total} ({observed / total:.2%}). "
          f"Mapped misses: {missed}. Unmapped, counted as misses: {unknown}.")


if __name__ == "__main__":
    report(json.loads(Path(sys.argv[1]).read_text())["data"][0])
