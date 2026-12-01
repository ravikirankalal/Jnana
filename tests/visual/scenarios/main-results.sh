# Main window with a result grid and the table inspector: double-clicking a
# table in the sidebar previews it (SELECT * ... LIMIT 100) and selects it.
start
dclick 68 157                     # sidebar: orders
wait_log '\] SELECT \* ->'
shot main $MASK_DURATION $MASK_RECENT
