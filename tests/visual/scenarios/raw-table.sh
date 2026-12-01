# Raw view of a result as a text table, then its Format menu.
start
dclick 108 191                    # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 853 345                     # Raw
shot table $MASK_DURATION $MASK_ACTIVITY
click 355 380                     # Format: Text table ⌄
shot format-menu $MASK_DURATION $MASK_ACTIVITY
