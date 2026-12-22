use super::{ActorContext, App, LibraryId, SessionId};
use volt_model::library::LibraryRootSummary;
use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const LIFETIME: Duration = Duration::from_secs(12 * 3600);
const MOST_GRANTS: usize = 8192;

/// Lets one signed-in session open the files of one library folder through plain
/// addresses, which audio, picture and page elements need.
#[derive(Debug)]
pub(crate) struct MediaGrant<T> {
    pub session: SessionId,
    pub root: LibraryId,
    pub directory: PathBuf,
    pub index: Arc<T>,
    expires: Instant,
}

impl<T> Clone for MediaGrant<T> {
    fn clone(&self) -> Self {
        Self {
            session: self.session,
            root: self.root,
            directory: self.directory.clone(),
            index: self.index.clone(),
            expires: self.expires,
        }
    }
}

#[derive(Debug)]
pub(crate) struct MediaGrants<T>(Mutex<HashMap<Uuid, MediaGrant<T>>>);

impl<T> Default for MediaGrants<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> MediaGrants<T> {
    pub(crate) fn issue(
        &self,
        session: SessionId,
        root: LibraryId,
        directory: PathBuf,
        index: Arc<T>,
    ) -> Result<Uuid> {
        let mut grants = self.0.lock();
        let now = Instant::now();
        grants.retain(|_, grant| grant.expires > now);
        let expires = now + LIFETIME;
        if let Some((id, grant)) = grants
            .iter_mut()
            .find(|(_, g)| g.root == root && g.session == session && g.directory == directory)
        {
            grant.expires = expires;
            grant.index = index;
            return Ok(*id);
        }
        if grants.len() >= MOST_GRANTS {
            bail!("Too many active media sessions");
        }
        let mut bytes = [0u8; 16];
        aws_lc_rs::rand::fill(&mut bytes).map_err(|_| anyhow!("Cannot issue media grant"))?;
        let id = Uuid::from_bytes(bytes);
        grants.insert(id, MediaGrant { session, root, directory, index, expires });
        Ok(id)
    }

    pub(crate) fn get(&self, ticket: Uuid) -> Result<MediaGrant<T>> {
        self.0
            .lock()
            .get(&ticket)
            .filter(|grant| grant.expires > Instant::now())
            .cloned()
            .ok_or_else(|| anyhow!("Media session expired"))
    }
}

impl App {
    /// Every folder of the libraries of one type that this account may play.
    pub(crate) fn playable_folders(
        &self,
        actor: &ActorContext,
        collection_type: &str,
    ) -> Result<Vec<(LibraryRootSummary, PathBuf)>> {
        if !self.content_filter_for_actor(actor)?.allows(None) {
            return Ok(Vec::new());
        }
        let mut folders = Vec::new();
        for root in self.library_roots(actor)? {
            if !root.enabled
                || root.collection_type.as_deref() != Some(collection_type)
                || self.authz.can_play_library(actor, root.id).is_err()
            {
                continue;
            }
            for folder in self.library_root_paths(actor, root.id)? {
                let directory = fs::canonicalize(&folder)
                    .map_err(|e| anyhow!("Cannot open library folder {folder}: {e}"))?;
                folders.push((root.clone(), directory));
            }
        }
        Ok(folders)
    }

    /// Checks a grant again on every request: the session, the person's access to the
    /// library, their viewing rule and the folder may all have changed since it was issued.
    pub(crate) fn ensure_media_grant<T>(
        &self,
        grant: &MediaGrant<T>,
        collection_type: &str,
        remote: bool,
    ) -> Result<()> {
        let actor = self
            .identity
            .actor_for_active_session(grant.session, remote)?;
        self.authz
            .can_play_library(&actor, grant.root)
            .map_err(|e| anyhow!(e.to_string()))?;
        if !self.content_filter_for_actor(&actor)?.allows(None)
            || !self.library_roots(&actor)?.iter().any(|r| {
                r.id == grant.root
                    && r.enabled
                    && r.collection_type.as_deref() == Some(collection_type)
            })
            || !self
                .library_root_paths(&actor, grant.root)?
                .iter()
                .filter_map(|p| fs::canonicalize(p).ok())
                .any(|p| p == grant.directory)
        {
            bail!("Library unavailable");
        }
        Ok(())
    }
}
