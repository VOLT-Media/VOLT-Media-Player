-- Links an administrator hands to one person: an invitation to create an account,
-- or a one-time password reset. Only a hash of the link's secret is stored.
CREATE TABLE account_links (
    link_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('invite', 'password_reset')),
    token_hash TEXT NOT NULL UNIQUE,
    label TEXT NULL,
    created_by_user_id TEXT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    user_id TEXT NULL REFERENCES users(user_id) ON DELETE CASCADE,
    all_libraries BIGINT NOT NULL DEFAULT 0 CHECK (all_libraries IN (0, 1)),
    max_uses BIGINT NOT NULL CHECK (max_uses > 0),
    used_count BIGINT NOT NULL DEFAULT 0 CHECK (used_count >= 0 AND used_count <= max_uses),
    created_at_ms BIGINT NOT NULL,
    expires_at_ms BIGINT NOT NULL,
    CHECK ((kind = 'password_reset') = (user_id IS NOT NULL))
);
CREATE INDEX account_links_user_idx ON account_links(user_id);
CREATE TABLE account_link_libraries (
    link_id TEXT NOT NULL REFERENCES account_links(link_id) ON DELETE CASCADE,
    library_id TEXT NOT NULL REFERENCES library_roots(library_root_id) ON DELETE CASCADE,
    PRIMARY KEY (link_id, library_id)
);
