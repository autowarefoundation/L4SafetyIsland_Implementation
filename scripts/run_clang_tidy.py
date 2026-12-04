"""Run clang-tidy on the C++ sources of the repository with .clang-tidy-ci.

The configuration is autoware_core's .clang-tidy-ci; test/ directories are
skipped, as Autoware's clang-tidy action skips them. The sources are the tracked .cpp files under src/ and
platforms/. Each is analyzed with the compilation database that compiled it,
so build an image first with the database exported:

    CMAKE_EXPORT_COMPILE_COMMANDS=ON nros build host

A source that no database compiles fails the check: it would otherwise pass
without being analyzed.

Usage: python3 scripts/run_clang_tidy.py   (CLANG_TIDY=<path> for another binary)
"""

import fnmatch
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
CONFIG = ROOT / ".clang-tidy-ci"
SKIPPED_DIRS = {".git", "target", "node_modules"}


def sources():
    """Return the tracked C++ sources to analyze, relative to the root."""
    git = subprocess.run(
        ["git", "ls-files", "--", "src/*.cpp", "platforms/*.cpp"],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    if git.returncode != 0:
        sys.exit(f"clang-tidy: git ls-files failed:\n{git.stderr.strip()}")
    out = git.stdout.split()
    return [s for s in out if not fnmatch.fnmatch("./" + s, "*/test/*")]


def databases():
    """Map each compiled file (absolute path) to the directory of its database."""
    found = {}
    for dirpath, dirnames, filenames in os.walk(ROOT):
        dirnames[:] = [d for d in dirnames if d not in SKIPPED_DIRS]
        if "compile_commands.json" not in filenames:
            continue
        db = Path(dirpath, "compile_commands.json")
        for entry in json.loads(db.read_text()):
            path = Path(entry["directory"], entry["file"]).resolve()
            found.setdefault(path, Path(dirpath))
    return found


def main():
    files = sources()
    if not files:
        print("clang-tidy: no C++ sources")
        return 0
    clang_tidy = os.environ.get("CLANG_TIDY", "clang-tidy")
    print(
        subprocess.run(
            [clang_tidy, "--version"], check=True, capture_output=True, text=True
        ).stdout.strip()
    )
    dbs = databases()
    header_filter = f"^{ROOT}/(src|platforms)/[^/]+/include/"
    failed = []
    for rel in files:
        db = dbs.get((ROOT / rel).resolve())
        if db is None:
            print(f"clang-tidy: {rel}: no compile_commands.json compiles it")
            failed.append(rel)
            continue
        print(f"clang-tidy: {rel} ({db.relative_to(ROOT)})", flush=True)
        result = subprocess.run(
            [
                clang_tidy,
                f"--config-file={CONFIG}",
                f"--header-filter={header_filter}",
                "-p",
                str(db),
                str(ROOT / rel),
            ],
            cwd=ROOT,
        )
        if result.returncode != 0:
            failed.append(rel)
    if failed:
        print("clang-tidy: FAILED -- " + ", ".join(failed))
        return 1
    print(f"clang-tidy: {len(files)} file(s) passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
