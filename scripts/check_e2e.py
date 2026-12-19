"""Check the end-to-end protection configuration of the bringup.

config/e2e.yaml gives each interface row of design V1.0 sections 8.1-8.3 its
SI-E2E profile and Data ID; the contracts give its rate and age limit;
system.toml switches nano-ros's E2E protocol on. This script checks that the
three agree:

- every image of system.toml on an RMW whose nano-ros backend carries E2E
  (the file's `carrier.rmw`) declares the `safety` feature, and no image on
  another RMW does (nano-ros refuses it there). An image on another RMW is
  listed as running without E2E (docs/design/e2e-configuration.md G4);
- every row names a profile of the file, and its Data ID fits the profile's
  width and is unique over the file;
- the section 8.1 rows are exactly the topics si_safety_gateway (N1)
  subscribes with a `max_age`, so every row has its age limit and every age
  limit has its row;
- every topic N1 publishes out of the island has a section 8.2 row.

Usage: check_e2e.py [REPO_ROOT]
"""

import pathlib
import sys

import yaml

try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11
    import tomli as tomllib

BRINGUP = "src/autoware_safety_island_bringup"
GATEWAY = "si_safety_gateway"


def load_yaml(path):
    with open(path, encoding="utf-8") as stream:
        return yaml.safe_load(stream)


def gateway_topics(root):
    """Return the N1 contract's age-limited inputs and its outputs to the HPC."""
    contract = load_yaml(root / BRINGUP / "launch/nodes" / f"{GATEWAY}.contract.yaml")
    node = contract["nodes"][GATEWAY]
    aged = {name for name, sub in node.get("sub", {}).items() if (sub or {}).get("max_age")}
    inputs, outputs = {}, set()
    for topic, row in contract.get("topics", {}).items():
        for endpoint in row.get("sub", []):
            name = endpoint.split("/", 1)[1]
            if name in aged:
                inputs[topic] = node["sub"][name]["max_age"]
        if row.get("external") == "sub" and any(
            endpoint.startswith(GATEWAY + "/") for endpoint in row.get("pub", [])
        ):
            outputs.add(topic)
    return inputs, outputs


def image_features(system):
    """Yield (image id, RMW, features) of every image, `[system]` and `[image_defaults]` included."""
    base = system["system"]
    defaults = system.get("image_defaults", {})
    for image_id, image in sorted(system.get("image", {}).items()):
        rmw = image.get("rmw", defaults.get("rmw", base["rmw"]))
        features = set(base.get("features", []))
        features.update(defaults.get("features", []), image.get("features", []))
        yield image_id, rmw, features


def check(root):
    errors = []
    config = load_yaml(root / BRINGUP / "config/e2e.yaml")
    with open(root / BRINGUP / "system.toml", "rb") as stream:
        system = tomllib.load(stream)

    carrier = config["carrier"]
    unprotected = []
    for image_id, rmw, features in image_features(system):
        if rmw in carrier["rmw"]:
            if "safety" not in features:
                errors.append(f"system.toml: image {image_id} on {rmw} does not declare 'safety'")
        elif "safety" in features:
            errors.append(
                f"system.toml: image {image_id} declares 'safety' on {rmw}, "
                f"which does not carry nano-ros E2E ({carrier['rmw']})"
            )
        else:
            unprotected.append((image_id, rmw))

    profiles = config["profiles"]
    seen = {}
    for group, rows in config["interfaces"].items():
        for topic, row in rows.items():
            profile = profiles.get(row["profile"])
            if profile is None:
                errors.append(f"{topic}: unknown profile '{row['profile']}'")
                continue
            data_id = row["data_id"]
            if not 0 < data_id < (1 << profile["data_id_bits"]):
                errors.append(
                    f"{topic}: Data ID {data_id:#x} does not fit profile {row['profile']} "
                    f"({profile['data_id_bits']} bits)"
                )
            if data_id in seen:
                errors.append(f"{topic}: Data ID {data_id:#x} is also {seen[data_id]}'s")
            seen[data_id] = topic

    inputs, outputs = gateway_topics(root)
    ingress = set(config["interfaces"]["hpc_to_island"])
    for topic in sorted(ingress - set(inputs)):
        errors.append(f"{topic}: section 8.1 row without a max_age in the {GATEWAY} contract")
    for topic in sorted(set(inputs) - ingress):
        errors.append(f"{topic}: {GATEWAY} age-limits it, but it has no section 8.1 row")
    for topic in sorted(outputs - set(config["interfaces"]["island_to_hpc"])):
        errors.append(f"{topic}: {GATEWAY} sends it to the HPC, but it has no section 8.2 row")
    return errors, unprotected, len(seen)


def main(argv):
    root = pathlib.Path(argv[1] if len(argv) > 1 else ".").resolve()
    errors, unprotected, rows = check(root)
    for error in errors:
        print(f"FAIL {error}")
    for image_id, rmw in unprotected:
        print(
            f"NO-E2E image {image_id} on {rmw}: SI-E2E/A and /B are off (e2e-configuration.md G4)"
        )
    print(f"{rows} E2E interface row(s) checked")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
