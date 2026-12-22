-- Optional sign-in through the owner's own OpenID Connect provider. There is at most one.
CREATE TABLE single_sign_on_provider (
    singleton BIGINT PRIMARY KEY CHECK (singleton = 1),
    enabled BIGINT NOT NULL CHECK (enabled IN (0, 1)),
    name TEXT NOT NULL,
    issuer TEXT NOT NULL,
    client_id TEXT NOT NULL,
    client_secret TEXT NULL,
    allow_home_network BIGINT NOT NULL CHECK (allow_home_network IN (0, 1)),
    addresses_json TEXT NOT NULL,
    new_people TEXT NOT NULL CHECK (new_people IN ('nobody', 'listed', 'anyone')),
    allowed_emails_json TEXT NOT NULL,
    all_libraries BIGINT NOT NULL CHECK (all_libraries IN (0, 1)),
    updated_at_ms BIGINT NOT NULL
);

-- What people who join through the provider may watch when all_libraries is 0.
CREATE TABLE single_sign_on_libraries (
    library_id TEXT PRIMARY KEY REFERENCES library_roots(library_root_id) ON DELETE CASCADE
);

-- Which provider account belongs to which VOLT account. The provider's own subject is
-- the only thing that identifies somebody; the label is for people to read.
CREATE TABLE single_sign_on_accounts (
    issuer TEXT NOT NULL,
    subject TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    label TEXT NOT NULL,
    connected_at_ms BIGINT NOT NULL,
    PRIMARY KEY (issuer, subject),
    UNIQUE (user_id, issuer)
);

-- 0 for people who joined through the provider and never chose a password.
ALTER TABLE password_credentials ADD COLUMN has_password BIGINT NOT NULL DEFAULT 1;
