# The output panel docked to the right of the editor.
start
dclick 68 157                     # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 1065 345                    # output panel "⋯"
click 1097 423                    # Dock panel › Right
shot right $MASK_DURATION_RIGHT $MASK_ROW9_RIGHT $MASK_RECENT
