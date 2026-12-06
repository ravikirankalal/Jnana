-- pgadmin4.db as pgAdmin 4 v7 and later leave it (libpq options in connection_params).
CREATE TABLE servergroup (id INTEGER NOT NULL, user_id INTEGER NOT NULL, name VARCHAR(128) NOT NULL, PRIMARY KEY (id));
CREATE TABLE server (
    id INTEGER NOT NULL, user_id INTEGER NOT NULL, servergroup_id INTEGER NOT NULL, name VARCHAR(128) NOT NULL,
    host VARCHAR(128), port INTEGER NOT NULL, maintenance_db VARCHAR(64), username VARCHAR(64), password VARCHAR(64),
    save_password INTEGER DEFAULT 0 NOT NULL, role VARCHAR(64), comment VARCHAR(1024), discovery_id VARCHAR(128),
    db_res TEXT, passexec_cmd TEXT, passexec_expiration INTEGER, bgcolor TEXT, fgcolor TEXT, service TEXT,
    use_ssh_tunnel INTEGER DEFAULT 0, tunnel_host TEXT, tunnel_port TEXT, tunnel_username TEXT,
    tunnel_authentication INTEGER DEFAULT 0 NOT NULL, tunnel_identity_file TEXT, tunnel_password TEXT,
    shared BOOLEAN, kerberos_conn BOOLEAN DEFAULT 0 NOT NULL, cloud_status INTEGER DEFAULT 0, connection_params TEXT,
    tunnel_keep_alive INTEGER DEFAULT 0, prepare_threshold INTEGER, shared_username TEXT, tags TEXT, post_connection_sql TEXT,
    PRIMARY KEY (id));
INSERT INTO servergroup VALUES (1, 1, 'Servers');
INSERT INTO server (id, user_id, servergroup_id, name, host, port, maintenance_db, username, save_password, use_ssh_tunnel, tunnel_authentication, connection_params)
    VALUES (1, 1, 1, 'orderdb', 'order-db', 5432, 'orderdb', 'orderuser', 0, 0, 0, '{"sslmode": "prefer", "connect_timeout": 10, "sslcert": "<STORAGE_DIR>/.postgresql/postgresql.crt", "sslkey": "<STORAGE_DIR>/.postgresql/postgresql.key"}');
INSERT INTO server (id, user_id, servergroup_id, name, host, port, maintenance_db, username, save_password, use_ssh_tunnel, tunnel_host, tunnel_port, tunnel_username, tunnel_authentication, connection_params)
    VALUES (2, 1, 1, 'paymentdb', 'payment-db', 5432, 'paymentdb', 'paymentuser', 0, 1, 'jump.example.com', '22', 'deploy', 0, '{"sslmode": "require", "connect_timeout": 10}');
