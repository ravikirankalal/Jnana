-- pgadmin4.db as pgAdmin 4 v4.x leaves it (SSL settings as columns).
CREATE TABLE user (id INTEGER NOT NULL, email VARCHAR(256), password VARCHAR(256), active BOOLEAN NOT NULL, PRIMARY KEY (id));
CREATE TABLE servergroup (id INTEGER NOT NULL, user_id INTEGER NOT NULL, name VARCHAR(128) NOT NULL, PRIMARY KEY (id));
CREATE TABLE server (
    id INTEGER NOT NULL, user_id INTEGER NOT NULL, servergroup_id INTEGER NOT NULL, name VARCHAR(128) NOT NULL,
    host VARCHAR(128), port INTEGER NOT NULL, maintenance_db VARCHAR(64), username VARCHAR(64), password VARCHAR(64),
    role VARCHAR(64), ssl_mode VARCHAR(16) NOT NULL, comment VARCHAR(1024), discovery_id VARCHAR(128), hostaddr TEXT,
    db_res TEXT, passfile TEXT, sslcert TEXT, sslkey TEXT, sslrootcert TEXT, sslcrl TEXT, sslcompression INTEGER DEFAULT 0,
    bgcolor TEXT, fgcolor TEXT, service TEXT, use_ssh_tunnel INTEGER DEFAULT 0, tunnel_host TEXT, tunnel_port TEXT,
    tunnel_username TEXT, tunnel_authentication INTEGER DEFAULT 0, tunnel_identity_file TEXT, tunnel_password TEXT,
    connect_timeout INTEGER DEFAULT 0, PRIMARY KEY (id));
INSERT INTO user VALUES (1, 'pgadmin4@pgadmin.org', NULL, 1);
INSERT INTO servergroup VALUES (1, 1, 'Servers');
INSERT INTO servergroup VALUES (2, 1, 'Clients/EU');
INSERT INTO server (id, user_id, servergroup_id, name, host, port, maintenance_db, username, password, ssl_mode, use_ssh_tunnel, tunnel_port, tunnel_authentication)
    VALUES (1, 1, 1, 'local', 'localhost', 5432, 'postgres', 'postgres', NULL, 'prefer', 0, '22', 0);
INSERT INTO server (id, user_id, servergroup_id, name, host, port, maintenance_db, username, password, ssl_mode, sslrootcert, use_ssh_tunnel, tunnel_host, tunnel_port, tunnel_username, tunnel_authentication, tunnel_identity_file)
    VALUES (2, 1, 2, 'orders', 'orders-db.internal', 5433, 'orders', 'orders_ro', 'gAAAAABfixtureEncryptedNotReal', 'verify-full', '/home/someone/.postgresql/root.crt', 1, 'bastion.example.com', '2222', 'ops', 1, '/home/someone/.ssh/id_rsa');
INSERT INTO server (id, user_id, servergroup_id, name, host, port, maintenance_db, username, ssl_mode, service)
    VALUES (3, 1, 1, 'by service', NULL, 5432, 'postgres', NULL, 'prefer', 'reports');
