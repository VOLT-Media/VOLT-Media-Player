ALTER TABLE hardware_acceleration_policy ADD COLUMN encoding_profile TEXT NOT NULL DEFAULT 'normal' CHECK (encoding_profile IN ('normal', 'performance', 'quality'));
