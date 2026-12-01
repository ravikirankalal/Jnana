# The Copy button's confirmation ("Copied 3 rows as CSV", shown for 2 s).
start
dclick 68 157                     # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 275 405                     # row 1
shift_click 275 465               # ... to row 3
rclick 300 435                    # context menu on row 2
hover 360 530                     # Copy 3 rows as ›
click 533 557                     # CSV
shot confirmation $MASK_DURATION_COPIED $MASK_RECENT
