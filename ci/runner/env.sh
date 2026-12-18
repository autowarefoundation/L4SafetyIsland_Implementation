# cspell:ignore cyclonedds scensim zenoh
# Environment for every integration step (source it; bash). Installed as /etc/l4si/env.sh
# in the CI images. Outside the images set L4SI_ROS_SETUP, L4SI_AUTOWARE_SETUP and
# L4SI_SCENSIM_SETUP to your own installs first.
# shellcheck shell=bash disable=SC1090

# ROS setup scripts read unset variables; never source them under `set -u`.
_l4si_nounset=0
case $- in *u*)
    _l4si_nounset=1
    set +u
    ;;
esac

source "${L4SI_ROS_SETUP:-/opt/ros/${ROS_DISTRO:-humble}/setup.bash}"
source "${L4SI_AUTOWARE_SETUP:-/opt/autoware/setup.bash}"
source "${L4SI_SCENSIM_SETUP:-/opt/scensim-ws/install/setup.bash}"

# scensim gives every process it starts its own middleware: the scenario side Cyclone on
# its localhost profile, the ego (rmw: zenoh) the router of the host settings. A shell
# that sources this file joins neither: Cyclone in domain 0, which no seat uses, and
# Autoware's own CYCLONEDDS_URI dropped. `scensim seat env ego` gives the ego's set.
unset CYCLONEDDS_URI
export RMW_IMPLEMENTATION=rmw_cyclonedds_cpp
export ROS_DOMAIN_ID=0

[ "$_l4si_nounset" = 1 ] && set -u
unset _l4si_nounset
