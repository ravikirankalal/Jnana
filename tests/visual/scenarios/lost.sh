# A manual-reconnect connection whose backends are terminated from outside
# (pg_terminate_backend, as the live tests do on the local server): running a
# statement finds the loss. Strip with "Reconnect", outcome-unknown message.
config lost
start
psql -qXtA -d postgres -c "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'jnana_regress'" >/dev/null
click 400 120                     # editor
type_text "SELECT 7"
key ctrl+Return
wait_log '\] SELECT 7'
shot strip $MASK_ACTIVITY $MASK_LOST_TIME $MASK_LOST_STAMP $MASK_LOST_PID
