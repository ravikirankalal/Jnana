# A confirm-commits connection limited to 3 sessions: three table tabs take
# S1 to S3 ("3 of 3 sessions" on the connection tab, "Session 3" in the status
# bar), the session list opens from the status bar, and a fourth table tab asks
# which session to join.
config sessions
start
dclick 108 141                    # sidebar: customers (S1)
wait_log '\] SELECT \* FROM public\.customers'
dclick 108 190                    # orders (S2)
wait_log '\] SELECT \* FROM public\.orders'
dclick 108 215                    # products (S3)
wait_log '\] SELECT \* FROM public\.products'
shot tabs $MASK_DURATION $MASK_ACTIVITY $MASK_STATUS_TAIL
click 603 887                     # status bar: Session 3
shot list $MASK_DURATION $MASK_ACTIVITY $MASK_STATUS_TAIL $MASK_SESSION_PIDS
key Escape
dclick 108 166                    # order_items: all 3 sessions are in use
shot join $MASK_DURATION $MASK_ACTIVITY $MASK_STATUS_TAIL $MASK_SESSION_PIDS
