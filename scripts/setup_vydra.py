#!/usr/bin/env python3
"""Modular Vydra installer: select ESM-2 (default: esm2-150m) and/or ProstT5 at setup."""
from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parents[1]
VALID_MODELS = ("esm2-150m", "esm2-35m", "esm2-8m", "prostt5")


def run_cmd(cmd: list[str], dry_run: bool) -> None:
    print(f"$ {' '.join(cmd)}", flush=True)
    if not dry_run:
        subprocess.run(cmd, check=True, cwd=PROJECT_ROOT)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--models",
        nargs="+",
        choices=(*VALID_MODELS, "all"),
        default=["esm2-150m"],
        help="Models to install (default: esm2-150m). Use 'all' for ESM-2 + ProstT5.",
    )
    parser.add_argument(
        "--with-png-reports",
        action="store_true",
        help="Also install optional matplotlib for static PNG report figures.",
    )
    parser.add_argument(
        "--skip-pip",
        action="store_true",
        help="Skip pip dependency installation (only download selected models).",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Print planned actions without installing or downloading.",
    )
    args = parser.parse_args()

    selected = list(VALID_MODELS) if "all" in args.models else list(dict.fromkeys(args.models))
    needs_prostt5 = "prostt5" in selected

    print(f"Selected Vydra models: {', '.join(selected)}")
    if not args.skip_pip:
        req_file = "requirements-prostt5.txt" if needs_prostt5 else "requirements-esm.txt"
        run_cmd([sys.executable, "-m", "pip", "install", "-r", req_file], args.dry_run)
        if args.with_png_reports:
            run_cmd([sys.executable, "-m", "pip", "install", "-r", "requirements-report.txt"], args.dry_run)

    for model in selected:
        if model == "prostt5":
            run_cmd([sys.executable, "vydra", "download-model"], args.dry_run)
        else:
            run_cmd([sys.executable, "scripts/install_model_profile.py", model], args.dry_run)

    print("Vydra setup complete. Run `./vydra doctor` to verify.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
