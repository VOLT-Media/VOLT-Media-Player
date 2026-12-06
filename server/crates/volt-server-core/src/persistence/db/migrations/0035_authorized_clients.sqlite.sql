-- Clients must be authorised before they can see any server data. Only a hash of
-- the issued client token is stored; the plaintext is returned to the client once.
CREATE TABLE authorized_clients (
    client_id text primary key,
    client_device_id text not null unique,
    name text not null,
    platform text not null,
    state text not null,
    pairing_code text null,
    token_hash text null,
    token_issued integer not null default 0,
    requested_at_ms integer not null,
    decided_at_ms integer null,
    decided_by_user_id text null references users(user_id) on delete set null,
    last_seen_at_ms integer null,
    remote_address text null
);
CREATE UNIQUE INDEX idx_authorized_clients_pairing_code
    ON authorized_clients(pairing_code) WHERE pairing_code IS NOT NULL;
CREATE UNIQUE INDEX idx_authorized_clients_token_hash
    ON authorized_clients(token_hash) WHERE token_hash IS NOT NULL;
CREATE INDEX idx_authorized_clients_state ON authorized_clients(state, requested_at_ms DESC);

CREATE TABLE server_access_policy (
    policy_id integer primary key check (policy_id = 1),
    account_creation_allowed integer not null default 0,
    trust_loopback_clients integer not null default 1,
    updated_at_ms integer not null
);
INSERT INTO server_access_policy (policy_id, account_creation_allowed, trust_loopback_clients, updated_at_ms)
VALUES (1, 0, 1, 0);
