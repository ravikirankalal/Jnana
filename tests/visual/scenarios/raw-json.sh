# Raw view as JSON.
start
dclick 68 157                     # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 853 345                     # Raw
click 347 378                     # Format ⌄
click 300 488                     # JSON
shot json $MASK_DURATION $MASK_RECENT
