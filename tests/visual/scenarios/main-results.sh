# Main window with a result grid and the table inspector: double-clicking a
# table in the sidebar opens its table tab, which runs its table query.
start
dclick 68 157                     # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
shot main $MASK_DURATION $MASK_RECENT
