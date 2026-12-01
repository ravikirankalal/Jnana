# Named mask rectangles (logical px: x,y,w,h, relative to the window) for
# volatile regions, used by the scenarios' `shot` lines. script/regress.sh
# also masks the status bar's backend pid in every shot.

# Elapsed time in the output header ("1.68 ms": mono, always 7 characters
# from 0.00 to 999 ms, so nothing beside it moves). Also after a script, where
# "Statement 3 of 3 ⌄" precedes it.
MASK_DURATION=748,335,62,20
# The same while the Copy button says "Copied 3 rows as CSV" (wider, so the
# header's left part moves left).
MASK_DURATION_COPIED=658,335,62,20
# The same with the output docked right.
MASK_DURATION_RIGHT=836,102,58,20
# Per-statement times in the expanded status row (three rows).
MASK_STEP_DURATIONS=1060,392,56,72
# Relative time ("now") of the sidebar's Recent entries: one row, three rows.
MASK_RECENT=205,96,38,24
MASK_RECENT3=205,96,38,72
# Docked right: grid row 9 sits under the point where "Right" was clicked.
# GPUI sometimes keeps that row's hover background after the layout change,
# even after the pointer has been parked and nudged elsewhere (about 1 run in
# 3 locally); masked until the app recomputes hover on layout changes.
MASK_ROW9_RIGHT=630,400,494,32
