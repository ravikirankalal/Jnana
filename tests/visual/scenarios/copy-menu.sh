# The Copy menu with three rows selected (rows, then formats and options).
start
dclick 108 191                    # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 315 441                     # row 1
shift_click 315 501               # ... to row 3
click 926 345                     # Copy ⌄
shot menu $MASK_DURATION $MASK_ACTIVITY
