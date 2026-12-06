use super::persistence::IdentityStore;
use super::profile::{AgeGroup, PinChange, ProfileError, ProfileSettings, ViewingRule};
use super::service::{hash_secret, verify_secret};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx};
use anyhow::Result;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{DeviceId, UserId};

impl IdentityStore {
    pub fn profile_settings(&self, user: UserId) -> Result<ProfileSettings> {
        let db = self.datastore.clone();
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(
                db.read_exec(),
                "SELECT age_group, pin_hash, max_uk_age, hide_unrated FROM user_profile_settings WHERE user_id={}",
                &[SqlArg::Text(user.to_string())],
            )
            .await?;
            row.map(|r| {
                let age_group = AgeGroup::parse(&r.text("age_group")?)?;
                let rule = match r.opt_i64("hide_unrated")? {
                    Some(hide) => ViewingRule { maximum: r.opt_i64("max_uk_age")?.map(u8::try_from).transpose()?, hide_unrated: hide != 0 },
                    None => age_group.into(),
                };
                Ok(ProfileSettings {
                    age_group, rule,
                    pin_enabled: r.opt_text("pin_hash")?.is_some(),
                })
            })
            .unwrap_or_else(|| Ok(ProfileSettings::default()))
        })
    }

    pub fn set_profile_settings(
        &self,
        user: UserId,
        age: AgeGroup,
        pin: PinChange,
        rule: Option<ViewingRule>,
    ) -> Result<ProfileSettings> {
        anyhow::ensure!(rule.is_none_or(|r| matches!(r.maximum, None | Some(0 | 8 | 12 | 15 | 18))), "Choose a valid UK certification.");
        let (change_pin, hash) = match pin {
            PinChange::Keep => (false, None),
            PinChange::Remove => (true, None),
            PinChange::Set(pin) => {
                if !(4..=6).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(ProfileError::InvalidPin.into());
                }
                (true, Some(hash_secret(&pin)?))
            }
        };
        self.with_transaction(move |tx| { let hash=hash.clone(); Box::pin(async move {
            tx.execute("INSERT INTO user_profile_settings(user_id,age_group) VALUES ({},{}) ON CONFLICT(user_id) DO NOTHING", &[SqlArg::Text(user.to_string()),SqlArg::Text(age.as_str().into())]).await?;
            if let Some(rule) = rule {
                tx.execute("UPDATE user_profile_settings SET age_group={},max_uk_age={},hide_unrated={} WHERE user_id={}", &[SqlArg::Text(age.as_str().into()),SqlArg::OptI64(rule.maximum.map(i64::from)),SqlArg::I64(i64::from(rule.hide_unrated)),SqlArg::Text(user.to_string())]).await?;
            } else {
                // Older clients send the preset even for a PIN-only change.
                tx.execute("UPDATE user_profile_settings SET max_uk_age=NULL, hide_unrated=NULL, age_group={} WHERE user_id={} AND age_group<>{}", &[SqlArg::Text(age.as_str().into()),SqlArg::Text(user.to_string()),SqlArg::Text(age.as_str().into())]).await?;
            }
            if change_pin {
                tx.execute("UPDATE user_profile_settings SET pin_hash={}, revision=revision+1, failed_attempts=0, locked_until_ms=0 WHERE user_id={}", &[SqlArg::OptText(hash),SqlArg::Text(user.to_string())]).await?;
            }
            Ok(())
        })})?;
        self.profile_settings(user)
    }

    /// Every attempt is serialized by an UPDATE on the profile row, including
    /// PostgreSQL. Failed attempts commit rather than being rolled back as errors.
    pub fn verify_profile_pin(&self, user: UserId, pin: Option<&str>) -> Result<i64> {
        let pin = pin.map(str::to_owned);
        let outcome = self.with_transaction(move |tx| { let pin=pin.clone(); Box::pin(async move {
            tx.execute("UPDATE user_profile_settings SET revision=revision WHERE user_id={}", &[SqlArg::Text(user.to_string())]).await?;
            let Some(row) = SqlRuntime::fetch_optional(SqlExec::Tx(tx), "SELECT pin_hash,revision,failed_attempts,locked_until_ms FROM user_profile_settings WHERE user_id={}", &[SqlArg::Text(user.to_string())]).await? else { return Ok(Ok(0)); };
            let revision = row.i64("revision")?;
            let Some(hash) = row.opt_text("pin_hash")? else { return Ok(Ok(revision)); };
            let now=TimestampMs::now().0 as i64;
            let until=row.i64("locked_until_ms")?;
            if until>now { return Ok(Err(ProfileError::PinLocked)); }
            let Some(pin)=pin else { return Ok(Err(ProfileError::PinRequired)); };
            let valid = pin.len()<=6 && pin.len()>=4 && pin.bytes().all(|b|b.is_ascii_digit()) && verify_secret(&pin,&hash).is_ok();
            if valid {
                tx.execute("UPDATE user_profile_settings SET failed_attempts=0,locked_until_ms=0 WHERE user_id={}", &[SqlArg::Text(user.to_string())]).await?;
                return Ok(Ok(revision));
            }
            let attempts=if until>0 {1} else {row.i64("failed_attempts")?+1};
            let until=if attempts>=5 {now+300_000} else {0};
            tx.execute("UPDATE user_profile_settings SET failed_attempts={},locked_until_ms={} WHERE user_id={}", &[SqlArg::I64(attempts),SqlArg::I64(until),SqlArg::Text(user.to_string())]).await?;
            Ok(Err(if attempts>=5 {ProfileError::PinLocked} else {ProfileError::IncorrectPin}))
        })})?;
        outcome.map_err(Into::into)
    }

    pub fn unlocked_profile_revision(&self, user: UserId, device: DeviceId) -> Result<Option<i64>> {
        let db = self.datastore.clone();
        wait_for_sql(async move {
            let row=SqlRuntime::fetch_optional(db.read_exec(), "SELECT p.pin_hash,p.revision,u.profile_revision,u.user_id AS unlocked_user FROM user_profile_settings p LEFT JOIN device_profile_unlocks u ON u.device_id={} WHERE p.user_id={}", &[SqlArg::Text(device.to_string()),SqlArg::Text(user.to_string())]).await?;
            let Some(row) = row else {
                return Ok(Some(0));
            };
            let unlocked = row.opt_text("pin_hash")?.is_none()
                || (row.opt_text("unlocked_user")?.as_deref() == Some(user.to_string().as_str())
                    && row.opt_i64("profile_revision")? == Some(row.i64("revision")?));
            Ok(unlocked.then_some(row.i64("revision")?))
        })
    }

    pub(crate) async fn activate_profile_in(
        tx: &mut SqlTx<'_>,
        user: UserId,
        device: DeviceId,
        revision: Option<i64>,
    ) -> Result<()> {
        // A row must exist before locking: UPDATE alone cannot lock an absent
        // PostgreSQL row while another transaction enables the first PIN.
        tx.execute("INSERT INTO user_profile_settings(user_id,age_group) VALUES ({},'adult') ON CONFLICT(user_id) DO NOTHING", &[SqlArg::Text(user.to_string())]).await?;
        // Serialize with PIN changes before checking the verified revision.
        tx.execute(
            "UPDATE user_profile_settings SET revision=revision WHERE user_id={}",
            &[SqlArg::Text(user.to_string())],
        )
        .await?;
        if let Some(revision) = revision {
            let row = SqlRuntime::fetch_optional(
                SqlExec::Tx(tx),
                "SELECT revision FROM user_profile_settings WHERE user_id={}",
                &[SqlArg::Text(user.to_string())],
            )
            .await?;
            if row.map(|r| r.i64("revision")).transpose()?.unwrap_or(0) != revision {
                return Err(ProfileError::PinRequired.into());
            }
        }
        tx.execute("INSERT INTO device_profile_unlocks(device_id,user_id,profile_revision) VALUES ({},{},COALESCE((SELECT revision FROM user_profile_settings WHERE user_id={}),0)) ON CONFLICT(device_id) DO UPDATE SET user_id=excluded.user_id,profile_revision=excluded.profile_revision", &[SqlArg::Text(device.to_string()),SqlArg::Text(user.to_string()),SqlArg::Text(user.to_string())]).await?;
        Ok(())
    }
    pub fn activate_profile(
        &self,
        user: UserId,
        device: DeviceId,
        revision: Option<i64>,
    ) -> Result<()> {
        self.with_transaction(move |tx| {
            Box::pin(async move { Self::activate_profile_in(tx, user, device, revision).await })
        })
    }
    pub fn lock_profile(&self, user: UserId, device: DeviceId) -> Result<()> {
        self.with_transaction(move |tx| Box::pin(async move {
            tx.execute("UPDATE device_profile_unlocks SET user_id=NULL WHERE device_id={} AND user_id={}", &[SqlArg::Text(device.to_string()),SqlArg::Text(user.to_string())]).await?;
            Ok(())
        }))
    }
}
