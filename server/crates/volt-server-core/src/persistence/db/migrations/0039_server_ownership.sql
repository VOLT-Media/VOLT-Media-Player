CREATE TABLE server_ownership (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    user_id TEXT UNIQUE REFERENCES users(user_id) ON DELETE RESTRICT
);
INSERT INTO server_ownership (singleton, user_id)
VALUES (1, (SELECT user_id FROM users ORDER BY created_at_ms, user_id LIMIT 1));
