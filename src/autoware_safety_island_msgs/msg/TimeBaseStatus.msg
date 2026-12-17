# Island-internal: N12 si_time_quality_monitor's verdict on the time base, for
# N1 si_safety_gateway (A3, 1 Hz). A lost or degraded time base invalidates
# every age check N1 makes (design V1.0 section 6.1, N12).

uint8 REASON_NONE = 0
# No sync report within the sync timeout, or none since boot.
uint8 REASON_NO_REPORT = 1
# A report said the port is not synchronised.
uint8 REASON_NOT_SYNCHRONIZED = 2
# A report's offset from the grandmaster is beyond the bound.
uint8 REASON_OFFSET_OUT_OF_BOUND = 3

builtin_interfaces/Time stamp

# True while the time base is fit for age checks.
bool valid

# Why it is not valid; REASON_NONE while valid.
uint8 reason

# Fault code for N8's table (FaultEvent.CODE_*; 0 = none):
# CODE_TIME_BASE_INVALID while the time base is invalid after it was valid
# once. N1 reports it to N8 (B15).
uint32 fault_code
