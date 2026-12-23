//! Fetches the public keys the account service signs players' chat keys with.
//!
//! Why: without them no chat signature can be checked, and the service must be
//! able to change them while the server runs. It is asked on a thread of its
//! own, since an answer can take seconds.
//! Done: the keys at the start, again after a failure and once a day.
//!
//! Without the keys nobody's chat is signed, as on the official server
//! (`docs/provenance/chat.md`). How often that one asks is not known.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::Duration;

use super::connection::Event;
use super::log;
use crate::net::session_server::SessionVerifier;

const REFRESH: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);
/// Longest wait for the first answer before players may join. Whoever joins
/// before the keys are there cannot sign until they join again.
const FIRST_ANSWER: Duration = Duration::from_secs(3);

/// Keeps the thread going; dropping it ends the thread.
pub struct KeyFetcher {
    _running: SyncSender<()>,
}

impl KeyFetcher {
    /// Starts asking `service` and waits a moment for the first answer. Each
    /// answer arrives as [`Event::ChatKeys`].
    pub fn spawn(
        service: Arc<dyn SessionVerifier>,
        events: SyncSender<Event>,
    ) -> std::io::Result<Self> {
        let (running, stopped) = sync_channel(0);
        let (answered, first) = sync_channel(1);
        thread::Builder::new()
            .name("chat-keys".to_owned())
            .spawn(move || fetch(&*service, &events, &stopped, &answered))?;
        let _ = first.recv_timeout(FIRST_ANSWER);
        Ok(Self { _running: running })
    }
}

fn fetch(
    service: &dyn SessionVerifier,
    events: &SyncSender<Event>,
    stopped: &Receiver<()>,
    answered: &SyncSender<()>,
) {
    // Said once, not at every try of a server without internet.
    let mut said = false;
    loop {
        let pause = match service.chat_keys() {
            Ok(keys) => {
                if events.send(Event::ChatKeys(Box::new(keys))).is_err() {
                    return;
                }
                said = false;
                REFRESH
            }
            Err(error) => {
                if !said {
                    log::event(
                        "chat_keys_unavailable",
                        &[
                            ("error", &error),
                            (
                                "effect",
                                &"chat is checked with the keys known so far, or not signed",
                            ),
                        ],
                    );
                    said = true;
                }
                RETRY
            }
        };
        // Only the start waits for this, and only once.
        let _ = answered.try_send(());
        if stopped.recv_timeout(pause) != Err(RecvTimeoutError::Timeout) {
            return;
        }
    }
}
