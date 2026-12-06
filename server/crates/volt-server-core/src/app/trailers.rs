use super::*;
use crate::trailers::{TrailerCache, TrailerIdentity, TrailerStatus};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
#[derive(Clone)]
struct Ticket {
    root: PathBuf,
    session: SessionId,
    item_ref: String,
    directory: PathBuf,
    expires: Instant,
}
static TICKETS: OnceLock<Mutex<HashMap<String, Ticket>>> = OnceLock::new();
impl App {
    fn trailer_identity(&self, actor: &ActorContext, item_ref: &str) -> Result<TrailerIdentity> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        self.ensure_item_age(actor, item_ref)?;
        let item = PersonalizedItemRef::parse(item_ref)
            .ok_or_else(|| anyhow!("Invalid title reference"))?;
        let repo = self.library.repository();
        let (kind, id, title, poster, root) = match item.kind {
            PersonalizedItemKind::Movie => {
                let m = repo
                    .get_movie(item.item_id.parse()?)?
                    .ok_or_else(|| anyhow!("Title not found"))?;
                (
                    LibraryItemKind::Movie,
                    m.id.to_string(),
                    m.title,
                    m.poster_url,
                    m.library_root_id,
                )
            }
            PersonalizedItemKind::Series => {
                let m = repo
                    .get_series(item.item_id.parse()?)?
                    .ok_or_else(|| anyhow!("Title not found"))?;
                (
                    LibraryItemKind::Series,
                    m.id.to_string(),
                    m.title,
                    m.poster_url,
                    m.library_root_id,
                )
            }
            PersonalizedItemKind::Episode => bail!("Open the series to watch its trailer"),
        };
        self.authz
            .can_play_library(actor, root)
            .map_err(|e| anyhow!(e.to_string()))?;
        if !self.library_roots(actor)?.iter().any(|r| r.id == root) {
            bail!("Title unavailable")
        }
        crate::trailers::cached_identity(&self.config, repo, kind, &id, title, poster.as_deref())
    }
    pub fn prepare_trailer(&self, actor: &ActorContext, item_ref: &str) -> Result<TrailerStatus> {
        let identity = self.trailer_identity(actor, item_ref)?;
        let cache = TrailerCache::new(&self.config);
        let directory = cache.key(&identity);
        let mut status = cache.request(identity);
        if status.state == "READY" {
            let session = actor
                .session_id()
                .ok_or_else(|| anyhow!("Sign in to watch trailers"))?;
            let mut tickets = TICKETS.get_or_init(Default::default).lock().unwrap();
            tickets.retain(|_, t| t.expires > Instant::now());
            if let Some((ticket, _)) = tickets.iter().find(|(_, t)| {
                t.root == self.config.database_path
                    && t.session == session
                    && t.item_ref == item_ref
                    && t.directory == directory
                    && t.expires > Instant::now() + Duration::from_secs(60)
            }) {
                status.stream_url = Some(format!("/media/trailers/{ticket}/trailer.mp4"));
                return Ok(status);
            }
            if tickets.len() >= 4096 {
                bail!("Too many active trailers. Try again shortly.")
            }
            // A cryptographically random grant; no account access token is put in a URL.
            let mut random = [0u8; 32];
            aws_lc_rs::rand::fill(&mut random)
                .map_err(|_| anyhow!("Unable to create trailer grant"))?;
            let ticket = random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            tickets.insert(
                ticket.clone(),
                Ticket {
                    root: self.config.database_path.clone(),
                    session,
                    item_ref: item_ref.into(),
                    directory,
                    expires: Instant::now() + Duration::from_secs(20 * 60),
                },
            );
            status.stream_url = Some(format!("/media/trailers/{ticket}/trailer.mp4"));
        }
        Ok(status)
    }
    pub fn trailer_file(&self, ticket: &str, request_is_remote: bool) -> Result<PathBuf> {
        if ticket.len() != 64 || !ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("Trailer expired")
        }
        let tickets = TICKETS.get_or_init(Default::default).lock().unwrap();
        let ticket = tickets
            .get(ticket)
            .filter(|t| t.root == self.config.database_path && t.expires > Instant::now())
            .cloned()
            .ok_or_else(|| anyhow!("Trailer expired"))?;
        drop(tickets);
        let actor = self
            .identity
            .actor_for_active_session(ticket.session, request_is_remote)?;
        let identity = self.trailer_identity(&actor, &ticket.item_ref)?;
        if TrailerCache::new(&self.config).key(&identity) != ticket.directory {
            bail!("Title metadata changed. Reopen the trailer.")
        }
        if TrailerCache::ready(&ticket.directory).is_none() {
            bail!("Trailer unavailable")
        }
        Ok(ticket.directory.join("trailer.mp4"))
    }
}
