#!/usr/bin/env bash
# cspell:ignore ndt
# Run by ci/scripts/stack-up.sh in the staged copy of this testbench, before the stack
# starts. Builds config/localization: the scensim profile's localization settings for
# Autoware 2.x (autoware_sim_profile config/2.0.0/localization, which the ego's
# sim_loc_config_path names otherwise) with a lighter NDT initial-pose search, this
# testbench's deviation (docs/testing/integration.md, "The fault cases' NDT settings").
set -euo pipefail
profile="$(ros2 pkg prefix autoware_sim_profile)/share/autoware_sim_profile/config/2.0.0/localization"
[ -f "$profile/ndt_scan_matcher/ndt_scan_matcher.param.yaml" ] || {
    echo "stage.sh: no $profile/ndt_scan_matcher/ndt_scan_matcher.param.yaml" >&2
    exit 1
}
rm -rf config/localization
cp -r "$profile" config/localization
python3 - config/localization/ndt_scan_matcher/ndt_scan_matcher.param.yaml <<'PY'
import sys

import yaml

# The scensim profile's values, then this testbench's (docs/testing/integration.md).
LIGHTER = {
    ("initial_pose_estimation", "particles_num"): (200, 50),
    ("initial_pose_estimation", "n_startup_trials"): (100, 25),
    ("ndt", "num_threads"): (12, 4),
}
path = sys.argv[1]
with open(path) as fh:
    doc = yaml.safe_load(fh)
params = doc["/**"]["ros__parameters"]
for (group, key), (profile, value) in LIGHTER.items():
    if params[group][key] != profile:
        sys.exit(f"stage.sh: {group}.{key} is {params[group][key]}, not the profile's {profile}")
    params[group][key] = value
with open(path, "w") as fh:
    yaml.safe_dump(doc, fh, sort_keys=False)
PY
