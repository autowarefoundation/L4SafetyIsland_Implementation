# Island-internal: the gPTP (802.1AS) sync state of the island's port, for N12
# si_time_quality_monitor (A2). PROVISIONAL producer: the platform's gPTP
# stack, a WP1 input; the host tests script it.

builtin_interfaces/Time stamp

# The port is synchronised to a grandmaster.
bool synchronized

# Offset of the local clock from the grandmaster, nanoseconds.
int64 offset_ns
