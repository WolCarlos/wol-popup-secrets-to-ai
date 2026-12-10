#!/usr/bin/env python3
"""Create a platform archive and its SHA-256 sidecar using only stdlib."""

import argparse
import hashlib
from pathlib import Path
import tarfile
import zipfile


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--target", required=True)
    parser.add_argument("--output-dir", type=Path, default=Path("dist"))
    args = parser.parse_args()
    args.output_dir.mkdir(parents=True, exist_ok=True)
    windows = args.binary.suffix.lower() == ".exe"
    suffix = "zip" if windows else "tar.gz"
    output = args.output_dir / f"wol-popup-secrets-to-ai-{args.target}.{suffix}"
    if windows:
        with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
            archive.write(args.binary, args.binary.name)
    else:
        with tarfile.open(output, "w:gz") as archive:
            archive.add(args.binary, args.binary.name)
    digest = hashlib.sha256(output.read_bytes()).hexdigest()
    output.with_suffix(output.suffix + ".sha256").write_text(
        f"{digest}  {output.name}\n", encoding="utf-8"
    )
    print(output)


if __name__ == "__main__":
    main()
