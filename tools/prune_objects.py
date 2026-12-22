#!/usr/bin/env python3
"""Deletes the object files that earlier builds left in target/, and keeps the last set of each
crate variant, which holds the debug info of what is built now.

Lists what it would free; --delete deletes it. Don't run it during a build.
"""

import collections
import pathlib
import sys

target = pathlib.Path(__file__).resolve().parent.parent / "target"
delete = "--delete" in sys.argv[1:]

# Each build writes its objects as <crate>.<codegen unit>.<build>.rcgu.o.
builds = collections.defaultdict(lambda: collections.defaultdict(list))
for profile in ("debug", "release"):
    for path in (target / profile).rglob("*.rcgu.o"):
        if "incremental" not in path.parts:
            crate, *_, build = path.name.removesuffix(".rcgu.o").split(".")
            builds[path.parent, crate][build].append((path, path.stat()))

freed = 0
for sets in builds.values():
    newest_first = sorted(sets.values(), key=lambda files: -max(s.st_mtime for _, s in files))
    for path, stat in (file for files in newest_first[1:] for file in files):
        freed += stat.st_size
        if delete:
            path.unlink()
print(f"{'Freed' if delete else 'Would free'} {freed / 1e9:.1f} GB")
