# The grid's context menu with its "Copy 3 rows as ›" submenu open.
start
dclick 68 157                     # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 275 405                     # row 1
shift_click 275 465               # ... to row 3
rclick 300 435                    # context menu on row 2
hover 360 530                     # Copy 3 rows as ›
shot submenu $MASK_DURATION $MASK_RECENT
