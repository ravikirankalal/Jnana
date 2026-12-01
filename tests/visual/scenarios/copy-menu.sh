# The Copy menu with three rows selected (rows, then formats and options).
start
dclick 68 157                     # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 275 405                     # row 1
shift_click 275 465               # ... to row 3
click 926 345                     # Copy ⌄
shot menu $MASK_DURATION $MASK_RECENT
