#!/usr/bin/env python3
"""Check a candidate private substitution map against the historical snapshot fingerprint.

The 2026-10-01 published snapshot was pinned with a private substitution map whose
sha256 was recorded in validator/SOURCE.lock before commit 038b959 (2026-10-28).
That commit set map_sha256 to null after the 2026-10-22 upstream measurement
showed code drift, so no map can reconcile the current upstream with the mirror.

This tool verifies a recovered map file against the historical fingerprint:

    python tools/verify_substitution_map.py --show-expected
    python tools/verify_substitution_map.py --map /path/outside/repo/map.json

exit 0 = candidate bytes match the historical fingerprint (valid JSON object)
exit 1 = mismatch, missing file, or invalid map JSON
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

HISTORICAL_MAP_SHA256 = "38cc3fabf32a1351dfa13e6fe7f3ef7239ccfe015dace04a3111ff4f77929cbf"


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--map", type=Path, help="candidate substitution map JSON, outside the repository")
    ap.add_argument("--show-expected", action="store_true", help="print the historical map sha256 and exit")
    a = ap.parse_args(argv)
    if a.show_expected:
        print(HISTORICAL_MAP_SHA256)
        return 0
    if a.map is None:
        ap.error("--map FILE or --show-expected is required")
    if not a.map.is_file():
        print(f"map verifier: file not found: {a.map}")
        return 1
    actual = sha256_file(a.map)
    if actual != HISTORICAL_MAP_SHA256:
        print(f"map verifier: mismatch actual={actual} expected={HISTORICAL_MAP_SHA256}")
        return 1
    try:
        obj = json.loads(a.map.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as e:
        print(f"map verifier: hash matches but JSON is invalid: {e}")
        return 1
    if not isinstance(obj, dict):
        print("map verifier: hash matches but the map is not a JSON object")
        return 1
    print(f"map verifier: match sha256={actual} files={len(obj)}")
    print("note: this verifies the historical map bytes only; current upstream sync still needs --canon and the drift check")
    return 0


if __name__ == "__main__":
    sys.exit(main())
