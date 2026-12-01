# The grid's context menu with its "Copy 3 rows as ›" submenu open.
start
dclick 108 191                    # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 315 441                     # row 1
shift_click 315 501               # ... to row 3
rclick 400 471                    # context menu on row 2
hover 461 627                     # Copy 3 rows as ›
shot submenu $MASK_DURATION $MASK_ACTIVITY
