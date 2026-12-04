# Status row over the output after a script ("Ran 3 statements ›"), expanded
# to one line per statement.
start
click 400 120                     # editor
type_text "SELECT 1 AS one; SELECT 'two' AS two; SELECT * FROM products ORDER BY id LIMIT 5"
key ctrl+shift+Return             # run script
wait_log '\] SELECT \* FROM products ORDER BY id LIMIT 5 ->'
click 360 377                     # "Ran 3 statements ›"
shot expanded $MASK_DURATION_SCRIPT $MASK_STEP_DURATIONS $MASK_ACTIVITY
