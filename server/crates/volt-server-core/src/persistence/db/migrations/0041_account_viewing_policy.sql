ALTER TABLE user_profile_settings ADD COLUMN max_uk_age BIGINT CHECK (max_uk_age IN (0,8,12,15,18));
ALTER TABLE user_profile_settings ADD COLUMN hide_unrated BIGINT CHECK (hide_unrated IN (0,1));
ALTER TABLE password_credentials ADD COLUMN must_change BIGINT NOT NULL DEFAULT 0 CHECK (must_change IN (0,1));
