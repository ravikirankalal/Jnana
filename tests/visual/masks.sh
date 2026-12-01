# Named mask rectangles (logical px: x,y,w,h, relative to the window) for
# volatile regions, used by the scenarios' `shot` lines. script/regress.sh
# also masks the status bar's backend pid in every shot.

# Elapsed time in the output header ("1.68 ms"; mono, 7 characters up to 999 ms).
MASK_DURATION=748,335,62,20
# The same after a script, where "Statement 3 of 3 ⌄" precedes it.
MASK_SCRIPT_DURATION=698,335,62,20
# The same with the output docked right.
MASK_DURATION_RIGHT=0,0,0,0
# Relative time ("now") of the sidebar's Recent entries: one row, three rows.
MASK_RECENT=205,96,38,24
MASK_RECENT3=205,96,38,72
