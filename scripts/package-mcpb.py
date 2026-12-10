#!/usr/bin/env python3
"""Build one native MCPB bundle using only the Python standard library."""

import argparse
import json
import os
from pathlib import Path
import stat
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--target", required=True)
    parser.add_argument("--platform", choices=["win32", "darwin", "linux"], required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--output-dir", type=Path, default=ROOT / "dist")
    args = parser.parse_args()

    if not args.binary.is_file():
        raise SystemExit(f"Binary not found: {args.binary}")
    staging = args.output_dir / "mcpb" / args.target
    server = staging / "server"
    server.mkdir(parents=True, exist_ok=True)
    binary_name = args.binary.name
    packaged_binary = server / binary_name
    packaged_binary.write_bytes(args.binary.read_bytes())
    packaged_binary.chmod(packaged_binary.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

    template = (ROOT / "packaging" / "mcpb" / "manifest.template.json").read_text(encoding="utf-8")
    manifest_text = (
        template.replace("__VERSION__", args.version)
        .replace("__BINARY__", binary_name)
        .replace("__PLATFORM__", args.platform)
    )
    manifest = json.loads(manifest_text)
    if any(token in manifest_text for token in ("__VERSION__", "__BINARY__", "__PLATFORM__")):
        raise SystemExit("Unexpanded manifest placeholder")
    (staging / "manifest.json").write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
    )

    output = args.output_dir / f"wol-popup-secrets-to-ai-{args.target}.mcpb"
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as bundle:
        for path in sorted(staging.rglob("*")):
            if path.is_file():
                bundle.write(path, path.relative_to(staging))
    print(output)


if __name__ == "__main__":
    main()
