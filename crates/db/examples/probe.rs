fn main() {
    jnana_db::runtime().block_on(async {
        let cfg = || oracle_rs::Config::new("localhost", 1521, "FREEPDB1", "jnana", "jnana");
        let a = oracle_rs::Connection::connect_with_config(cfg()).await.unwrap();
        for sql in ["SELECT * FROM no_such_table", "SELECT 1 FROM dual", "SELECT 1/0 FROM dual", "SELECT 1 FROM dual", "SELECT DBMS_SESSION.UNIQUE_SESSION_ID, SYS_CONTEXT('USERENV','SID') FROM dual", "SELECT count(*) FROM user_role_privs", "SELECT privilege FROM session_privs", "SELECT * FROM v$session"] {
            let r = a.execute(sql, &[]).await;
            println!("{sql}: {:?}", r.map(|r| r.rows.iter().map(|r| r.get(0).map(|v| v.to_string())).collect::<Vec<_>>()).map_err(|e| e.to_string()));
        }
    });
}
