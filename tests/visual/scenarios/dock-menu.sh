# The output panel's "⋯" menu: dock bottom / right / fill.
start
dclick 108 191                    # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 1065 345                    # output panel "⋯"
shot menu $MASK_DURATION $MASK_ACTIVITY
