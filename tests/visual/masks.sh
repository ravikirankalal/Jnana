# Named mask rectangles (logical px: x,y,w,h, relative to the window) for
# volatile regions, used by the scenarios' `shot` lines. script/regress.sh
# also masks the status bar's backend pid in every shot.

# Elapsed time in the output header ("1.68 ms": mono, always 7 characters
# from 0.00 to 999 ms, so nothing beside it moves), in a table tab, where the
# Edit toggle follows it.
MASK_DURATION=680,337,62,20
# The same after a script in a query tab ("5 rows 1.48 ms", no Edit toggle).
MASK_DURATION_SCRIPT=748,337,62,20
# The same while the Copy button says "Copied 3 rows as CSV" (wider, so the
# header's left part moves left).
MASK_DURATION_COPIED=588,337,62,20
# The same with the output docked right.
MASK_DURATION_RIGHT=768,104,62,20
# Per-statement times in the expanded status row (three rows).
MASK_STEP_DURATIONS=1060,392,56,72
# Docked right: grid row 9 sits under the point where "Right" was clicked.
# GPUI sometimes keeps that row's hover background after the layout change,
# even after the pointer has been parked and nudged elsewhere (about 1 run in
# 3 locally); masked until the app recomputes hover on layout changes.
MASK_ROW9_RIGHT=630,432,494,32
# The Activity tab's count in a table tab: the inspector's and the table
# query's internal statements land in either order around the shot (9 or 10).
MASK_ACTIVITY=520,337,32,20

# Phase 4 (confirm-commits profile, session list, lost session).
# The status bar's mode and session segments ("Confirm commits", "Session 3")
# follow the backend pid, whose width varies (4 to 6 digits).
MASK_STATUS_TAIL=540,876,220,24
# The session list's three backend pids (right-aligned, one per session row).
MASK_SESSION_PIDS=372,583,66,105
# Lost session: the strip's "lost its session at 08:02", the Messages entry's
# timestamp, and the status bar's pid (the layout there has no mode segment).
MASK_LOST_TIME=440,372,540,20
MASK_LOST_STAMP=1045,413,65,20
MASK_LOST_PID=495,876,150,24
