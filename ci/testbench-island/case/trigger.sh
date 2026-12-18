#!/usr/bin/env bash
# cspell:ignore datagram
# The scenario's fault trigger (CustomCommandAction "$(env L4SI_FAULT_TRIGGER true) <verb>"):
# one UDP datagram with the verb to the fault injector on this host, then return at once.
set -u
printf '%s' "${1:?a verb, e.g. hpc-lost}" >"/dev/udp/127.0.0.1/${L4SI_INJECTOR_PORT:-47480}"
