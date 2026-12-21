//! Who a player name belongs to, for commands about players who are not
//! online.
//!
//! Why: in online mode a ban, a whitelist entry and an operator entry need
//! the account's UUID, which only Mojang knows when the player is away. The
//! answer can take seconds, so it is asked for on a thread of its own and the
//! game loop keeps ticking.
//! Done: remembering the players seen or looked up since the server started,
//! and a bounded queue of lookups whose answers come back as events.
//! TODO: keep the names over a restart in `usercache.json`, as the official
//! server does.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread;

use super::connection::Event;
use super::game::Sender;
use crate::net::identity::is_valid_name;
use crate::net::session_server::{SessionVerifier, VerifyError};

/// Players remembered at once; the oldest goes when a new one comes.
const MAX_REMEMBERED: usize = 1_000;
/// Lookups that may wait. Only operators can start one.
const MAX_WAITING: usize = 16;

/// An account: its UUID and its name as Mojang spells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub uuid: [u8; 16],
    pub name: String,
}

/// A command line that waits for the account behind `name`.
#[derive(Debug)]
pub struct Request {
    pub sender: Sender,
    pub line: String,
    pub name: String,
}

/// The answer to a [`Request`]; `None` when no such account exists.
#[derive(Debug)]
pub struct Answer {
    pub request: Request,
    pub account: Result<Option<Account>, VerifyError>,
}

/// Remembered accounts and the way to look up others.
pub struct Profiles {
    /// By lower-case name, since Minecraft names ignore case.
    known: HashMap<String, Account>,
    /// The keys of `known`, oldest first.
    order: VecDeque<String>,
    requests: SyncSender<Request>,
}

impl Profiles {
    /// Starts the lookup thread, which ends when this value is dropped.
    pub fn spawn(
        service: Arc<dyn SessionVerifier>,
        events: SyncSender<Event>,
    ) -> std::io::Result<Self> {
        let (requests, waiting) = sync_channel(MAX_WAITING);
        thread::Builder::new()
            .name("profile-lookup".to_owned())
            .spawn(move || answer_requests(&*service, &waiting, &events))?;
        Ok(Self::with_requests(requests))
    }

    fn with_requests(requests: SyncSender<Request>) -> Self {
        Self {
            known: HashMap::new(),
            order: VecDeque::new(),
            requests,
        }
    }

    /// For tests in which no name is looked up.
    #[cfg(test)]
    pub fn unanswered() -> Self {
        Self::with_requests(sync_channel(1).0)
    }

    /// The remembered account called `name`.
    pub fn get(&self, name: &str) -> Option<&Account> {
        self.known.get(&name.to_ascii_lowercase())
    }

    pub fn remember(&mut self, account: Account) {
        let key = account.name.to_ascii_lowercase();
        if self.known.insert(key.clone(), account).is_some() {
            return;
        }
        self.order.push_back(key);
        if self.order.len() > MAX_REMEMBERED
            && let Some(oldest) = self.order.pop_front()
        {
            self.known.remove(&oldest);
        }
    }

    /// Asks for an account; the answer arrives as
    /// [`Event::ProfileLookedUp`]. `false` when too many already wait.
    pub fn look_up(&self, request: Request) -> bool {
        match self.requests.try_send(request) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        }
    }
}

fn answer_requests(
    service: &dyn SessionVerifier,
    waiting: &Receiver<Request>,
    events: &SyncSender<Event>,
) {
    for request in waiting {
        // The name becomes part of a URL, so nothing else may get there.
        let account = if is_valid_name(&request.name) {
            service.account_named(&request.name)
        } else {
            Ok(None)
        };
        let account = account.map(|found| {
            found.map(|profile| Account {
                uuid: profile.uuid,
                name: profile.name,
            })
        });
        let answer = Box::new(Answer { request, account });
        if events.send(Event::ProfileLookedUp(answer)).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(name: &str) -> Account {
        Account {
            uuid: crate::net::identity::offline_uuid(name),
            name: name.to_owned(),
        }
    }

    #[test]
    fn names_ignore_case_and_the_oldest_is_forgotten_first() {
        let mut profiles = Profiles::unanswered();
        profiles.remember(account("First"));
        assert_eq!(profiles.get("fIRST"), Some(&account("First")));
        for number in 0..MAX_REMEMBERED {
            profiles.remember(account(&format!("p{number}")));
        }
        assert_eq!(profiles.get("First"), None);
        assert!(profiles.get("p0").is_some());
        assert_eq!(profiles.known.len(), MAX_REMEMBERED);
        assert_eq!(profiles.order.len(), MAX_REMEMBERED);
    }

    #[test]
    fn a_full_queue_refuses_instead_of_waiting() {
        let (requests, _waiting) = sync_channel(1);
        let profiles = Profiles::with_requests(requests);
        let request = || Request {
            sender: Sender::Console,
            line: "ban Away".to_owned(),
            name: "Away".to_owned(),
        };
        assert!(profiles.look_up(request()));
        assert!(!profiles.look_up(request()));
    }
}
