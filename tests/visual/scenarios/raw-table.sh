# Raw view of a result as a text table, then its Format menu.
start
dclick 68 157                     # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 853 345                     # Raw
shot table $MASK_DURATION $MASK_RECENT
click 347 378                     # Format: Text table ⌄
shot format-menu $MASK_DURATION $MASK_RECENT
