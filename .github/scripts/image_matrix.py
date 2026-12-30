"""Print the image matrix of build-and-test from the bringup's system.toml.

Every `[image.<id>]` of src/autoware_safety_island_bringup/system.toml is one
matrix entry with its board. An image is run on the host when expect.toml
beside system.toml has a table for it; that table's `expect` texts, with each
`{param:<file>.<key>}` replaced by the value config/<branch>/<file>.param.yaml
sets, become the entry's `expect` list for `nros run --expect`; its
`expect_regex` patterns, if any, become `expect_regex` for `--expect-regex`.

Refused: a "linux" image with no expectations, expectations for an image that
does not exist or whose board cannot run on the host, and an empty or
multi-line expectation, and a pattern that does not compile.

Usage: image_matrix.py [SYSTEM_TOML]   (writes matrix=<json> to stdout)
"""

from __future__ import annotations

import json
from pathlib import Path
import re
import sys

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11
    try:
        import tomli as tomllib
    except ModuleNotFoundError:  # Autoware's venv in the CI stack image has toml only
        import toml as tomllib

DEFAULT = "src/autoware_safety_island_bringup/system.toml"
EXPECT_FILE = "expect.toml"
MUST_RUN = {"linux"}
# mps3-an536-freertos: the Cortex-R52 in QEMU, which `nros run` starts on the host.
MAY_RUN = MUST_RUN | {"freertos-posix", "mps3-an536-freertos"}
PARAM = re.compile(r"\{param:(?P<file>[A-Za-z0-9_]+)\.(?P<key>[A-Za-z0-9_]+)\}")


def param_value(bringup: Path, branch: str, file: str, key: str) -> str:
    """Return the value of key in config/<branch>/<file>.param.yaml under bringup."""
    path = bringup / "config" / branch / f"{file}.param.yaml"
    line = re.compile(rf"^\s*{re.escape(key)}\s*:\s*(?P<value>[^#\s][^#]*?)\s*(?:#.*)?$")
    values = [m.group("value") for m in map(line.match, path.read_text().splitlines()) if m]
    if len(values) != 1:
        raise ValueError(f"{path}: {key} is set {len(values)} times, expected once")
    return values[0].strip("\"'")


def resolve(text: str, image: str, args: dict, bringup: Path) -> str:
    """Return text with each {param:<file>.<key>} replaced for the image's branch."""

    def value(match):
        branch = args.get("branch")
        if not branch:
            raise ValueError(f"image {image}: {match.group(0)} needs a `branch` launch argument")
        return param_value(bringup, branch, match.group("file"), match.group("key"))

    resolved = PARAM.sub(value, text)
    if "{param:" in resolved:
        raise ValueError(f"image {image}: malformed placeholder in {text!r}")
    return resolved


def matrix(system: dict, expect: dict, bringup: Path) -> dict:
    """Return the GitHub Actions matrix for the parsed system.toml and expect.toml."""
    images = system.get("image", {})
    expected = expect.get("image", {})
    unknown = sorted(set(expected) - set(images))
    if unknown:
        raise ValueError(f"{EXPECT_FILE}: no such image in system.toml: {', '.join(unknown)}")
    include = []
    for image, table in images.items():
        board = table.get("board")
        if not board:
            raise ValueError(f"image {image}: no board")
        entry = {"image": image, "board": board, "run": image in expected}
        if entry["run"]:
            if board not in MAY_RUN:
                raise ValueError(f"image {image}: board {board} does not run on the host")
            texts = expected[image].get("expect", [])
            if not texts:
                raise ValueError(f"{EXPECT_FILE}: image {image} has an empty `expect`")
            args = table.get("args", {})
            entry["expect"] = [resolve(t, image, args, bringup) for t in texts]
            for text in entry["expect"]:
                if not text.strip() or "\n" in text:
                    raise ValueError(f"image {image}: expectation {text!r} is empty or multi-line")
            patterns = expected[image].get("expect_regex", [])
            for pattern in patterns:
                if not pattern.strip() or "\n" in pattern:
                    raise ValueError(f"image {image}: pattern {pattern!r} is empty or multi-line")
                try:
                    re.compile(pattern)
                except re.error as error:
                    raise ValueError(f"image {image}: pattern {pattern!r}: {error}") from None
            if patterns:
                entry["expect_regex"] = list(patterns)
        elif board in MUST_RUN:
            raise ValueError(f"image {image}: board {board} must be run; add it to {EXPECT_FILE}")
        include.append(entry)
    return {"include": include}


def load(system_path: Path) -> dict:
    """Return the matrix for the system.toml at system_path and its expect.toml."""
    expect_path = system_path.parent / EXPECT_FILE
    system = tomllib.loads(system_path.read_text())
    expect = tomllib.loads(expect_path.read_text()) if expect_path.exists() else {}
    return matrix(system, expect, system_path.parent)


def main(argv):
    result = load(Path(argv[1] if len(argv) > 1 else DEFAULT))
    print(f"matrix={json.dumps(result, separators=(',', ':'))}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
