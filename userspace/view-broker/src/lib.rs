//! `view-broker` — the part of the view broker that can be wrong about who may do what.
//!
//! The broker runs a program in a **view**: its caller's namespace plus a profile's grants, when
//! `/system/views.toml` says the caller may. This library is everything it decides with, kept
//! apart from the syscall plumbing so it can be tested on the host: the policy, the pacing of
//! wrong passwords, the sessions, the account guards, the wait-set slots, and the suffix of a
//! forwarded resolve, which is where a client's identity comes from.
//!
//! The spec for the file is `docs/spec/views-toml-schema.md`; the protocol is
//! `docs/spec/rsproto-views-ops.md` and `librsproto::views`.

#![cfg_attr(not(test), no_std)]

extern crate alloc;
pub mod clock;
pub mod spawning;
pub mod policy;

pub mod pacing {
    //! The delay after a wrong password.
    //!
    //! **Held per session, not per request.** Any program in a session can open a request and
    //! offer a password, so a delay per request would let one open several and guess on each in
    //! parallel. A failure therefore holds the session's *next* check, on whichever request it
    //! arrives. The cap — three failures — is per request, as a login's is: a cap per session
    //! would let one program's wrong guesses lock its person out of `with` until they logged out.
    //!
    //! **A deadline, never a sleep**: the broker is one thread serving every session, so a check
    //! waits in [`Held`] until its session's [`Pacing::check_at`].

    use crate::sessions::Sessions;
    use alloc::vec::Vec;

    /// How long after a wrong password the session's next check waits: two seconds, the login
    /// prompt's pause.
    pub const FAIL_DELAY_NS: u64 = 2_000_000_000;

    /// Wrong passwords a single request may offer before it is refused.
    pub const MAX_FAILURES: u8 = 3;

    /// One session's pacing.
    #[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
    pub struct Pacing {
        /// Monotonic nanoseconds before which no check is made for this session.
        not_before: u64,
    }

    impl Pacing {
        /// When a check asked for at `now` may run: `now`, unless a failure is still cooling.
        pub fn check_at(&self, now: u64) -> u64 {
            now.max(self.not_before)
        }

        /// A check failed at `now`: hold the session's next one.
        pub fn failed(&mut self, now: u64) {
            self.not_before = now.saturating_add(FAIL_DELAY_NS);
        }
    }

    /// Passwords waiting to be checked, across every session, oldest first — each named by a
    /// key the broker chooses (its client's channel) and the session it arrived in.
    ///
    /// **A held check has no deadline of its own.** When one may run is asked of its session
    /// each time, so a failure holds every check still waiting in that session, including those
    /// that arrived before it. A deadline fixed on arrival would let a program queue a password
    /// on each of several requests during one delay and have them all checked when it ended.
    #[derive(Debug, Default)]
    pub struct Held {
        waiting: Vec<(u64, u64)>,
    }

    impl Held {
        /// Hold a check for `key`, in `session`, behind every one already held.
        pub fn hold(&mut self, key: u64, session: u64) {
            self.waiting.push((key, session));
        }

        /// Drop `key`'s check, if one is held: its request ended some other way.
        pub fn forget(&mut self, key: u64) {
            self.waiting.retain(|&(k, _)| k != key);
        }

        /// The oldest held check its session lets run at `now`, taken out. A check whose session
        /// has closed is dropped on the way. **Take one, make the check, and ask again** — the
        /// check's failure is what holds the next.
        pub fn take_ready(&mut self, sessions: &Sessions, now: u64) -> Option<u64> {
            let mut i = 0;
            while i < self.waiting.len() {
                let (key, session) = self.waiting[i];
                match sessions.get(session) {
                    None => {
                        self.waiting.remove(i);
                    }
                    Some(s) if s.pacing.check_at(now) <= now => {
                        self.waiting.remove(i);
                        return Some(key);
                    }
                    Some(_) => i += 1,
                }
            }
            None
        }

        /// The soonest a held check may run, if any is held: when to wake.
        pub fn next_due(&self, sessions: &Sessions, now: u64) -> Option<u64> {
            self.waiting.iter().filter_map(|&(_, session)| sessions.get(session)).map(|s| s.pacing.check_at(now)).min()
        }
    }
}

pub mod grace {
    //! **Passwords remembered per terminal.**
    //!
    //! A session remembers a password that succeeded **for the terminal it was typed at and the
    //! view it was typed for**, for [`WINDOW_NS`]: a later request matching both skips the prompt.
    //! The terminal is a `tty-server` backend id the broker redeemed from a token — never one the
    //! caller named — so a window opened in one terminal is not one any other terminal, or an
    //! application holding none, can use.

    use alloc::string::String;
    use alloc::vec::Vec;

    /// How long a password is remembered: five minutes, `sudo`'s, fixed (the maintainer's call).
    pub const WINDOW_NS: u64 = 5 * 60 * 1_000_000_000;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Window {
        backend: u32,
        view: String,
        until: u64,
    }

    /// One session's remembered passwords.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct Windows {
        open: Vec<Window>,
    }

    impl Windows {
        /// Remember a password that succeeded at `now`, at terminal `backend`, for `view`. A window
        /// already open there for that view starts again; expired ones go.
        pub fn remember(&mut self, backend: u32, view: &str, now: u64) {
            self.open.retain(|w| w.until > now && !(w.backend == backend && w.view == view));
            self.open.push(Window { backend, view: String::from(view), until: now.saturating_add(WINDOW_NS) });
        }

        /// Whether a request at `now`, from terminal `backend`, for `view`, skips the prompt.
        pub fn covers(&self, backend: u32, view: &str, now: u64) -> bool {
            self.open.iter().any(|w| w.backend == backend && w.view == view && w.until > now)
        }

        /// Forget every window — `with --forget`, a refused password.
        pub fn forget(&mut self) {
            self.open.clear();
        }

        /// Windows held, expired ones included until the next `remember`.
        pub fn len(&self) -> usize {
            self.open.len()
        }

        /// Whether none are held.
        pub fn is_empty(&self) -> bool {
            self.open.is_empty()
        }
    }
}

pub mod sessions {
    //! Which sessions are open, and for whom.
    //!
    //! **Ids increase and are never reused within a boot.** A program that ignores its session's
    //! end keeps a namespace with that session's `/dev/views` base in it; were the id handed out
    //! again, its requests would arrive with the next login's identity.

    use crate::grace::Windows;
    use crate::pacing::Pacing;
    use alloc::string::String;
    use alloc::vec::Vec;

    /// One open session.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Session {
        pub id: u64,
        pub principal: String,
        pub pacing: Pacing,
        /// Its remembered passwords, which end with it.
        pub grace: Windows,
    }

    /// Every open session.
    #[derive(Debug)]
    pub struct Sessions {
        next: u64,
        open: Vec<Session>,
    }

    impl Default for Sessions {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Sessions {
        /// None open; the first id is 1, so a zero id never names one.
        pub fn new() -> Sessions {
            Sessions { next: 1, open: Vec::new() }
        }

        /// Open a session for `principal`, and return its id.
        pub fn open(&mut self, principal: &str) -> u64 {
            let id = self.next;
            self.next += 1;
            let principal = String::from(principal);
            self.open.push(Session { id, principal, pacing: Pacing::default(), grace: Windows::default() });
            id
        }

        /// Close session `id`, returning it if it was open.
        pub fn close(&mut self, id: u64) -> Option<Session> {
            let i = self.open.iter().position(|s| s.id == id)?;
            Some(self.open.remove(i))
        }

        /// Session `id`, if it is open.
        pub fn get(&self, id: u64) -> Option<&Session> {
            self.open.iter().find(|s| s.id == id)
        }

        /// Session `id`, mutably, if it is open.
        pub fn get_mut(&mut self, id: u64) -> Option<&mut Session> {
            self.open.iter_mut().find(|s| s.id == id)
        }

        /// How many sessions are open for `principal`.
        pub fn count_for(&self, principal: &str) -> usize {
            self.open.iter().filter(|s| s.principal == principal).count()
        }
    }
}

pub mod accounts {
    //! **Accounts, as the broker fronts them.** `auth-service` holds them and is their only
    //! writer; the broker checks what only it knows — the policy, and who is logged in — before
    //! it asks.

    use crate::policy::Policy;
    use crate::sessions::Sessions;
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;

    /// One account as `Accounts` shows it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Shown<'a> {
        pub name: &'a str,
        pub home: &'a str,
        /// Sessions open for it.
        pub sessions: usize,
        /// Whether it could administer under the policy as it stands.
        pub administers: bool,
    }

    /// Every account of `accounts` — `(name, home)`, in the service's order — with its open
    /// sessions and whether it could administer under `policy`. **Nobody administers when the
    /// policy does not read** (`None`): nothing can be said of it, and saying "no" is the answer
    /// that does not mislead.
    pub fn shown<'a>(accounts: &'a [(String, String)], sessions: &Sessions, policy: Option<&Policy>) -> Vec<Shown<'a>> {
        let names: Vec<&str> = accounts.iter().map(|(n, _)| n.as_str()).collect();
        let administrators = policy.map(|p| p.administrators(&names)).unwrap_or_default();
        accounts
            .iter()
            .map(|(name, home)| Shown {
                name,
                home,
                sessions: sessions.count_for(name),
                administers: administrators.contains(&name.as_str()),
            })
            .collect()
    }

    /// **What a write that did not say it succeeded came to.** An answer that never came is not a
    /// refusal: `auth-service` has the request, serves one at a time, and may carry it out after
    /// the broker stopped waiting. So an add or a removal whose answer was anything but success is
    /// settled by **the account list, asked again**: `listed`, or `None` if that went unanswered
    /// too.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub enum Settled {
        /// The list shows it done — `name` there after an add, gone after a removal.
        Done,
        /// The list shows it not done.
        NotDone,
        /// Nobody can say.
        Unknown,
    }

    /// Settle a write to `name`: an add when `added`, a removal otherwise.
    pub fn settled(listed: Option<&[(String, String)]>, name: &str, added: bool) -> Settled {
        match listed {
            None => Settled::Unknown,
            Some(l) if l.iter().any(|(n, _)| n == name) == added => Settled::Done,
            Some(_) => Settled::NotDone,
        }
    }

    /// **Why removing `name` is refused**, if it is. The guards, in the order a person should
    /// hear them:
    /// - no account of `accounts` has that name;
    /// - **it is logged in**: removal waits until every session of the account has ended, rather
    ///   than the broker ending them;
    /// - the policy does not read (`Err`, with its reason), so whether an administrator would
    ///   remain cannot be said — refused rather than guessed;
    /// - **no account left could administer** ([`Policy::administrators`]).
    pub fn refuse_removal(
        name: &str,
        accounts: &[&str],
        sessions: &Sessions,
        policy: Result<&Policy, &str>,
    ) -> Option<String> {
        if !accounts.contains(&name) {
            return Some(format!("no account is named {name}"));
        }
        let open = sessions.count_for(name);
        if open > 0 {
            let plural = if open == 1 { "" } else { "s" };
            return Some(format!(
                "{name} is logged in, in {open} session{plural}; an account can be removed once it has logged out"
            ));
        }
        let policy = match policy {
            Ok(p) => p,
            Err(why) => return Some(format!("{why}, so whether anyone could still administer cannot be said")),
        };
        let remaining: Vec<&str> = accounts.iter().copied().filter(|a| *a != name).collect();
        if policy.administrators(&remaining).is_empty() {
            return Some(format!(
                "removing {name} would leave no account that could use `views` for every program, so nothing \
                 could change the policy again — only the live image could"
            ));
        }
        None
    }
}

pub mod slots {
    //! Room in the broker's one wait set, which holds at most `MAX_WAIT_HANDLES` handles.
    //!
    //! **A client is two slots from the moment it is let in**: its channel, and the life channel
    //! of the program it may start. Counting only what is open would admit a channel into the
    //! last slot and leave its program's life channel nowhere to go — and a life channel the
    //! broker does not wait on is an exit it never sees, whose code is then paired with some other
    //! program's.

    /// The forwarding endpoint, the notification channel and the control channel.
    pub const FIXED: usize = 3;

    /// What the wait set holds, by how many slots each may come to need.
    #[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
    pub struct Load {
        /// Supervisors' channels: one slot each.
        pub supervisors: usize,
        /// Clients that may yet start a program, or are running one: two slots each.
        pub clients: usize,
        /// Handles that stay one slot: a client whose request is over, or a running program
        /// whose client has gone.
        pub singles: usize,
    }

    impl Load {
        /// The most slots this load can come to need.
        pub fn worst(&self) -> usize {
            FIXED + self.supervisors + 2 * self.clients + self.singles
        }

        /// Whether another supervisor's channel fits in `max`.
        pub fn admits_supervisor(&self, max: usize) -> bool {
            self.worst() < max
        }

        /// Whether another client fits in `max` — with room for the program it may start.
        pub fn admits_client(&self, max: usize) -> bool {
            self.worst() + 2 <= max
        }
    }
}

pub mod exits {
    //! Which program exited, and with what code: a life channel closing, paired with a
    //! `ChildExited`.
    //!
    //! **Either can come first.** `sys_process_exit` closes the program's handle table, its life
    //! channel's end included, before it queues `ChildExited`. A closed channel stays ready, so
    //! the broker must also stop waiting on it ([`Exits::is_closed`]); otherwise every wake until
    //! the code arrives reports it again.
    //!
    //! A life is therefore queued once: a copy left by a second report would take the next
    //! program's code, match no program, and lose it, and that program's life would never pair.
    //!
    //! Codes are still paired first with first. **Two exits in one wake can swap codes**, which is
    //! the residual of `TODO(child-exit-attribution)`.

    use alloc::collections::VecDeque;

    /// Closed life channels waiting for a code, and codes waiting for a closed life channel.
    #[derive(Debug, Default)]
    pub struct Exits {
        closed: VecDeque<u64>,
        codes: VecDeque<(i32, bool)>,
    }

    impl Exits {
        /// Life channel `life` closed. **Queued once**, however many times it is reported.
        pub fn closed(&mut self, life: u64) {
            if !self.closed.contains(&life) {
                self.closed.push_back(life);
            }
        }

        /// Whether `life` has closed and waits for its code. The broker does not wait on it again.
        pub fn is_closed(&self, life: u64) -> bool {
            self.closed.contains(&life)
        }

        /// A `ChildExited`: its code, and whether the program crashed.
        pub fn code(&mut self, code: i32, crashed: bool) {
            self.codes.push_back((code, crashed));
        }

        /// The next closed life that is still `running`, with its code, taken out. **A closed life
        /// that is no longer running is dropped without taking a code**, which then goes to the
        /// next life. `None` if no pair is ready yet.
        pub fn next(&mut self, running: impl Fn(u64) -> bool) -> Option<(u64, i32, bool)> {
            while let Some(&life) = self.closed.front() {
                if !running(life) {
                    self.closed.pop_front();
                    continue;
                }
                let (code, crashed) = self.codes.pop_front()?;
                self.closed.pop_front();
                return Some((life, code, crashed));
            }
            None
        }
    }
}

pub mod suffix {
    //! What a resolve that reached the broker asked for.
    //!
    //! **This is where identity comes from.** A session's `/dev/views` is the broker's forwarding
    //! endpoint bound with the base `/s/<session>`, so a resolve from inside it arrives with the
    //! suffix `s/<session>` — and no program in the session can change the base, except
    //! `desktop-shell`, which holds the raw endpoint to bind it into its applications. A
    //! supervisor, holding the unscoped `/svc/views`, resolves `session`.

    /// A forwarded suffix, classified.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub enum Suffix {
        /// `session`: a supervisor wants a channel to open and close sessions on.
        Supervisor,
        /// `s/<id>`: a client in session `id`.
        Client(u64),
        /// `policy/<id>`: the policy endpoint, as the `views` grant binds it into a view of session
        /// `id`.
        Policy(u64),
        /// `accounts/<id>`: the accounts endpoint, as the `accounts` grant binds it into a view of
        /// session `id`.
        Accounts(u64),
        /// Anything else — answered `NotFound`.
        Unknown,
    }

    /// Classify `suffix`. A session id is decimal, non-zero, with no leading zero, and fits a
    /// `u64` — one spelling per id, so two paths never name the same session.
    pub fn parse(suffix: &[u8]) -> Suffix {
        if suffix == b"session" {
            return Suffix::Supervisor;
        }
        if let Some(digits) = suffix.strip_prefix(b"s/") {
            return session_id(digits).map_or(Suffix::Unknown, Suffix::Client);
        }
        if let Some(digits) = suffix.strip_prefix(b"policy/") {
            return session_id(digits).map_or(Suffix::Unknown, Suffix::Policy);
        }
        if let Some(digits) = suffix.strip_prefix(b"accounts/") {
            return session_id(digits).map_or(Suffix::Unknown, Suffix::Accounts);
        }
        Suffix::Unknown
    }

    /// A session id: decimal, non-zero, with no leading zero, fitting a `u64` — one spelling per
    /// id, so two paths never name the same session.
    fn session_id(digits: &[u8]) -> Option<u64> {
        if digits.is_empty() || digits[0] == b'0' || !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let mut n: u64 = 0;
        for d in digits {
            n = n.checked_mul(10)?.checked_add((d - b'0') as u64)?;
        }
        Some(n)
    }
}

#[cfg(test)]
mod grace_tests {
    use super::grace::{WINDOW_NS, Windows};
    use super::sessions::Sessions;

    const T0: u64 = 10_000_000_000;

    #[test]
    fn a_password_is_remembered_for_five_minutes() {
        let mut w = Windows::default();
        w.remember(3, "admin", T0);
        assert!(w.covers(3, "admin", T0));
        assert!(w.covers(3, "admin", T0 + WINDOW_NS - 1), "just short of five minutes");
        assert!(!w.covers(3, "admin", T0 + WINDOW_NS), "at five minutes");
        assert!(!w.covers(3, "admin", T0 + WINDOW_NS + 1), "past it");
    }

    #[test]
    fn a_window_covers_its_terminal_and_view_only() {
        let mut w = Windows::default();
        w.remember(3, "admin", T0);
        assert!(!w.covers(4, "admin", T0), "another terminal");
        assert!(!w.covers(3, "install", T0), "another view");
        assert!(!w.covers(4, "install", T0), "both");
        assert!(!Windows::default().covers(3, "admin", T0), "a session that typed nothing");
    }

    /// A second password at the same terminal for the same view starts the window again, and does
    /// not leave two behind; one that has expired is dropped when another is remembered.
    #[test]
    fn remembering_again_restarts_the_window() {
        let mut w = Windows::default();
        w.remember(3, "admin", T0);
        w.remember(3, "admin", T0 + WINDOW_NS - 1);
        assert_eq!(w.len(), 1);
        assert!(w.covers(3, "admin", T0 + 2 * WINDOW_NS - 2), "counted from the second");
        w.remember(5, "admin", T0 + 3 * WINDOW_NS);
        assert_eq!(w.len(), 1, "the expired one went");
    }

    #[test]
    fn forgetting_forgets_every_window() {
        let mut w = Windows::default();
        w.remember(3, "admin", T0);
        w.remember(4, "install", T0);
        w.forget();
        assert!(w.is_empty());
        assert!(!w.covers(3, "admin", T0) && !w.covers(4, "install", T0));
    }

    /// The windows end with their session, and another session's are its own — which keeps a
    /// password typed at the desktop out of a serial login.
    #[test]
    fn windows_belong_to_their_session() {
        let mut sessions = Sessions::new();
        let desktop = sessions.open("alice");
        let serial = sessions.open("alice");
        sessions.get_mut(desktop).unwrap().grace.remember(3, "admin", T0);
        assert!(!sessions.get(serial).unwrap().grace.covers(3, "admin", T0), "another session");
        let closed = sessions.close(desktop).unwrap();
        assert!(closed.grace.covers(3, "admin", T0), "the window was the session's");
        assert!(sessions.get(desktop).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::accounts;
    use super::exits::Exits;
    use super::pacing::{FAIL_DELAY_NS, Held, Pacing};
    use super::policy::*;
    use super::sessions::Sessions;
    use super::slots::{FIXED, Load};
    use super::suffix::{self, Suffix};

    const SEED: &str = r#"
# The build's policy: the demo account administers, and may install with a password.
[profile.admin]
grants = ["disks"]

[profile.install]
grants = ["disks"]   # the same grant, narrower rule

[[rule]]
who  = ["alice"]
use  = ["admin"]
run  = ["*"]
auth = "password"

[[rule]]
who  = ["alice", "bob"]
use  = ["install"]
run  = ["nxinstall"]
auth = "password"
"#;

    #[test]
    fn a_policy_reads_with_its_profiles_and_rules_in_order() {
        let p = parse(SEED).unwrap();
        assert_eq!(p.profiles.len(), 2);
        assert_eq!(p.profiles[0].grants, [Grant::Disks]);
        assert_eq!(p.rules.len(), 2);
        assert_eq!(p.rules[0].who, Names::Only(vec!["alice".into()]));
        assert_eq!(p.rules[0].run, Names::Any);
        assert_eq!(p.rules[1].line, 15, "a rule remembers its header's line");
    }

    /// **Two matching rules with different `auth`, in both orders** tell the first match from the
    /// last: were the last to decide, the passwordless rule would let alice skip her password.
    #[test]
    fn a_request_is_decided_by_the_first_rule_that_matches_all_three() {
        let p = parse(SEED).unwrap();
        assert!(matches!(
            p.decide("alice", "admin", "nxsh"),
            Decision::Allow { auth: Auth::Password, rule_line: 9, .. }
        ));
        assert!(matches!(p.decide("bob", "install", "nxinstall"), Decision::Allow { .. }));
        let strict = "[[rule]]\nwho = [\"alice\"]\nuse = [\"admin\"]\nrun = [\"*\"]\n\
                      auth = \"password\"\n";
        let lax = "[[rule]]\nwho = [\"*\"]\nuse = [\"admin\"]\nrun = [\"nxinstall\"]\n\
                   auth = \"none\"\n";
        let profile = "[profile.admin]\ngrants = [\"disks\"]\n";
        let decide = |first: &str, second: &str| {
            let p = parse(&format!("{profile}{first}{second}")).unwrap();
            match p.decide("alice", "admin", "nxinstall") {
                Decision::Allow { auth, rule_line, .. } => (auth, rule_line),
                d => panic!("{d:?}"),
            }
        };
        assert_eq!(decide(strict, lax), (Auth::Password, 3), "the strict rule is first");
        assert_eq!(decide(lax, strict), (Auth::None, 3), "the lax rule is first");
    }

    #[test]
    fn a_denial_says_whether_the_view_or_the_program_was_the_problem() {
        let p = parse(SEED).unwrap();
        assert_eq!(p.decide("bob", "install", "nxsh"), Decision::Deny("`install` does not let bob run `nxsh`".into()),);
        let deny = |s: &str| Decision::Deny(s.into());
        assert_eq!(p.decide("bob", "admin", "nxsh"), deny("no rule lets bob use `admin`"));
        assert_eq!(p.decide("alice", "nope", "x"), deny("there is no view called `nope`"));
    }

    /// Grants are kept in the order the policy gives, and the refusal of an unknown grant names
    /// it among the ones there are.
    #[test]
    fn storage_is_a_grant_a_policy_can_name() {
        let p = parse("[profile.admin]\ngrants = [\"disks\", \"storage\"]\n").unwrap();
        assert_eq!(p.profiles[0].grants, [Grant::Disks, Grant::Storage]);
        assert_eq!(Grant::from_name("storage"), Some(Grant::Storage));
        assert_eq!(Grant::Storage.name(), "storage");
        assert_eq!(Grant::from_name("services"), Some(Grant::Services));
        assert_eq!(Grant::Services.name(), "services");
        assert!(KNOWN_GRANTS.contains(&Grant::Services));
        assert_eq!(Grant::from_name("power"), Some(Grant::Power));
        assert_eq!(Grant::Power.name(), "power");
        assert!(KNOWN_GRANTS.contains(&Grant::Power));
        assert_eq!(Grant::from_name("clock"), Some(Grant::Clock));
        assert_eq!(Grant::Clock.name(), "clock");
        assert!(KNOWN_GRANTS.contains(&Grant::Clock));
        assert_eq!(Grant::from_name("logs"), Some(Grant::Logs));
        assert_eq!(Grant::Logs.name(), "logs");
        assert_eq!(Grant::from_name("kernel-log"), Some(Grant::KernelLog));
        assert_eq!(Grant::KernelLog.name(), "kernel-log");
        assert!(KNOWN_GRANTS.contains(&Grant::Logs));
        let e = parse("[profile.admin]\ngrants = [\"teleport\"]\n").unwrap_err();
        assert!(e.message.contains("disks") && e.message.contains("storage"), "{e}");
        assert_eq!(Grant::from_name("views"), Some(Grant::Views));
        assert_eq!(Grant::Views.name(), "views");
        assert!(e.message.contains("views"), "{e}");
        assert_eq!(Grant::from_name("accounts"), Some(Grant::Accounts));
        assert_eq!(Grant::Accounts.name(), "accounts");
        assert!(e.message.contains("accounts"), "{e}");
    }

    #[test]
    fn a_mistake_is_refused_with_its_line() {
        let bad = |text: &str, line: usize, needle: &str| {
            let e = parse(text).unwrap_err();
            assert_eq!(e.line, line, "{e}");
            assert!(e.message.contains(needle), "`{e}` should mention `{needle}`");
        };
        bad("[profile.admin]\ngrants = [\"teleport\"]\n", 2, "not a grant this system has");
        let undefined = "[profile.admin]\ngrants = [\"disks\"]\n[[rule]]\nwho = [\"a\"]\n\
                         use = [\"x\"]\nrun = [\"*\"]\nauth = \"none\"\n";
        bad(undefined, 3, "no profile defines");
        bad("[[rule]]\nwho = [\"a\"]\n", 1, "no `use`");
        bad("[[rule]]\nwhom = [\"a\"]\n", 2, "not `whom`");
        bad("[[rule]]\nauth = \"maybe\"\n", 2, "\"password\" or \"none\"");
        bad("[[rule]]\nrun = [\"/bin/sh\"]\n", 2, "not a program name");
        bad("[[rule]]\nwho = [\"*\", \"a\"]\n", 2, "already means everyone");
        bad("grants = [\"disks\"]\n", 1, "outside any profile");
        bad("[profile.a]\n[profile.a]\n", 2, "defined twice");
        bad("[profile.a]\ngrants = [\"disks\"]\ngrants = [\"disks\"]\n", 3, "given twice");
        bad("[profile.a]\ngrants = []\ngrants = [\"disks\"]\n", 3, "given twice");
        bad("[[rule]]\nwho = [\"a\"]\nwho = [\"b\"]\n", 3, "given twice");
        bad("[profiles.a]\n", 1, "not a section");
        bad("[profile.a]\ngrants = [\"disks\"\n", 2, "close on the same line");
    }

    #[test]
    fn a_comment_ends_a_line_unless_it_is_inside_a_string() {
        let p = parse("[profile.a] # the admin\ngrants = [\"disks\"] # all of them\n").unwrap();
        assert_eq!(p.profiles[0].name, "a");
        // `#` inside a string is data: the whole name reaches the grant check, which refuses it
        // *as written* — a stripper that cut at the `#` would complain about `di` instead.
        let e = parse("[profile.a]\ngrants = [\"di#sks\"]\n").unwrap_err();
        assert!(e.message.contains("`di#sks`"), "{e}");
    }

    #[test]
    fn rows_list_each_view_a_principal_may_use() {
        let p = parse(SEED).unwrap();
        assert_eq!(
            p.rows_for("alice"),
            [("admin".into(), "*".into(), true), ("install".into(), "nxinstall".into(), true)],
        );
        assert_eq!(p.rows_for("carol"), []);
    }

    /// **`Decide` answers as a `Request` would**: the three outcomes, each reason, and the first
    /// matching rule's `auth` — the overlapping rules below list `power` twice, the first not
    /// running `shutdown` and asking a password, the second running it without one. A client's
    /// reading of `List` cannot stand in, as the broker cuts it at 2 KiB.
    #[test]
    fn decide_answers_as_a_request_would() {
        use librsproto::views::Outcome;
        let p = parse(
            "[profile.admin]\ngrants = [\"disks\"]\n[profile.power]\ngrants = [\"power\"]\n\
             [[rule]]\nwho = [\"alice\"]\nuse = [\"power\", \"admin\"]\nrun = [\"date\"]\nauth = \"password\"\n\
             [[rule]]\nwho = [\"*\"]\nuse = [\"power\"]\nrun = [\"shutdown\", \"date\"]\nauth = \"none\"\n",
        )
        .unwrap();
        let denied = |why: &str| (Outcome::Denied { retry: false }, String::from(why));
        assert_eq!(p.would("alice", "power", "shutdown"), (Outcome::Started, String::new()));
        assert_eq!(p.would("alice", "power", "date"), (Outcome::NeedPassword, String::new()), "the first rule decides");
        assert_eq!(p.would("bob", "power", "date"), (Outcome::Started, String::new()));
        assert_eq!(p.would("bob", "admin", "date"), denied("no rule lets bob use `admin`"));
        assert_eq!(p.would("alice", "admin", "shutdown"), denied("`admin` does not let alice run `shutdown`"));
        assert_eq!(p.would("alice", "nothere", "date"), denied("there is no view called `nothere`"));
        assert_eq!(p.would("alice", "power", "/bin/shutdown"), denied("a program is a bare name, resolved under /bin"));
    }

    #[test]
    fn the_seed_makes_its_account_the_one_administrator() {
        let p = parse(&seed("bob")).expect("the seed reads");
        assert_eq!(p.administrators(&["alice", "bob", "carol"]), ["bob"]);
        assert!(matches!(p.decide("bob", "admin", "disk"), Decision::Allow { auth: Auth::Password, .. }));
        assert!(matches!(p.decide("bob", "install", "nxinstall"), Decision::Allow { auth: Auth::Password, .. }));
        assert!(matches!(p.decide("alice", "admin", "disk"), Decision::Deny(_)), "the demo account is not in it");
        assert!(matches!(p.decide("carol", "power", "shutdown"), Decision::Allow { auth: Auth::None, .. }));
        assert!(matches!(p.decide("carol", "power", "date"), Decision::Deny(_)));
        // A grant forgotten in the seed is one no installed machine could use.
        let admin = p.profiles.iter().find(|pr| pr.name == "admin").expect("the admin profile");
        for g in KNOWN_GRANTS {
            assert!(admin.grants.contains(g), "the seed's admin lacks {}", g.name());
        }
    }

    /// Every case parses, so an empty answer is the guard's and not the reader's.
    #[test]
    fn only_views_for_every_program_makes_an_administrator() {
        let with = |who: &str, view: &str, run: &str| {
            parse(&format!(
                "[profile.admin]\ngrants = [\"disks\", \"views\"]\n[profile.other]\ngrants = [\"disks\"]\n\
                 [[rule]]\nwho = {who}\nuse = [\"{view}\"]\nrun = {run}\nauth = \"password\"\n"
            ))
            .unwrap()
        };
        let accounts = ["alice", "bob"];
        assert_eq!(with("[\"alice\"]", "admin", "[\"*\"]").administrators(&accounts), ["alice"]);
        let everyone = with("[\"*\"]", "admin", "[\"*\"]").administrators(&accounts);
        assert_eq!(everyone, ["alice", "bob"], "everyone is someone");
        assert!(with("[\"alice\"]", "admin", "[\"disk\"]").administrators(&accounts).is_empty(), "one program");
        assert!(with("[\"alice\"]", "other", "[\"*\"]").administrators(&accounts).is_empty(), "no `views` there");
        assert!(with("[]", "admin", "[\"*\"]").administrators(&accounts).is_empty(), "nobody");
        assert!(parse("").unwrap().administrators(&accounts).is_empty(), "an empty policy");
    }

    /// An `admin` profile that lost `views` is not an administrator's, and a profile under
    /// another name that has it is.
    #[test]
    fn what_makes_an_administrator_is_the_views_grant_not_the_name() {
        let policy = |grants: &str, view: &str| {
            parse(&format!(
                "[profile.{view}]\ngrants = [{grants}]\n\
                 [[rule]]\nwho = [\"alice\"]\nuse = [\"{view}\"]\nrun = [\"*\"]\nauth = \"password\"\n"
            ))
            .unwrap()
        };
        let accounts = ["alice"];
        assert!(policy("\"disks\", \"storage\"", "admin").administrators(&accounts).is_empty(), "admin without views");
        assert_eq!(policy("\"views\"", "keeper").administrators(&accounts), ["alice"], "another name, with views");
    }

    #[test]
    fn an_administrator_is_an_account_that_exists() {
        let policy = |who: &str| {
            parse(&format!(
                "[profile.admin]\ngrants = [\"views\"]\n\
                 [[rule]]\nwho = {who}\nuse = [\"admin\"]\nrun = [\"*\"]\nauth = \"password\"\n"
            ))
            .unwrap()
        };
        assert_eq!(policy("[\"alice\"]").administrators(&["alice", "bob"]), ["alice"]);
        assert!(policy("[\"kelby\"]").administrators(&["alice", "bob"]).is_empty(), "a name with no account");
        assert_eq!(policy("[\"*\"]").administrators(&["alice", "bob"]), ["alice", "bob"], "every account");
        assert!(policy("[\"*\"]").administrators(&[]).is_empty(), "`*` of nobody is nobody");
    }

    #[test]
    fn check_refuses_a_policy_that_reads_but_leaves_no_administrator() {
        let text = |who: &str| {
            format!(
                "[profile.admin]\ngrants = [\"views\"]\n\
                 [[rule]]\nwho = {who}\nuse = [\"admin\"]\nrun = [\"*\"]\nauth = \"password\"\n"
            )
        };
        assert!(check(&text("[\"alice\"]"), &["alice"]).is_ok());
        let orphaned = text("[\"kelby\"]");
        assert!(parse(&orphaned).is_ok());
        let refused = check(&orphaned, &["alice"]).unwrap_err();
        assert!(refused.message.starts_with("no account that exists could use `views`"), "{refused}");
        assert!(check("[rule]\n", &["alice"]).unwrap_err().line == 1, "one that does not read says where");
    }

    #[test]
    fn a_failure_delays_the_sessions_next_check_on_any_request_but_not_another_sessions() {
        let mut s = Sessions::new();
        let a = s.open("alice");
        let b = s.open("bob");
        let t0 = 1_000;
        s.get_mut(a).unwrap().pacing.failed(t0);
        let half = t0 + FAIL_DELAY_NS / 2;
        assert_eq!(s.get(a).unwrap().pacing.check_at(half), t0 + FAIL_DELAY_NS);
        assert_eq!(s.get(b).unwrap().pacing.check_at(half), half);
        let after = t0 + FAIL_DELAY_NS + 1;
        assert_eq!(s.get(a).unwrap().pacing.check_at(after), after);
        assert_eq!(Pacing::default().check_at(0), 0);
    }

    /// **One guess per delay, however many requests.** Passwords queued on several requests
    /// during one delay are checked one per delay, not all at its end.
    #[test]
    fn held_checks_in_a_session_run_one_per_delay_however_many_are_queued() {
        let mut s = Sessions::new();
        let a = s.open("alice");
        let b = s.open("bob");
        let mut held = Held::default();
        let t0 = 1_000;
        // One request in `a` fails at t0; during the delay, three more queue a password each, and
        // one in `b` does.
        s.get_mut(a).unwrap().pacing.failed(t0);
        for key in [1, 2, 3] {
            held.hold(key, a);
        }
        held.hold(9, b);
        let half = t0 + FAIL_DELAY_NS / 2;
        assert_eq!(held.take_ready(&s, half), Some(9), "another session is not held");
        assert_eq!(held.take_ready(&s, half), None);
        assert_eq!(held.next_due(&s, half), Some(t0 + FAIL_DELAY_NS));
        // The delay ends: the oldest runs, and fails.
        let t1 = t0 + FAIL_DELAY_NS;
        assert_eq!(held.take_ready(&s, t1), Some(1));
        s.get_mut(a).unwrap().pacing.failed(t1);
        // The other two arrived before that failure and wait for it all the same.
        assert_eq!(held.take_ready(&s, t1), None, "a second guess in the same delay");
        assert_eq!(held.next_due(&s, t1), Some(t1 + FAIL_DELAY_NS));
        let t2 = t1 + FAIL_DELAY_NS;
        assert_eq!(held.take_ready(&s, t2), Some(2));
        // A success holds nothing, so the next may run at once.
        assert_eq!(held.take_ready(&s, t2), Some(3));
        assert_eq!(held.next_due(&s, t2), None);
    }

    #[test]
    fn a_held_check_goes_with_its_request_or_its_session() {
        let mut s = Sessions::new();
        let a = s.open("alice");
        let b = s.open("bob");
        let mut held = Held::default();
        held.hold(1, a);
        held.hold(2, b);
        held.hold(3, b);
        held.forget(2);
        assert_eq!(held.take_ready(&s, 5), Some(1));
        assert_eq!(held.take_ready(&s, 5), Some(3), "a forgotten check is not taken");
        held.hold(4, a);
        s.close(a);
        assert_eq!(held.next_due(&s, 5), None, "a closed session's check is no reason to wake");
        assert_eq!(held.take_ready(&s, 5), None);
    }

    #[test]
    fn session_ids_are_never_reused() {
        let mut s = Sessions::new();
        let a = s.open("alice");
        assert!(s.close(a).is_some());
        assert!(s.get(a).is_none(), "a closed session is gone");
        let b = s.open("alice");
        assert_ne!(a, b, "the next login got the old id");
        assert!(a != 0 && b != 0, "zero never names a session");
    }

    #[test]
    fn a_client_is_admitted_only_with_room_for_its_program_too() {
        const MAX: usize = 32;
        let mut load = Load::default();
        while load.admits_client(MAX) {
            load.clients += 1;
        }
        assert_eq!(load.clients, 14, "(32 - 3) / 2");
        let running = FIXED + 2 * load.clients;
        assert!(running <= MAX, "{running} handles in a {MAX}-slot wait set");
        let two = Load { clients: 13, singles: 1, ..Load::default() };
        assert_eq!(two.worst(), MAX - 2);
        assert!(two.admits_client(MAX));
        let one = Load { singles: 2, ..two };
        assert_eq!(one.worst(), MAX - 1);
        assert!(!one.admits_client(MAX), "its program's life channel would have no slot");
        assert!(one.admits_supervisor(MAX));
        let none = Load { supervisors: 1, ..one };
        assert!(!none.admits_supervisor(MAX));
        assert!(!none.admits_client(MAX));
    }

    /// **A life reported closed twice before its code is queued once**, or the copy would take
    /// the next program's code.
    #[test]
    fn a_life_reported_closed_twice_takes_one_code_and_leaves_the_next_one_alone() {
        let mut e = Exits::default();
        let mut running = alloc::vec![7u64, 9];
        e.closed(7);
        assert!(e.is_closed(7));
        assert_eq!(e.next(|l| running.contains(&l)), None, "no code yet");
        e.closed(7);
        e.code(0, false);
        assert_eq!(e.next(|l| running.contains(&l)), Some((7, 0, false)));
        assert!(!e.is_closed(7));
        running.retain(|&l| l != 7);
        e.closed(9);
        e.code(3, true);
        assert_eq!(e.next(|l| running.contains(&l)), Some((9, 3, true)), "the next program's code is its own");
        assert_eq!(e.next(|_| true), None);
    }

    #[test]
    fn a_life_no_longer_running_takes_no_code() {
        let mut e = Exits::default();
        e.closed(5);
        e.closed(6);
        e.code(1, false);
        assert_eq!(e.next(|l| l == 6), Some((6, 1, false)));
        assert!(!e.is_closed(5), "dropped on the way");
    }

    #[test]
    fn a_code_before_its_close_waits_for_it() {
        let mut e = Exits::default();
        e.code(2, false);
        assert_eq!(e.next(|_| true), None);
        e.closed(4);
        assert_eq!(e.next(|l| l == 4), Some((4, 2, false)));
    }

    #[test]
    fn a_suffix_names_a_supervisor_a_session_or_nothing() {
        assert_eq!(suffix::parse(b"session"), Suffix::Supervisor);
        assert_eq!(suffix::parse(b"s/7"), Suffix::Client(7));
        assert_eq!(suffix::parse(b"s/18446744073709551615"), Suffix::Client(u64::MAX));
        let overflow = b"s/18446744073709551616";
        let bads = [&b""[..], b"s/", b"s/0", b"s/07", b"s/7x", b"s/-1", overflow, b"sessions", b"x/7"];
        for bad in bads {
            assert_eq!(suffix::parse(bad), Suffix::Unknown, "{:?}", core::str::from_utf8(bad));
        }
        assert_eq!(suffix::parse(b"policy/3"), Suffix::Policy(3));
        for bad in [&b"policy/"[..], b"policy/0", b"policy/03", b"policy/x", b"policy", b"policies/3"] {
            assert_eq!(suffix::parse(bad), Suffix::Unknown, "{:?}", core::str::from_utf8(bad));
        }
        assert_eq!(suffix::parse(b"accounts/12"), Suffix::Accounts(12));
        for bad in [&b"accounts/"[..], b"accounts/0", b"accounts/012", b"accounts/1/x", b"accounts", b"account/1"] {
            assert_eq!(suffix::parse(bad), Suffix::Unknown, "{:?}", core::str::from_utf8(bad));
        }
    }

    /// **The guards on a removal, each at its neighbour**: an account that exists, logged out,
    /// whose going leaves someone able to administer, is removed; one step away on each axis is
    /// refused, for its own reason.
    #[test]
    fn a_removal_waits_for_logout_and_leaves_an_administrator() {
        let policy = |who: &str| {
            parse(&alloc::format!(
                "[profile.admin]\ngrants = [\"views\"]\n\
                 [[rule]]\nwho = {who}\nuse = [\"admin\"]\nrun = [\"*\"]\nauth = \"password\"\n"
            ))
            .unwrap()
        };
        let alice_only = policy("[\"alice\"]");
        let accounts = ["alice", "bob"];
        let mut sessions = Sessions::new();
        let refuse =
            |name: &str, s: &Sessions, p: Result<&Policy, &str>| accounts::refuse_removal(name, &accounts, s, p);

        assert_eq!(refuse("bob", &sessions, Ok(&alice_only)), None, "logged out, and alice remains");
        let id = sessions.open("bob");
        let why = refuse("bob", &sessions, Ok(&alice_only)).unwrap();
        assert!(why.contains("bob is logged in, in 1 session;"), "{why}");
        sessions.open("bob");
        assert!(refuse("bob", &sessions, Ok(&alice_only)).unwrap().contains("in 2 sessions"));
        let why = refuse("bob", &sessions, Err("the policy does not read")).unwrap();
        assert!(why.contains("logged in"), "logged in is said first: {why}");
        sessions.close(id);
        sessions.close(id + 1);
        assert_eq!(refuse("bob", &sessions, Ok(&alice_only)), None, "and once logged out, removed");

        let why = refuse("alice", &sessions, Ok(&alice_only)).unwrap();
        assert!(why.starts_with("removing alice would leave no account that could use `views`"), "{why}");
        assert_eq!(refuse("alice", &sessions, Ok(&policy("[\"*\"]"))), None, "bob could administer");
        let why = refuse("carol", &sessions, Ok(&alice_only)).unwrap();
        assert_eq!(why, "no account is named carol");
        let why = refuse("bob", &sessions, Err("the policy does not read")).unwrap();
        assert!(why.ends_with("so whether anyone could still administer cannot be said"), "{why}");

        let last = accounts::refuse_removal("alice", &["alice"], &sessions, Ok(&policy("[\"*\"]")));
        assert!(last.is_some(), "`*` of nobody is nobody: the last account is never removed");
    }

    /// An add and a removal read the same list the opposite way.
    #[test]
    fn an_unanswered_write_is_settled_by_the_list() {
        use accounts::{Settled, settled};
        let l = alloc::vec![(String::from("alice"), String::from("/home/alice"))];
        assert_eq!(settled(Some(&l), "alice", true), Settled::Done, "added after all");
        assert_eq!(settled(Some(&l), "bob", true), Settled::NotDone, "refused, or never done");
        assert_eq!(settled(Some(&l), "bob", false), Settled::Done, "removed after all");
        assert_eq!(settled(Some(&l), "alice", false), Settled::NotDone, "still there");
        assert_eq!(settled(None, "alice", true), Settled::Unknown);
        assert_eq!(settled(None, "bob", false), Settled::Unknown);
    }

    #[test]
    fn accounts_are_shown_with_their_sessions_and_who_administers() {
        let policy = parse(
            "[profile.admin]\ngrants = [\"views\"]\n\
             [[rule]]\nwho = [\"alice\"]\nuse = [\"admin\"]\nrun = [\"*\"]\nauth = \"password\"\n",
        )
        .unwrap();
        let accounts = alloc::vec![
            (String::from("alice"), String::from("/home/alice")),
            (String::from("bob"), String::from("/home/bob")),
        ];
        let mut sessions = Sessions::new();
        sessions.open("bob");
        sessions.open("bob");
        sessions.open("carol");
        let shown = accounts::shown(&accounts, &sessions, Some(&policy));
        let alice = accounts::Shown { name: "alice", home: "/home/alice", sessions: 0, administers: true };
        let bob = accounts::Shown { name: "bob", home: "/home/bob", sessions: 2, administers: false };
        assert_eq!(shown, [alice.clone(), bob.clone()], "carol has a session and no account");
        let unread = accounts::shown(&accounts, &sessions, None);
        assert!(unread.iter().all(|a| !a.administers), "nobody, when the policy does not read");
        assert_eq!(unread[1].sessions, 2);
    }

    #[test]
    fn a_bare_name_is_one_path_component_of_plain_characters() {
        for ok in ["nxsh", "nx-install", "a_b", "v1.2"] {
            assert!(is_bare_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "/bin/sh", "a b", "a*"] {
            assert!(!is_bare_name(bad), "{bad}");
        }
    }
}
