"""Sums the GPU time of each pass per frame, from the `metal-gpu-intervals` table of a Metal
System Trace: python3 -I gpu_passes.py <exported.xml> <pid>

Passes overlap, so they add up to more than `busy`, the time the GPU spent on the process.
"""

import collections
import re
import sys
import xml.etree.ElementTree as ElementTree

# Drawn or dispatched once a frame, whatever the settings.
ONCE_PER_FRAME = "slice_rows"

START, DURATION, LABEL, PROCESS = 0, 1, 6, 10


def read_rows(path):
    """Rows of (shown text, raw text) cells. The export writes a value once and refers to it by
    id from then on."""
    seen = {}
    for _, element in ElementTree.iterparse(path):
        if element.get("id"):
            seen[element.get("id")] = (element.get("fmt") or element.text or "", element.text)
        if element.tag == "row":
            yield [
                seen[cell.get("ref")] if cell.get("ref") else (cell.get("fmt") or cell.text or "", cell.text)
                for cell in element
            ]
            element.clear()


def main():
    path, pid = sys.argv[1:]
    passes = collections.defaultdict(lambda: [0.0, 0])
    intervals = []
    for row in read_rows(path):
        if f"({pid})" not in row[PROCESS][0]:
            continue
        start, duration = int(row[START][1]), int(row[DURATION][1])
        label = re.sub(r"0x[0-9a-f]+", "", row[LABEL][0]).strip()
        passes[label][0] += duration / 1e6
        passes[label][1] += 1
        intervals.append((start, start + duration))

    busy = 0
    busy_until = 0
    for start, end in sorted(intervals):
        busy += max(end - max(start, busy_until), 0)
        busy_until = max(busy_until, end)
    frames = sum(count for label, (_, count) in passes.items() if ONCE_PER_FRAME in label)
    if not frames:
        sys.exit(f"no {ONCE_PER_FRAME} pass of process {pid} in {path}; labels: {sorted(passes)}")
    print(f"{frames} frames, busy {busy / 1e6 / frames:.2f} ms a frame")
    for label, (total, count) in sorted(passes.items(), key=lambda item: -item[1][0])[:30]:
        print(f"{total / frames:8.3f} ms  {count / frames:5.2f} x  {label[:100]}")


main()
