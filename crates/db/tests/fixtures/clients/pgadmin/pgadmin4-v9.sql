-- pgadmin4.db as pgAdmin 9.20 (desktop mode) made it: `setup.py setup-db`,
-- then `setup.py load-servers` with three made-up servers. The CREATE TABLE
-- statements are pgAdmin's; the rows hold every column that was not NULL.
-- Its `user` table is left out, so keys aren't checked (as in SQLite's dumps).
PRAGMA foreign_keys=OFF;
CREATE TABLE "server" (
	id INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT,
	user_id INTEGER NOT NULL,
	servergroup_id INTEGER NOT NULL,
	name VARCHAR(128) NOT NULL,
	host VARCHAR(128),
	port INTEGER,
	maintenance_db VARCHAR(64),
	username VARCHAR(64),
	comment VARCHAR(1024),
	password VARCHAR,
	role VARCHAR(64),
	discovery_id VARCHAR,
	db_res VARCHAR,
	bgcolor VARCHAR(10),
	fgcolor VARCHAR(10),
	service VARCHAR,
	use_ssh_tunnel INTEGER DEFAULT '0',
	tunnel_host VARCHAR,
	tunnel_port VARCHAR,
	tunnel_username VARCHAR,
	tunnel_authentication INTEGER DEFAULT '0',
	tunnel_identity_file VARCHAR,
	tunnel_password VARCHAR,
	save_password INTEGER DEFAULT '0',
	shared BOOLEAN,
	kerberos_conn BOOLEAN DEFAULT 'false',
	cloud_status INTEGER DEFAULT '0',
	passexec_cmd VARCHAR,
	passexec_expiration INTEGER,
	connection_params JSON,
	shared_username VARCHAR(64),
	prepare_threshold INTEGER,
	tunnel_keep_alive INTEGER DEFAULT '0',
	tags JSON,
	is_adhoc INTEGER DEFAULT '0', post_connection_sql VARCHAR, db_res_type VARCHAR(32) DEFAULT 'databases', tunnel_prompt_password INTEGER DEFAULT '0', passexec_name TEXT, auth_method VARCHAR(32) DEFAULT 'password' NOT NULL,
	FOREIGN KEY(user_id) REFERENCES user (id) ON DELETE CASCADE,
	FOREIGN KEY(servergroup_id) REFERENCES servergroup (id)
);
CREATE TABLE servergroup (
	id INTEGER NOT NULL,
	user_id INTEGER NOT NULL,
	name VARCHAR(128) NOT NULL,
	PRIMARY KEY (id),
	FOREIGN KEY(user_id) REFERENCES "user" (id) ON DELETE CASCADE,
	UNIQUE (user_id, name)
);
INSERT INTO servergroup VALUES (1, 1, 'Servers');
INSERT INTO servergroup VALUES (2, 1, 'Clients/EU');
INSERT INTO server (id, user_id, servergroup_id, name, host, port, maintenance_db, username, tunnel_port, shared, kerberos_conn, cloud_status, connection_params, tunnel_keep_alive, tags, is_adhoc, db_res_type, tunnel_prompt_password, auth_method)
VALUES (1, 1, 1, 'local dev', 'localhost', 5432, 'postgres', 'postgres', '22', 0, 0, 0, '{"sslmode": "prefer"}', 0, 'null', 0, 'databases', 0, 'password');
INSERT INTO server (id, user_id, servergroup_id, name, host, port, maintenance_db, username, use_ssh_tunnel, tunnel_host, tunnel_port, tunnel_username, tunnel_authentication, tunnel_identity_file, shared, kerberos_conn, cloud_status, connection_params, tunnel_keep_alive, tags, is_adhoc, db_res_type, tunnel_prompt_password, auth_method)
VALUES (2, 1, 2, 'orders (eu)', 'orders-db.example.com', 5433, 'orders', 'orders_ro', 1, 'bastion.example.com', '2222', 'ops', 1, '/home/someone/.ssh/id_ed25519', 0, 0, 0, '{"sslmode": "verify-full", "sslrootcert": "<STORAGE_DIR>/.postgresql/root.crt"}', 0, 'null', 0, 'databases', 0, 'password');
INSERT INTO server (id, user_id, servergroup_id, name, port, maintenance_db, username, service, tunnel_port, shared, kerberos_conn, cloud_status, connection_params, tunnel_keep_alive, tags, is_adhoc, db_res_type, tunnel_prompt_password, auth_method)
VALUES (3, 1, 1, 'by service', 5432, 'postgres', 'postgres', 'shop', '22', 0, 0, 0, '{"sslmode": "prefer"}', 0, 'null', 0, 'databases', 0, 'password');
