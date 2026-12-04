# The Activity tab's bound row: Apply an edit and read the log of BEGIN, the
# UPDATE with its "-- $1 = 99.50, $2 = 1" values, and COMMIT. This is the one
# scenario that writes to jnana_regress, so it sorts last and puts the value
# back when it ends (the database is rebuilt on every run anyway).
trap 'psql -qXtA -d jnana_regress -c "UPDATE orders SET total = 858.63 WHERE id = 1" >/dev/null' EXIT
start
dclick 108 190                    # sidebar: orders
wait_log '\] SELECT \* FROM public\.orders'
click 783 346                     # Edit
dclick 742 474                    # row 1: total
key ctrl+a
type_text "99.50"
key Return
click 1035 379                    # Review
click 991 572                     # Apply
wait_log '\] SELECT \* FROM public\.orders'   # the grid reloads after COMMIT
click 504 346                     # Activity
shot rows crop=375,390,630,120
