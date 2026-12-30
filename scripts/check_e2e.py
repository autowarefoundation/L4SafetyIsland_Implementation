"""Check the end-to-end protection configuration of the bringup.

config/e2e.yaml gives the profiles, each interface row of design V1.0 sections
8.1-8.3 its SI-E2E profile, and the section 8.3 rows their Data ID;
launch/interfaces.contract.yaml gives each section 8.1 and 8.2 topic its Data
ID; the consumers' contract rows give the age limits; the platform files give
the carrier; system.toml switches nano-ros's E2E on. This script checks that
they agree:

- system.toml declares the `safety` feature, on an RMW the carrier supports
  (the file's `carrier.rmw`);
- the section 8.1 and 8.2 rows of e2e.yaml are exactly the topics
  interfaces.contract.yaml declares outside the island (`external: pub` and
  `external: sub`), each section 8.1 row with a Data ID there (a section 8.2
  row may have none yet: it is listed as not protected); every row names a
  profile of the file, and every Data ID fits its profile's width and is
  unique;
- every subscriber of a section 8.1 topic in a contract under launch/
  states `e2e: required` and a `max_latency`, and the subscribers of one
  topic state the same one;
- every platform file beside a launch file that includes
  interfaces.launch.xml states a carrier for every protected interface topic.

Usage: check_e2e.py [REPO_ROOT]
"""

import pathlib
import re
import sys

import yaml

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11
    import tomli as tomllib

BRINGUP = "src/autoware_safety_island_bringup"


def load_yaml(path):
    with open(path, encoding="utf-8") as stream:
        return yaml.safe_load(stream)


def subscribers(launch_dir):
    """Return, per topic, the (contract, endpoint, row) of every subscriber."""
    found = {}
    for path in sorted(launch_dir.rglob("*.contract.yaml")):
        contract = load_yaml(path) or {}
        nodes = contract.get("nodes") or {}
        for topic, row in (contract.get("topics") or {}).items():
            for endpoint in row.get("sub") or []:
                node, name = endpoint.split("/", 1)
                subs = (nodes.get(node) or {}).get("sub") or {}
                if name in subs:
                    found.setdefault(topic, []).append((path.name, endpoint, subs[name] or {}))
    return found


def check_carriers(root, launch_dir, interfaces):
    """Every platform file of a launch file with the interfaces states their carrier."""
    errors = []
    for launch in sorted(launch_dir.rglob("*.launch.xml")):
        text = launch.read_text(encoding="utf-8")
        if not re.search(r'file="[^"]*/interfaces\.launch\.xml"', text):
            continue
        stem = launch.name[: -len(".launch.xml")]
        platforms = sorted(launch.parent.glob(f"{stem}.system.*.yaml"))
        if not platforms:
            errors.append(f"{launch.relative_to(root)}: no platform file states the carrier")
        for platform in platforms:
            realization = (load_yaml(platform) or {}).get("realization") or {}
            topics = realization.get("topics") or {}
            for topic, row in interfaces.items():
                if not (row.get("e2e") or {}).get("data_id"):
                    continue
                if not ((topics.get(topic) or {}).get("e2e") or {}).get("carrier"):
                    errors.append(f"{platform.relative_to(root)}: no carrier for {topic}")
    return errors


def check(root):
    errors = []
    config = load_yaml(root / BRINGUP / "config/e2e.yaml")
    launch_dir = root / BRINGUP / "launch"
    interfaces = load_yaml(launch_dir / "interfaces.contract.yaml")["topics"]
    with open(root / BRINGUP / "system.toml", "rb") as stream:
        system = tomllib.load(stream)

    carrier = config["carrier"]
    if "safety" not in system["system"].get("features", []):
        errors.append("system.toml: [system] features does not declare 'safety'")
    rmw_names = {system["system"]["rmw"]}
    rmw_names.update(image["rmw"] for image in system.get("image", {}).values() if "rmw" in image)
    for rmw in sorted(rmw_names - set(carrier["rmw"])):
        errors.append(f"system.toml: rmw '{rmw}' does not carry nano-ros E2E ({carrier['rmw']})")

    sides = {"hpc_to_island": "pub", "island_to_hpc": "sub"}
    for group, side in sides.items():
        rows = set(config["interfaces"][group])
        declared = {t for t, row in interfaces.items() if row.get("external") == side}
        for topic in sorted(rows - declared):
            errors.append(f"{topic}: no external: {side} row in interfaces.contract.yaml")
        for topic in sorted(declared - rows):
            errors.append(f"{topic}: in interfaces.contract.yaml, but no {group} row")

    profiles = config["profiles"]
    seen = {}
    unprotected = []
    for group, rows in config["interfaces"].items():
        for topic, row in rows.items():
            profile = profiles.get(row["profile"])
            if profile is None:
                errors.append(f"{topic}: unknown profile '{row['profile']}'")
                continue
            if group in sides:
                if "data_id" in row:
                    errors.append(f"{topic}: its Data ID belongs in interfaces.contract.yaml")
                data_id = ((interfaces.get(topic) or {}).get("e2e") or {}).get("data_id")
                if data_id is None:
                    if group == "hpc_to_island":
                        errors.append(f"{topic}: no e2e.data_id in interfaces.contract.yaml")
                    else:
                        unprotected.append(topic)
                    continue
            else:
                data_id = row["data_id"]
            if not 0 < data_id < (1 << profile["data_id_bits"]):
                errors.append(
                    f"{topic}: Data ID {data_id:#x} does not fit profile {row['profile']} "
                    f"({profile['data_id_bits']} bits)"
                )
            if data_id in seen:
                errors.append(f"{topic}: Data ID {data_id:#x} is also {seen[data_id]}'s")
            seen[data_id] = topic

    subs = subscribers(launch_dir)
    for topic in config["interfaces"]["hpc_to_island"]:
        limits = set()
        for name, endpoint, sub in subs.get(topic, []):
            if sub.get("e2e") != "required":
                errors.append(f"{name}: {endpoint} takes {topic} without e2e: required")
            if sub.get("max_latency"):
                limits.add(sub["max_latency"])
            else:
                errors.append(f"{name}: {endpoint} takes {topic} without a max_latency")
        if len(limits) > 1:
            errors.append(f"{topic}: its subscribers state different age limits {sorted(limits)}")

    errors += check_carriers(root, launch_dir, interfaces)
    for topic in unprotected:
        print(f"not protected yet: {topic}")
    return errors, len(seen)


def main(argv):
    root = pathlib.Path(argv[1] if len(argv) > 1 else ".").resolve()
    errors, rows = check(root)
    for error in errors:
        print(f"FAIL {error}")
    print(f"{rows} E2E interface row(s) checked")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
