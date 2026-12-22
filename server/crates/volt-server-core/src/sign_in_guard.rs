//! Slows down password guessing without letting a stranger lock the real person out.
//!
//! Wrong passwords are counted per account *and* per place they come from, so one
//! visitor's guesses never use up another's. A device that has signed in to the
//! account before has a count of its own. Counts live in memory: a restart is the
//! owner's to do, not a guesser's.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::rate_limit::RateLimiter;

const MINUTE: Duration = Duration::from_secs(60);
/// Wrong passwords before the first wait.
const FREE_GUESSES: u32 = 10;
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);
/// A place that stops guessing for this long starts afresh.
const FORGET_AFTER: Duration = Duration::from_secs(2 * 60 * 60);
/// The id given to Jellyfin apps that send none. It says nothing about the device.
pub const UNNAMED_DEVICE_ID: &str = "jellyfin-rest";
const MAX_TRACKED_KEYS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Too many failed sign-in attempts. Try again in {}.", minutes(.0))]
pub struct TooManySignInFailures(pub Duration);

/// `wait` in whole minutes, rounded up, as words.
pub fn minutes(wait: &Duration) -> String {
    match wait.as_secs().div_ceil(60).max(1) {
        1 => "a minute".to_string(),
        count => format!("{count} minutes"),
    }
}

/// Who is trying to sign in, and from where.
#[derive(Debug, Clone)]
pub struct SignInAttempt<'a> {
    pub username: &'a str,
    /// `None` when the request did not come over the network.
    pub address: Option<IpAddr>,
    pub away_from_home: bool,
    /// The device's id, if this account has signed in on it before.
    pub known_device: Option<&'a str>,
}

impl SignInAttempt<'_> {
    fn account(&self) -> String {
        account_key(self.username)
    }

    fn source(&self) -> String {
        let address = self.address.map(network_key).unwrap_or_default();
        match self.known_device {
            Some(device) => format!("{address} {device}"),
            None => address,
        }
    }
}

#[derive(Debug)]
pub struct SignInGuard {
    /// Guesses at one account from one place.
    guesses: GrowingWait,
    /// Guesses from one address at any account, by devices nobody has used before.
    per_address: RateLimiter,
    /// Guesses at one account from anywhere on the internet, by such devices.
    per_account_away: RateLimiter,
}

impl Default for SignInGuard {
    fn default() -> Self {
        Self {
            guesses: GrowingWait::default(),
            per_address: RateLimiter::new(30, MINUTE),
            per_account_away: RateLimiter::new(30, MINUTE),
        }
    }
}

impl SignInGuard {
    /// Counts a guess before the password is checked, so that many sent at once
    /// cannot slip through together. Follow with [`Self::password_was_right`] when
    /// it was not a guess after all.
    pub fn begin(&self, attempt: &SignInAttempt) -> Result<(), TooManySignInFailures> {
        let (account, source) = (attempt.account(), attempt.source());
        if let Some(wait) = self.guesses.wait(&account, &source) {
            return Err(TooManySignInFailures(wait));
        }
        if attempt.known_device.is_none() {
            if let Some(address) = attempt.address.map(network_key)
                && !self.per_address.allow(&address)
            {
                return Err(TooManySignInFailures(MINUTE));
            }
            if attempt.away_from_home && !self.per_account_away.allow(&account) {
                return Err(TooManySignInFailures(MINUTE));
            }
        }
        self.guesses.count(account, source).map_err(TooManySignInFailures)
    }

    pub fn password_was_right(&self, attempt: &SignInAttempt) {
        let account = attempt.account();
        self.guesses.clear(&account, &attempt.source());
        if attempt.known_device.is_none() {
            if let Some(address) = attempt.address.map(network_key) {
                self.per_address.give_back(&address);
            }
            if attempt.away_from_home {
                self.per_account_away.give_back(&account);
            }
        }
    }

    /// Forgets every wrong password for `username`, wherever it came from.
    pub fn forget_account(&self, username: &str) {
        let account = account_key(username);
        self.guesses.clear_account(&account);
        self.per_account_away.clear(&account);
    }
}

fn account_key(username: &str) -> String {
    username.trim().to_lowercase()
}

/// One home or phone usually has a whole /64 of IPv6 addresses to pick from.
fn network_key(address: IpAddr) -> String {
    match address.to_canonical() {
        IpAddr::V4(address) => address.to_string(),
        IpAddr::V6(address) => {
            Ipv6Addr::from(u128::from(address) & !u128::from(u64::MAX)).to_string()
        }
    }
}

/// Allows a few tries per key, then makes each further one wait twice as long.
#[derive(Debug, Default)]
pub struct GrowingWait {
    entries: Mutex<HashMap<(String, String), Tries>>,
}

#[derive(Debug, Clone, Copy)]
struct Tries {
    count: u32,
    last: Instant,
    blocked_until: Option<Instant>,
}

impl GrowingWait {
    pub fn wait(&self, account: &str, source: &str) -> Option<Duration> {
        let key = (account.to_string(), source.to_string());
        let until = self.entries().get(&key)?.blocked_until?;
        until
            .checked_duration_since(Instant::now())
            .filter(|wait| !wait.is_zero())
    }

    /// Counts one try, or says how long to wait before the next is allowed.
    pub fn count(&self, account: String, source: String) -> Result<(), Duration> {
        let now = Instant::now();
        let mut entries = self.entries();
        let key = (account, source);
        if entries.len() >= MAX_TRACKED_KEYS && !entries.contains_key(&key) {
            make_room(&mut entries, now);
        }
        let tries = entries.entry(key).or_insert(Tries {
            count: 0,
            last: now,
            blocked_until: None,
        });
        if let Some(until) = tries.blocked_until
            && until > now
        {
            return Err(until - now);
        }
        if now.duration_since(tries.last) >= FORGET_AFTER {
            tries.count = 0;
        }
        tries.count = tries.count.saturating_add(1);
        tries.last = now;
        tries.blocked_until = wait_after(tries.count).map(|wait| now + wait);
        Ok(())
    }

    pub fn clear(&self, account: &str, source: &str) {
        self.entries()
            .remove(&(account.to_string(), source.to_string()));
    }

    fn clear_account(&self, account: &str) {
        self.entries().retain(|(known, _), _| known != account);
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<(String, String), Tries>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn wait_after(count: u32) -> Option<Duration> {
    let doublings = count.checked_sub(FREE_GUESSES)?.min(6);
    Some((MINUTE * 2_u32.pow(doublings)).min(LONGEST_WAIT))
}

/// Drops what no longer matters, then the oldest quarter if that was not enough.
/// Refusing new keys instead would let made-up usernames shut everyone out.
fn make_room(entries: &mut HashMap<(String, String), Tries>, now: Instant) {
    entries.retain(|_, tries| now.duration_since(tries.last) < FORGET_AFTER);
    if entries.len() >= MAX_TRACKED_KEYS {
        let mut ages: Vec<Instant> = entries.values().map(|tries| tries.last).collect();
        ages.sort_unstable();
        let cutoff = ages[ages.len() / 4];
        entries.retain(|_, tries| tries.last > cutoff);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from<'a>(username: &'a str, address: &str, known: Option<&'a str>) -> SignInAttempt<'a> {
        SignInAttempt {
            username,
            address: Some(address.parse().unwrap()),
            away_from_home: true,
            known_device: known,
        }
    }

    #[test]
    fn a_stranger_cannot_use_up_someone_elses_guesses() {
        let guard = SignInGuard::default();
        let stranger = from("olga", "203.0.113.9", None);
        for _ in 0..FREE_GUESSES {
            guard.begin(&stranger).unwrap();
        }
        assert_eq!(guard.begin(&stranger).unwrap_err().to_string(), "Too many failed sign-in attempts. Try again in a minute.");
        // The same account from another address, and from the member's own device
        // even behind the stranger's address.
        guard.begin(&from("Olga ", "198.51.100.4", None)).unwrap();
        guard.begin(&from("olga", "203.0.113.9", Some("olgas-phone"))).unwrap();
    }

    #[test]
    fn guesses_spread_over_the_internet_never_reach_known_or_home_devices() {
        let guard = SignInGuard::default();
        for host in 0..30 {
            guard.begin(&from("olga", &format!("203.0.113.{host}"), None)).unwrap();
        }
        assert!(guard.begin(&from("olga", "198.51.100.4", None)).is_err());
        guard.begin(&from("olga", "198.51.100.4", Some("olgas-phone"))).unwrap();
        let home = SignInAttempt { away_from_home: false, ..from("olga", "192.168.1.4", None) };
        guard.begin(&home).unwrap();
    }

    #[test]
    fn one_address_cannot_try_every_account() {
        let guard = SignInGuard::default();
        for user in 0..30 {
            guard.begin(&from(&format!("user{user}"), "2001:db8::1", None)).unwrap();
        }
        // Another address in the same /64 is the same place.
        assert!(guard.begin(&from("last", "2001:db8::ffff:1", None)).is_err());
        guard.begin(&from("last", "2001:db8:0:1::1", None)).unwrap();
    }

    #[test]
    fn right_passwords_are_never_counted() {
        let guard = SignInGuard::default();
        let member = from("olga", "203.0.113.9", None);
        for _ in 0..100 {
            guard.begin(&member).unwrap();
            guard.password_was_right(&member);
        }
    }

    #[test]
    fn waits_double_up_to_an_hour() {
        assert_eq!(wait_after(9), None);
        assert_eq!(wait_after(10), Some(MINUTE));
        assert_eq!(wait_after(11), Some(MINUTE * 2));
        assert_eq!(wait_after(500), Some(LONGEST_WAIT));
    }

    #[test]
    fn made_up_usernames_make_room_instead_of_shutting_everyone_out() {
        let tries = GrowingWait::default();
        for name in 0..MAX_TRACKED_KEYS + 5 {
            tries.count(name.to_string(), String::new()).unwrap();
        }
        assert!(tries.entries().len() <= MAX_TRACKED_KEYS);
    }
}
