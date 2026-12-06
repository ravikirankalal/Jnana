-- Beekeeper Studio's app.db: the tables the reader looks at, with the
-- column names Beekeeper's migrations give them (types simplified).
CREATE TABLE connection_folder (id INTEGER PRIMARY KEY, name VARCHAR NOT NULL, description VARCHAR, color VARCHAR, expandedState BOOLEAN, workspaceId INTEGER DEFAULT -1, createdAt DATETIME, updatedAt DATETIME);
CREATE TABLE saved_connection (
    id INTEGER PRIMARY KEY, name VARCHAR, connectionType VARCHAR NOT NULL, host VARCHAR, port INTEGER, socketPath VARCHAR,
    socketPathEnabled BOOLEAN DEFAULT 0, username VARCHAR, domain VARCHAR, defaultDatabase VARCHAR, uri VARCHAR,
    uriHash VARCHAR, sshEnabled BOOLEAN DEFAULT 0, sshHost VARCHAR, sshPort INTEGER DEFAULT 22, sshKeyfile VARCHAR,
    sshUsername VARCHAR, sshBastionHost VARCHAR, sshBastionHostPort INTEGER, sshBastionUsername VARCHAR,
    sshBastionMode VARCHAR, sshBastionKeyfile VARCHAR, sshMode VARCHAR DEFAULT 'agent', ssl BOOLEAN DEFAULT 0,
    sslCaFile VARCHAR, sslCertFile VARCHAR, sslKeyFile VARCHAR, sslRejectUnauthorized BOOLEAN DEFAULT 1,
    labelColor VARCHAR DEFAULT 'default', connectionFolderId INTEGER, workspaceId INTEGER DEFAULT -1,
    password VARCHAR, sshPassword VARCHAR, sshKeyfilePassword VARCHAR, rememberPassword BOOLEAN DEFAULT 1,
    readOnlyMode BOOLEAN DEFAULT 0, createdAt DATETIME, updatedAt DATETIME, version INTEGER DEFAULT 0);
INSERT INTO connection_folder (id, name) VALUES (1, 'Production');
INSERT INTO saved_connection (id, name, connectionType, host, port, username, defaultDatabase, password, connectionFolderId)
    VALUES (1, 'Shop', 'postgresql', 'db.example.com', 5432, 'app', 'shop', '{"iv":"fixture","content":"notreal"}', 1);
INSERT INTO saved_connection (id, name, connectionType, host, port, username, defaultDatabase, ssl, sslCaFile, sslRejectUnauthorized)
    VALUES (2, 'Blog', 'mariadb', 'blog.example.com', 3306, 'blog', 'blog', 1, '/etc/ssl/blog-ca.pem', 1);
INSERT INTO saved_connection (id, name, connectionType, host, port, username, defaultDatabase, sshEnabled, sshHost, sshPort, sshUsername, sshMode, sshKeyfile, sshBastionHost, sshBastionHostPort, sshBastionUsername, sshBastionMode)
    VALUES (3, 'Ledger', 'mysql', '10.0.1.20', 3306, 'ledger', 'ledger', 1, 'inner.example.com', 22, 'ops', 'keyfile', '/home/someone/.ssh/id_ed25519', 'outer.example.com', 2200, 'jump', 'agent');
INSERT INTO saved_connection (id, name, connectionType, host, port, defaultDatabase)
    VALUES (4, 'Local file', 'sqlite', NULL, NULL, '/home/someone/data.db');
INSERT INTO saved_connection (id, name, connectionType, host, port, username, defaultDatabase)
    VALUES (5, 'Warehouse', 'redshift', 'dw.example.com', 5439, 'analyst', 'dev');
