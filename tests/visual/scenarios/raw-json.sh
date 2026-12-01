# Raw view as JSON.
start
dclick 108 191                    # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 853 345                     # Raw
click 355 380                     # Format ⌄
click 341 491                     # JSON
shot json $MASK_DURATION $MASK_ACTIVITY
