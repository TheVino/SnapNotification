"""Summarizes latency.csv (written by a `latency-log` build next to the exe) and checks the targets.

Usage: python benchmark/summary.py [latency.csv]
"""
import csv, math, sys

# Milliseconds at the 95th percentile, from the design document.
TARGETS = {"key to volume": 30, "key to first frame": 100}


def percentile(values, p):
    return sorted(values)[max(0, math.ceil(len(values) * p) - 1)]


def main(path):
    with open(path, newline="") as f:
        rows = [{k: float(v) for k, v in row.items()} for row in csv.DictReader(f)]
    print(f"{len(rows)} presses")
    if not rows:
        return 1
    ok = True
    for (name, limit), column in zip(TARGETS.items(), ("set_ms", "frame_ms")):
        values = [r["event_ms"] + r[column] for r in rows]
        p95 = percentile(values, 0.95)
        ok &= p95 < limit
        print(f"{name}: median {percentile(values, 0.5):.1f} ms, p95 {p95:.1f} ms (target < {limit}), max {max(values):.1f} ms")
    print("PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "latency.csv"))
