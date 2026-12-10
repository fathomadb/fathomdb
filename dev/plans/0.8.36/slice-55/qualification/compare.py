"""Interleave two verified candidate CLI binaries on a shared immutable fixture."""

import argparse
import json
from pathlib import Path
from scale import scan

parser = argparse.ArgumentParser()
parser.add_argument("db", type=Path)
parser.add_argument("before")
parser.add_argument("after")
args = parser.parse_args()
reference = None
for rep in range(3):
    versions = [("before", args.before), ("after", args.after)]
    if rep % 2:
        versions.reverse()
    for version, cli in versions:
        r = scan(cli, args.db, "unbounded")
        if reference is None:
            reference = r["logical_work"]
        assert r["logical_work"] == reference
        print(json.dumps(dict(version=version, rep=rep, **r)), flush=True)
