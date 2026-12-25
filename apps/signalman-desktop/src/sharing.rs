use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use conversation_records::{
    ClipId, Conversations, DOMAIN, RadioAccount, VOCABULARY, holds, join, put_account, put_contact,
    put_message, put_radio, put_radio_text, put_status, put_voice, voices,
};
use domain_store::{Attached, DomainUse, Fetches, Kept, OtherDevices, RecordMere, Resident, Side};
use gaz::PersonaScope;
use serde_json::Value;
use signalman::message::MessageDirection;
use station_custody::SIGNALMAN_APP;

use crate::messages::{Ask, MessageStore, TOGETHER, Unshared, persona_of};
use crate::network::LayoutWake;
use crate::radios::Claims;
use crate::state::DesktopState;
use crate::station::{self, StationSettings};
use crate::{conversations_directory, default_message_store_path};

const LOOK_EVERY: Duration = Duration::from_secs(3);

/// Carries messages and contacts between this device and the person's shared
/// conversations, away from the window.
pub struct Sharing {
    asks: Sender<Ask>,
    opening: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

pub fn used(settings: Option<&StationSettings>) -> DomainUse<Conversations> {
    DomainUse {
        app: SIGNALMAN_APP,
        declaration: station::declaration(settings),
        domain: DOMAIN,
        title: "Conversations",
        vocabulary: VOCABULARY,
        rules: Conversations,
    }
}

pub fn attach(settings: Option<&StationSettings>) -> Result<(Attached, String), String> {
    let mere = Attached::join(&used(settings), &Resident::configured(), None)?;
    let persona = mere.persona().to_owned();
    Ok((mere, persona))
}

/// Opens this device's messages and, when `shared`, joins them to the
/// person's other devices in the background.
pub fn begin(
    state: &mut DesktopState,
    settings: Option<StationSettings>,
    shared: bool,
    wake: LayoutWake,
) -> Option<Sharing> {
    let store = match MessageStore::open(default_message_store_path(), "signalman-local") {
        Ok(store) => store,
        Err(error) => {
            state.message_notice = Some(format!(
                "Durable message history could not be opened: {error}"
            ));
            return None;
        }
    };
    state.replace_message_store(store.clone());
    if !shared {
        return None;
    }
    let authority = station::declaring(settings.as_ref());
    let claims: Claims = Box::new(move |radio| {
        let claimed = authority.claim_radio(radio).map_err(told)?;
        RadioAccount::new(*radio, claimed)
    });
    let open = move || attach(settings.as_ref());
    match Sharing::start(store, conversations_directory(), wake, claims, open) {
        Ok(sharing) => Some(sharing),
        Err(error) => {
            state.message_notice = Some(format!("Messages stay on this device: {error}"));
            None
        }
    }
}

impl Sharing {
    pub fn start<M: RecordMere + 'static>(
        store: MessageStore,
        root: PathBuf,
        wake: LayoutWake,
        mut claims: Claims,
        mut open: impl FnMut() -> Result<(M, String), String> + Send + 'static,
    ) -> Result<Self, String> {
        let (asks, asked) = channel();
        store.follow(asks.clone());
        let opening = Arc::new(AtomicBool::new(true));
        let busy = opening.clone();
        let thread = std::thread::Builder::new()
            .name("signalman-conversations".into())
            .spawn(move || {
                let mut shared = None;
                let mut ask = Ask::Reopen;
                loop {
                    if matches!(ask, Ask::Stop) {
                        break;
                    }
                    if shared.is_none() && matches!(ask, Ask::Reopen) {
                        busy.store(true, Ordering::Release);
                        let opened = open()
                            .and_then(|(mere, persona)| Shared::open(mere, persona, &root, &store));
                        busy.store(false, Ordering::Release);
                        store.stand(|standing| standing.closed = opened.as_ref().err().cloned());
                        shared = opened.ok();
                        if shared.is_none() {
                            store.radios.show(None);
                        }
                        wake();
                    }
                    if let Some(shared) = &mut shared {
                        let side = match ask {
                            Ask::Choose(side) => Some(side),
                            _ => None,
                        };
                        let settled = shared.settle(&store, side);
                        if shared.settle_radios(&store, &mut claims) || settled {
                            wake();
                        }
                    }
                    let more = shared.as_ref().is_some_and(|shared| shared.more);
                    let wait = if more { Duration::ZERO } else { LOOK_EVERY };
                    ask = match asked.recv_timeout(wait) {
                        Ok(ask) => ask,
                        Err(RecvTimeoutError::Timeout) => Ask::Look,
                        Err(RecvTimeoutError::Disconnected) => Ask::Stop,
                    };
                    while let (Ask::Look, Ok(next)) = (&ask, asked.try_recv()) {
                        ask = next;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            asks,
            opening,
            thread: Some(thread),
        })
    }
}

impl Drop for Sharing {
    fn drop(&mut self) {
        let _ = self.asks.send(Ask::Stop);
        let waits_for_a_person = self.opening.load(Ordering::Acquire);
        if let Some(thread) = self.thread.take().filter(|_| !waits_for_a_person) {
            let _ = thread.join();
        }
    }
}

struct Shared<M> {
    kept: Kept<M, Conversations>,
    persona: String,
    clips: PathBuf,
    missing: BTreeMap<ClipId, Value>,
    fetches: Fetches,
    mark: Vec<u8>,
    more: bool,
}

impl<M: RecordMere> Shared<M> {
    fn open(mere: M, persona: String, root: &Path, store: &MessageStore) -> Result<Self, String> {
        let mark = store.mark(&persona).map_err(told)?;
        let kept = Kept::open(mere, Conversations, mark.as_deref().map(str::as_bytes))?;
        let mut shared = Self {
            kept,
            clips: root.join("personas").join(&persona).join("clips"),
            persona,
            missing: BTreeMap::new(),
            fetches: Fetches::default(),
            mark: Vec::new(),
            more: false,
        };
        shared.show(store)?;
        Ok(shared)
    }

    fn settle(&mut self, store: &MessageStore, side: Option<Side>) -> bool {
        let done = self.exchange(store, side);
        let difference = self.kept.difference();
        let shown = *done.as_ref().unwrap_or(&false);
        let told = store.stand(|standing| {
            standing.trouble = done.err();
            standing.difference = difference;
        });
        shown || told
    }

    /// Radios have their own answer, so that one Djinn refuses holds up
    /// nothing else.
    fn settle_radios(&mut self, store: &MessageStore, claims: &mut Claims) -> bool {
        let radios = &store.radios;
        let mut trouble = None;
        let mut confirmed = Vec::new();
        for radio in radios.asked() {
            let account = claims(&radio).and_then(|account| {
                let same = persona_of(account.owner()) == self.persona;
                same.then_some(account)
                    .ok_or_else(|| "Djinn answered for another person".into())
            });
            radios.answered(&radio);
            match account {
                Ok(account) => confirmed.push(account),
                Err(error) => trouble = Some(format!("The radio was not confirmed: {error}")),
            }
        }
        if confirmed.is_empty() && trouble.is_some() {
            return radios.stand(trouble);
        }
        let texts = radios.unshared(TOGETHER);
        if confirmed.is_empty() && texts.is_empty() {
            return false;
        }
        self.more |= texts.len() == TOGETHER || !confirmed.is_empty();
        let saved = self.kept.save(|records| {
            for account in &confirmed {
                put_radio(records, account)?;
            }
            for (radio, _, text) in &texts {
                put_radio_text(records, radio, text)?;
            }
            Ok(())
        });
        let shown = saved.and_then(|()| self.show(store));
        if let Err(error) = shown {
            self.more = false;
            return radios.stand(Some(format!("Radio messages stay on this device: {error}")));
        }
        radios.stand(trouble);
        true
    }

    fn exchange(&mut self, store: &MessageStore, side: Option<Side>) -> Result<bool, String> {
        self.send(store)?;
        let mut arrived = false;
        let mut seen = || {
            arrived = true;
            Ok(())
        };
        match side {
            Some(side) => self.kept.choose(side, &mut seen)?,
            None if self.kept.waiting()? => self.kept.admit(&mut seen)?,
            None => {}
        }
        let clips = &self.clips;
        let missing = self.missing.iter();
        let missing = missing.map(|(clip, reference)| (clip.to_string(), reference.clone()));
        let missing: Vec<_> = missing.collect();
        let fetched = self
            .fetches
            .fetch(self.kept.mere(), missing, |clip, bytes| {
                keep_clip(clips, clip.parse()?, &bytes)
            })?;
        if arrived || fetched {
            self.show(store)?;
        }
        let mark = self.kept.mark();
        if mark != self.mark {
            let text = String::from_utf8_lossy(&mark).into_owned();
            store.keep_mark(&self.persona, &text).map_err(told)?;
            self.mark = mark;
        }
        Ok(arrived || fetched)
    }

    fn send(&mut self, store: &MessageStore) -> Result<(), String> {
        self.more = false;
        let unshared = store.unshared();
        if unshared.is_empty() {
            return Ok(());
        }
        let clips = self.store_clips(&unshared)?;
        self.kept.save(|records| {
            for account in unshared.accounts.values() {
                put_account(records, account)?;
            }
            for (account, record) in &unshared.messages {
                let id = record.message.id();
                if !holds(records, *account, id) {
                    put_message(records, record)?;
                    let clip = record.message.voice().map(|voice| voice.clip.encoded());
                    if let Some(reference) = clip.and_then(|clip| clips.get(&ClipId::of(clip))) {
                        put_voice(records, *account, id, reference.clone());
                    }
                } else if record.direction == MessageDirection::Outgoing {
                    put_status(
                        records,
                        *account,
                        id,
                        &record.status,
                        record.observed_unix_ms,
                    )?;
                }
            }
            for (contact, edited) in &unshared.contacts {
                put_contact(records, contact, *edited)?;
            }
            Ok(())
        })?;
        store.shared(&unshared).map_err(told)?;
        self.more = unshared.more;
        Ok(())
    }

    fn store_clips(&self, unshared: &Unshared) -> Result<BTreeMap<ClipId, Value>, String> {
        let mut messages = unshared.messages.iter();
        if !messages.any(|(_, record)| record.message.voice().is_some()) {
            return Ok(BTreeMap::new());
        }
        let shown = voices(&self.kept.shown())?;
        let mut stored = BTreeMap::new();
        for (_, record) in &unshared.messages {
            let clip = record.message.voice().map(|voice| &voice.clip);
            let Some(clip) = clip.filter(|clip| clip.is_here()) else {
                continue;
            };
            let id = ClipId::of(clip.encoded());
            keep_clip(&self.clips, id, clip.encoded())?;
            if stored.contains_key(&id) {
                continue;
            }
            let reference = match shown.get(&id) {
                Some(reference) => reference.clone(),
                None => self.kept.mere().store(clip.encoded().to_vec())?,
            };
            stored.insert(id, reference);
        }
        Ok(stored)
    }

    fn show(&mut self, store: &MessageStore) -> Result<(), String> {
        let records = self.kept.shown();
        let scope = PersonaScope::new(&self.persona);
        let shared = join(&records, scope, |clip| read_clip(&self.clips, clip))?;
        self.missing = voices(&records)?
            .into_iter()
            .filter(|(clip, _)| !self.clips.join(clip.to_string()).is_file())
            .collect();
        store.show(&self.persona, shared);
        Ok(())
    }
}

fn read_clip(clips: &Path, clip: &ClipId) -> Option<Vec<u8>> {
    let path = clips.join(clip.to_string());
    let bytes = std::fs::read(&path).ok()?;
    if ClipId::of(&bytes) == *clip {
        return Some(bytes);
    }
    let _ = std::fs::remove_file(path);
    None
}

fn keep_clip(clips: &Path, clip: ClipId, bytes: &[u8]) -> Result<(), String> {
    if ClipId::of(bytes) != clip {
        return Err(format!("the bytes that arrived are not voice clip {clip}"));
    }
    let path = clips.join(clip.to_string());
    if path.is_file() {
        return Ok(());
    }
    std::fs::create_dir_all(clips).map_err(told)?;
    let mut pending = tempfile::NamedTempFile::new_in(clips).map_err(told)?;
    pending.write_all(bytes).map_err(told)?;
    pending.as_file().sync_all().map_err(told)?;
    pending.persist(path).map_err(told)?;
    Ok(())
}

fn told(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests;
