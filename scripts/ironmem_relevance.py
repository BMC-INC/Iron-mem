"""Pool gated top-five IDs for blind review. Never export memory content."""
import argparse
import json
import os
from pathlib import Path
import random
import secrets

LABELS = {"supported", "mention", "diagnostic", "unsupported", "inaccessible"}


def check(condition):
    if not condition:
        raise ValueError("incomplete, inconsistent or invalid review data")


def ranking(path):
    check(path.name == "delivered.txt")
    rows = {}
    for line in path.read_text().splitlines():
        prefix, ids = line.rsplit(" [", 1)
        query, milliseconds = prefix.rsplit(" ", 1)
        if query.startswith('"') and query.endswith('"'):
            query = query[1:-1]
        values = json.loads("[" + ids)
        check(query and query not in rows and milliseconds.isdigit())
        check(isinstance(values, list) and len(values) <= 5 and len(values) == len(set(values)))
        check(all(type(i) is int and i > 0 for i in values))
        rows[query] = values
    check(rows)
    return rows


def prepare(paths, folder):
    systems = {p.parent.name: ranking(p) for p in paths}
    check(len(paths) == len(systems) >= 2)
    questions = set(next(iter(systems.values())))
    check(all(set(system) == questions for system in systems.values()))
    pairs = {(q, i) for system in systems.values() for q, ids in system.items() for i in ids}
    cards = [dict(case=secrets.token_hex(12), query=q, memory_id=i, label=None) for q, i in pairs]
    random.SystemRandom().shuffle(cards)
    folder.mkdir(mode=0o700)
    (folder/"key.json").write_text(json.dumps(dict(systems=systems, cards=cards)))
    (folder/"review.jsonl").write_text("".join(json.dumps(c)+"\n" for c in cards))
    return dict(questions=len(questions), cards=len(cards))


def score(folder):
    key = json.loads((folder/"key.json").read_text())
    refs = {c["case"]: c for c in key["cards"]}
    votes = {}
    for line in (folder/"review.jsonl").read_text().splitlines():
        c = json.loads(line)
        check(c["label"] in LABELS and refs.pop(c["case"], None) == dict(c, label=None))
        votes[c["query"], c["memory_id"]] = c["label"]
    check(not refs and votes and "inaccessible" not in votes.values())
    pool = {pair for pair, label in votes.items() if label == "supported"}
    result = {}
    for name, system in key["systems"].items():
        hits = {(q, i) for q, ids in system.items() for i in ids}
        supported = len(hits & pool)
        result[name] = dict(queries=len(system), empty=sum(not v for v in system.values()),
                            returned=len(hits), supported=supported,
                            precision_at_5=supported / (5 * len(system)),
                            pooled_recall_at_5=supported / len(pool) if pool else None,
                            diagnostics=sum(votes[x] == "diagnostic" for x in hits),
                            unsupported=sum(votes[x] == "unsupported" for x in hits),
                            mentions=sum(votes[x] == "mention" for x in hits))
    return result


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--prepare", nargs="+", type=Path)
    action.add_argument("--score", action="store_true")
    args = parser.parse_args()
    print(json.dumps(score(args.folder) if args.score else prepare(args.prepare, args.folder)))
