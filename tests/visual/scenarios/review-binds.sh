# Edit a cell, Review: SQL with $n placeholders and the bound values, then the
# literal preview. Cancel and Discard: nothing is ever applied.
start
dclick 108 190                    # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 783 346                     # Edit
dclick 742 474                    # row 1: total
key ctrl+a
type_text "99.50"
key Return
click 1035 379                    # Review
shot binds
click 581 408                     # Literal SQL
shot literal
click 927 572                     # Cancel
click 983 379                     # Discard
shot discarded $MASK_DURATION $MASK_ACTIVITY
