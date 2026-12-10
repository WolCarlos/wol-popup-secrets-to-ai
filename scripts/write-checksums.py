#!/usr/bin/env python3
"""Aggregate SHA-256 checksums for all release archives and MCPB bundles."""

import hashlib
from pathlib import Path
import sys

root = Path(sys.argv[1] if len(sys.argv) > 1 else "dist")
files = sorted(
    path
    for path in root.rglob("*")
    if path.is_file()
    and path.suffix in {".mcpb", ".zip", ".gz"}
    and not path.name.endswith(".sha256")
)
lines = []
for path in files:
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    lines.append(f"{digest}  {path.name}")
(root / "SHA256SUMS").write_text("\n".join(lines) + "\n", encoding="utf-8")
print(root / "SHA256SUMS")
