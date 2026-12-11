//! service-mgr's host-testable internals.
//!
//! This library holds the logic that can be unit-tested on the host; `src/main.rs` is the
//! bare-target supervisor that uses it, and provides the `#[global_allocator]`. `std` under
//! `cargo test`. See `docs/architecture/service-manager.md`.

#![cfg_attr(not(test), no_std)]
#![deny(missing_docs)]

extern crate alloc;

pub mod handoff;
pub mod routes;
pub mod service_toml;

pub mod bringup {
    //! **The order the boot starts things in**: file order, a server's `Meta::Ready` awaited
    //! before the next starts. The login chain goes **after the last server and before anything
    //! else**: its supervisors need the servers, and a test image's clients must start after the
    //! greeter, which is what keeps `check-display`'s reference windows on top.

    /// What a declaration contributes to the order.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub struct Entry {
        /// It declares an `endpoint`: `service-mgr` waits for its `Ready` before the next.
        pub server: bool,
        /// It is `critical`: the boot cannot go on without it.
        pub critical: bool,
    }

    /// The index the login chain starts before: just after the last server, or first.
    pub fn chain_at(entries: &[Entry]) -> usize {
        entries.iter().rposition(|e| e.server).map_or(0, |i| i + 1)
    }

    /// What to do next.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub enum Step {
        /// Start declaration `i`.
        Start(usize),
        /// Start the login chain.
        LoginChain,
        /// Everything has been started.
        Done,
    }

    /// Whether declaration `i` has been started by bring-up, which starts them in order.
    pub fn reached(i: usize, started: usize) -> bool {
        i < started
    }

    /// The next step; the caller asks only when nothing is being waited for.
    pub fn next(entries: &[Entry], started: usize, chain_started: bool) -> Step {
        if !chain_started && started >= chain_at(entries) {
            return Step::LoginChain;
        }
        if started < entries.len() { Step::Start(started) } else { Step::Done }
    }

    /// What a server that did not come up at boot means.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub enum Failed {
        /// Ask `init` for the emergency shell; the console is still free, since the critical
        /// servers start before the terminal server.
        Emergency,
        /// Report it, and go on.
        Continue,
    }

    /// What `entry` failing to come up at boot means.
    pub fn failed_at_boot(entry: Entry) -> Failed {
        if entry.critical { Failed::Emergency } else { Failed::Continue }
    }

    /// **Why a set of declarations is not one to boot with**, or `None`: `service-mgr` then
    /// starts nothing and asks `init` for the emergency shell. Because a critical declaration
    /// could not be read (`skipped_critical`), there are none at all, or none is critical — a
    /// file declaring none has lost them rather than meant it.
    pub fn unfit(entries: &[Entry], skipped_critical: bool) -> Option<&'static str> {
        if skipped_critical {
            Some("a critical declaration could not be read")
        } else if entries.is_empty() {
            Some("no declaration could be read")
        } else if !entries.iter().any(|e| e.critical) {
            Some("no declaration is critical")
        } else {
            None
        }
    }
}

pub mod registry {
    //! **The registry**: where `service-mgr` binds each server's endpoint, under the server's
    //! name, in a namespace of its own. Every other binding of a server's path is a **route**: an
    //! endpoint of `service-mgr`'s own that answers every resolve with `SUBNAMESPACE` into the
    //! registry at one place. A restart rebinds there and nowhere else.
    //!
    //! **A route reaches one server, never more.** One endpoint routing on the suffix could not
    //! be handed to a session: `desktop-shell` could bind it at any base, such as
    //! `/auth-service/admin`.

    use alloc::string::String;

    /// Routes served at once: one per server, and one per [`DERIVED`] endpoint. Bounded by the
    /// wait set, which also holds the notification channel, [`crate::services::SLOTS`] and
    /// [`STARTING_ROOM`].
    pub const MAX_ROUTES: usize = 14;

    /// The control channels that can still bring a message the wait set has room for, within the
    /// kernel's 32. One past the room is read on every wake instead ([`crate::wake`]).
    pub const STARTING_ROOM: usize = libkern::abi::MAX_WAIT_HANDLES - 1 - MAX_ROUTES - crate::services::SLOTS;

    /// **Endpoints a server mints for sessions**, `(server, suffix)`: resolving `suffix` on the
    /// server answers a forwarding endpoint narrower than its root one. `service-mgr` resolves it
    /// each time the server comes up, binds it at [`derived`], and hands the login supervisors
    /// the route to it.
    /// - `device-mgr`'s `info-endpoint` answers its tables and never a class;
    /// - `storage-service`'s `session-endpoint` answers the filesystems and the tables and never
    ///   an admin endpoint;
    /// - `netstack`'s `session-endpoint` answers sockets out and names, and never a listener.
    pub const DERIVED: &[(&str, &str)] =
        &[("device-mgr", "info-endpoint"), ("storage-service", "session-endpoint"), ("netstack", "session-endpoint")];

    /// The suffixes `name` derives endpoints from, in [`DERIVED`]'s order.
    pub fn derives(name: &str) -> impl Iterator<Item = &'static str> + '_ {
        DERIVED.iter().filter(move |(n, _)| *n == name).map(|&(_, s)| s)
    }

    /// Where a derived endpoint is bound: `/<name>.<suffix>`. **The `.` keeps it apart from every
    /// server**: no name the registry binds has one ([`valid_name`]).
    pub fn derived(name: &str, suffix: &str) -> String {
        let mut b = base(name);
        b.push('.');
        b.push_str(suffix);
        b
    }

    /// A name the registry binds a server under: 1 to 32 bytes of lowercase letters, digits, `-`.
    pub fn valid_name(name: &str) -> bool {
        (1..=32).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }

    /// Where `name` is bound in the registry.
    pub fn base(name: &str) -> String {
        let mut b = String::from("/");
        b.push_str(name);
        b
    }
}

pub mod ready {
    //! **A server's first message**, as `service-mgr` takes it.

    /// Which of the handles that came with a server's first message `service-mgr` keeps: a
    /// Ready's first, the endpoint to bind, and none of a refusal or anything else, which close
    /// as the receive's `Received` drops.
    pub fn kept(op: u16, flags: u32) -> Option<usize> {
        (op == librsproto::OP_READY && flags & librsproto::RS_FLAG_ERROR == 0).then_some(0)
    }
}

pub mod shutdown {
    //! **A shutdown's order**: the sessions first, then the services **last declared first** —
    //! the reverse of bring-up, so each server outlives the ones started after it, which may use
    //! it: the compositor stops before the input server, and the storage service unmounts while
    //! the log it reports to is still there — and then `init`, which stops the machine.

    /// The last `running` service below `below` in declaration order, if any.
    pub fn next_to_stop(running: &[bool], below: usize) -> Option<usize> {
        running[..below.min(running.len())].iter().rposition(|&r| r)
    }
}

pub mod services {
    //! **`/svc/services`**: the list of services, for anyone, and starting, stopping and
    //! restarting them, on an admin session.
    //!
    //! - The list is a table, `all.tsm`: `name`, `state` and `restarts`.
    //! - `admin-endpoint`, resolved from `/svc/services` only, mints an endpoint on which any
    //!   resolve opens an admin session, which takes `Start`, `Stop` and `Restart`, each answered
    //!   once it has happened. The view broker's `services` grant binds one at
    //!   `/dev/services/admin`.
    //! - `power-endpoint`, likewise, opens a **power session**, which takes `Shutdown` and
    //!   nothing else. The view broker's `power` grant binds one at `/dev/power`.

    use alloc::string::String;
    use alloc::vec::Vec;
    use libkern::error::KError;
    use libstream::wire::{Schema, StreamFlags, Table, TypeModifiers, TypeTag, Value};

    /// Admin endpoints at once: the view broker's, and headroom.
    pub const MAX_ADMIN_ENDPOINTS: usize = 2;
    /// Admin sessions open at once.
    pub const MAX_ADMIN_SESSIONS: usize = 4;
    /// Power endpoints at once: **the view broker's, held for the boot**, and a second for a
    /// client that resolves one directly, as `boot-probe` does to test the refusals.
    pub const MAX_POWER_ENDPOINTS: usize = 2;
    /// Power sessions open at once; a second shutdown can only be refused.
    pub const MAX_POWER_SESSIONS: usize = 2;
    /// Wait-set slots the services take.
    pub const SLOTS: usize = 2 + MAX_ADMIN_ENDPOINTS + MAX_ADMIN_SESSIONS + MAX_POWER_ENDPOINTS + MAX_POWER_SESSIONS;

    /// Where a service is, as the table says it.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub enum State {
        /// A server whose `Meta::Ready` has not come.
        Starting,
        /// Running.
        Running,
        /// Not running, and not failed: asked to stop, finished cleanly, or never started.
        Stopped,
        /// An exit other than `0`, or one whose code never came.
        Failed,
    }

    impl State {
        /// The word the table uses.
        pub fn word(self) -> &'static str {
            match self {
                State::Starting => "starting",
                State::Running => "running",
                State::Stopped => "stopped",
                State::Failed => "failed",
            }
        }
    }

    /// A service's state from whether it is `running` and `starting`, or `usable` (a server
    /// bound, or any other service), whether its stop was `requested`, and how it last `exited`
    /// (`Some(None)` if its code never came).
    ///
    /// **Running and not usable is `failed`**: a server that refused or sent no `Meta::Ready`
    /// in time is still a process, and its path answers `NotFound`.
    pub fn state(running: bool, starting: bool, usable: bool, requested: bool, exited: Option<Option<i32>>) -> State {
        match (running, starting, usable) {
            (true, true, _) => State::Starting,
            (true, false, true) => State::Running,
            (true, false, false) => State::Failed,
            _ if requested => State::Stopped,
            _ => match exited {
                None | Some(Some(0)) => State::Stopped,
                Some(_) => State::Failed,
            },
        }
    }

    /// The table's schema: `name`, `state`, `restarts`.
    pub fn schema() -> Schema {
        Schema::new()
            .field("name", TypeTag::String, TypeModifiers::NONE)
            .field("state", TypeTag::String, TypeModifiers::NONE)
            .field("restarts", TypeTag::Int, TypeModifiers::NONE)
    }

    /// `all.tsm`: a row per service, in declaration order.
    pub fn table(rows: &[(&str, State, u32)]) -> Vec<u8> {
        let rows = rows
            .iter()
            .map(|&(name, state, restarts)| {
                alloc::vec![
                    Value::Str(String::from(name)),
                    Value::Str(String::from(state.word())),
                    Value::Int(restarts as i64),
                ]
            })
            .collect();
        let mut out = Vec::new();
        // A `Vec` sink cannot fail, and every row has the schema's shape.
        let _ = Table { flags: StreamFlags::NONE, schema: schema(), rows }.encode(&mut out);
        out
    }

    /// What a suffix on `/svc/services` or a session endpoint asks for.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub enum Asked {
        /// `all.tsm`: the table.
        Table,
        /// `admin-endpoint`. **Only on `/svc/services`**: a session cannot reach starting and
        /// stopping at all.
        AdminEndpoint,
        /// `power-endpoint`, **only on `/svc/services`** for the same reason.
        PowerEndpoint,
        /// Anything else.
        Unknown,
    }

    /// Classify `suffix`, as asked on a `session` endpoint or on `/svc/services` itself.
    pub fn asked(suffix: &[u8], session: bool) -> Asked {
        match suffix {
            b"all.tsm" => Asked::Table,
            b"admin-endpoint" if !session => Asked::AdminEndpoint,
            b"power-endpoint" if !session => Asked::PowerEndpoint,
            _ => Asked::Unknown,
        }
    }

    /// What `service-mgr` does for an admin request.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub enum Action {
        /// Start it; answer once it is up.
        Start,
        /// Ask it to stop; answer once it has exited.
        Stop,
        /// Ask it to stop, then start it; answer once the new one is up.
        StopThenStart,
        /// **Cancel the restart its policy has scheduled**, and answer at once; without this a
        /// crash-looping service could not be stopped.
        CancelRestart,
    }

    /// What `decide` needs of the service a request names.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub struct Found {
        /// Its declaration says `essential`: it is never stopped or restarted on request.
        pub essential: bool,
        /// Its process runs.
        pub running: bool,
        /// Whether its policy has a restart scheduled: it exited, and its backoff is not over.
        pub restart_due: bool,
        /// Whether bring-up has started it: until then, a start would be bring-up's second.
        pub reached: bool,
    }

    /// What to do for request `op` on the service `found`, or why not.
    pub fn decide(op: u16, found: Option<Found>) -> Result<Action, (KError, &'static str)> {
        use librsproto::services::{OP_SERVICES_RESTART, OP_SERVICES_START, OP_SERVICES_STOP};
        let Some(Found { essential, running, restart_due, reached }) = found else {
            return Err((KError::NotFound, "no service is declared by that name"));
        };
        match op {
            OP_SERVICES_STOP | OP_SERVICES_RESTART if essential => Err((
                KError::NoAccess,
                "it is essential: without it the system cannot be administered, or loses what it holds",
            )),
            OP_SERVICES_START | OP_SERVICES_RESTART if !reached => {
                Err((KError::WouldBlock, "bring-up has not reached it yet"))
            }
            OP_SERVICES_START if running => Err((KError::AlreadyExists, "it is already running")),
            OP_SERVICES_START => Ok(Action::Start),
            OP_SERVICES_STOP if !running && restart_due => Ok(Action::CancelRestart),
            OP_SERVICES_STOP if !running => Err((KError::InvalidArgument, "it is not running")),
            OP_SERVICES_STOP => Ok(Action::Stop),
            OP_SERVICES_RESTART if running => Ok(Action::StopThenStart),
            OP_SERVICES_RESTART => Ok(Action::Start),
            _ => Err((KError::Unsupported, "not a Services request")),
        }
    }
}

pub mod wake {
    //! **Which control channels a wake reads.** The wait says which handles signalled, and only
    //! those are read, but for two looks it cannot make:
    //! - **a death needs every channel looked at**, as `ChildExited` names a pid and not a
    //!   channel, so that pass runs when the notification queue signals, and looks again when its
    //!   wait for one death's code brings another's ([`deaths`]). A channel a server closes while
    //!   it lives on is seen at the next death;
    //! - **a channel that can still bring a message and found no room** in the wait set is looked
    //!   at on every wake, or a server's `Ready` would sit unread to its deadline.

    use alloc::vec::Vec;

    /// A service's control channel, as a wake sees it.
    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub struct Ctrl {
        /// Its service runs, and the channel was made.
        pub open: bool,
        /// It can still bring a message: a starting server's `Ready`, or a late one on the channel
        /// of a server marked down whose process runs, which is drained so that server ends.
        pub speaks: bool,
    }

    /// The channels given a place in the wait set, at most `room`, in service order: those that
    /// can still bring a message.
    pub fn slotted(ctrls: &[Ctrl], room: usize) -> Vec<usize> {
        (0..ctrls.len()).filter(|&i| ctrls[i].open && ctrls[i].speaks).take(room).collect()
    }

    /// Whether a channel that can bring a message found no place in the wait set, and so is read
    /// on every wake: then a wake has to come, as its own message cannot bring one.
    pub fn unslotted(ctrls: &[Ctrl], slotted: &[usize]) -> bool {
        (0..ctrls.len()).any(|i| ctrls[i].open && ctrls[i].speaks && !slotted.contains(&i))
    }

    /// The channels a wake reads: each slotted one that `signalled`, each that can bring a message
    /// with no place, and every open one when the notification queue was `notified`.
    pub fn read(ctrls: &[Ctrl], slotted: &[usize], signalled: &[usize], notified: bool) -> Vec<usize> {
        let unslotted = |i: usize| ctrls[i].speaks && !slotted.contains(&i);
        (0..ctrls.len()).filter(|&i| ctrls[i].open && (notified || signalled.contains(&i) || unslotted(i))).collect()
    }

    /// How a pass reads a control channel, and waits for exit codes: `service-mgr`'s, or a test's.
    pub trait Pass {
        /// Look at service `i`'s control channel, taking what it brought: whether it has closed,
        /// its service dead.
        fn look(&mut self, i: usize) -> bool;
        /// Wait, bounded, for more exit codes, appended to `codes`: `false` once the wait is over.
        fn more_codes(&mut self, codes: &mut Vec<i32>) -> bool;
    }

    /// **One pass's deaths**, in the order found: each channel in `read` looked at, and while more
    /// have died than there are `codes`, a wait for the rest. **A code no death found is a death
    /// this pass did not see**: the wait can drain the code of a service whose channel was not in
    /// `read`, or was looked at before it closed, and nothing would wake a later pass to look. A
    /// code follows its channel's close, so every open channel not found dead is looked at again
    /// whenever the codes have grown since the last such look.
    pub fn deaths(pass: &mut impl Pass, ctrls: &[Ctrl], read: &[usize], codes: &mut Vec<i32>) -> Vec<usize> {
        let open = |i: &usize| ctrls[*i].open;
        let mut dead = Vec::new();
        let mut todo = read.to_vec();
        // How many codes were in hand when every open channel was last looked at.
        let mut all_looked_with = (0..ctrls.len()).filter(open).all(|i| read.contains(&i)).then_some(codes.len());
        loop {
            for &i in &todo {
                if pass.look(i) {
                    dead.push(i);
                }
            }
            while dead.len() > codes.len() && pass.more_codes(codes) {}
            if codes.len() <= dead.len() || all_looked_with == Some(codes.len()) {
                return dead;
            }
            all_looked_with = Some(codes.len());
            todo = (0..ctrls.len()).filter(|i| open(i) && !dead.contains(i)).collect();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::vec;

        /// Channels that close when a test says, and exit codes queued as a test scripts them.
        struct Fake {
            closed: Vec<bool>,
            looked: Vec<usize>,
            /// Each wait for codes: who dies during it, and the codes it then finds queued.
            waits: Vec<(Vec<usize>, Vec<i32>)>,
        }

        impl Pass for Fake {
            fn look(&mut self, i: usize) -> bool {
                self.looked.push(i);
                self.closed[i]
            }
            fn more_codes(&mut self, codes: &mut Vec<i32>) -> bool {
                if self.waits.is_empty() {
                    return false;
                }
                let (die, queued) = self.waits.remove(0);
                die.into_iter().for_each(|i| self.closed[i] = true);
                codes.extend(queued);
                true
            }
        }

        /// **A death during the wait for another's code is found in the same pass**: the code the
        /// wait drained is its, and nothing would wake a later pass to look at its channel.
        #[test]
        fn a_death_whose_code_the_grace_wait_drained_is_found() {
            // 0 is starting, and its channel signalled closed; 1 is up, and not in the set.
            let ctrls = [STARTING, UP, UP];
            let mut pass =
                Fake { closed: vec![true, false, false], looked: vec![], waits: vec![(vec![1], vec![7, 9])] };
            let mut codes = vec![];
            let dead = deaths(&mut pass, &ctrls, &[0], &mut codes);
            assert_eq!(dead, [0, 1], "the second death, whose code came in the wait");
            assert_eq!(codes, [7, 9]);
            assert_eq!(pass.looked, [0, 1, 2], "every open channel looked at once the codes outran the deaths");
        }

        #[test]
        fn a_channel_looked_at_before_it_closed_is_looked_at_again() {
            // A `ChildExited` pass: 0 has been asked to stop and is still exiting when its channel
            // is looked at; 1 and 2 have died, and the wait for 2's code brings 0's too.
            let ctrls = [UP, UP, UP];
            let mut pass = Fake { closed: vec![false, true, true], looked: vec![], waits: vec![(vec![0], vec![0, 0])] };
            let mut codes = vec![1];
            let dead = deaths(&mut pass, &ctrls, &[0, 1, 2], &mut codes);
            assert_eq!(dead, [1, 2, 0], "the death whose channel closed after its look");
            assert_eq!(pass.looked, [0, 1, 2, 0], "looked at again once its code came, the dead not");
        }

        #[test]
        fn a_code_no_death_explains_brings_one_more_look_at_most() {
            let ctrls = [UP, STARTING, UP];
            let mut pass = Fake { closed: vec![false, false, false], looked: vec![], waits: vec![] };
            let mut codes = vec![5];
            assert!(deaths(&mut pass, &ctrls, &[0, 1, 2], &mut codes).is_empty());
            assert_eq!(pass.looked, [0, 1, 2], "every channel looked at after the code came: no more");
            let mut pass = Fake { closed: vec![false, true, false], looked: vec![], waits: vec![(vec![], vec![7, 5])] };
            let mut codes = vec![];
            assert_eq!(deaths(&mut pass, &ctrls, &[1], &mut codes), [1]);
            assert_eq!(pass.looked, [1, 0, 2], "one look at the rest after the codes grew, then done");
        }

        #[test]
        fn a_pass_whose_codes_match_its_deaths_looks_no_further() {
            let ctrls = [STARTING, UP];
            let mut pass = Fake { closed: vec![true, false], looked: vec![], waits: vec![(vec![], vec![7])] };
            let mut codes = vec![];
            assert_eq!(deaths(&mut pass, &ctrls, &[0], &mut codes), [0]);
            assert_eq!(pass.looked, [0], "one death, one code: the up channel is not read");
            let mut pass = Fake { closed: vec![true, false], looked: vec![], waits: vec![] };
            let mut codes = vec![];
            assert_eq!(deaths(&mut pass, &ctrls, &[0], &mut codes), [0], "a code that never came: still a death");
            assert_eq!(pass.looked, [0]);
        }

        const UP: Ctrl = Ctrl { open: true, speaks: false };
        const STARTING: Ctrl = Ctrl { open: true, speaks: true };
        const STOPPED: Ctrl = Ctrl { open: false, speaks: false };

        #[test]
        fn at_rest_a_wake_reads_only_what_signalled() {
            let ctrls = [UP, STARTING, UP, STOPPED];
            let slots = slotted(&ctrls, 5);
            assert_eq!(slots, [1]);
            assert_eq!(read(&ctrls, &slots, &[], false), Vec::<usize>::new(), "a route's wake reads none");
            assert_eq!(read(&ctrls, &slots, &[1], false), [1], "a Ready, and only its channel");
        }

        #[test]
        fn a_server_past_the_room_is_read_on_every_wake() {
            let ctrls = [STARTING; 7];
            let slots = slotted(&ctrls, 5);
            assert_eq!(slots, [0, 1, 2, 3, 4]);
            assert_eq!(read(&ctrls, &slots, &[], false), [5, 6], "the two with no place");
            assert_eq!(read(&ctrls, &slots, &[2], false), [2, 5, 6]);
            assert!(unslotted(&ctrls, &slots), "so the wait must end on a deadline of its own");
            assert!(!unslotted(&ctrls[..5], &slots), "five have their places");
            assert!(!unslotted(&[UP, STOPPED], &[]));
        }

        #[test]
        fn a_late_ready_is_read_from_a_server_down_whose_process_runs() {
            let late = Ctrl { open: true, speaks: true };
            let ctrls = [UP, late];
            let slots = slotted(&ctrls, 5);
            assert_eq!(slots, [1], "a place, as it can still bring a message");
            assert_eq!(read(&ctrls, &slots, &[1], false), [1]);
            assert_eq!(read(&ctrls, &slots, &[], false), Vec::<usize>::new());
        }

        #[test]
        fn a_notification_reads_every_open_channel_and_never_a_closed_one() {
            let ctrls = [UP, STARTING, STOPPED, UP];
            let slots = slotted(&ctrls, 5);
            assert_eq!(read(&ctrls, &slots, &[], true), [0, 1, 3], "a death names no channel");
            assert_eq!(read(&[STOPPED], &[], &[0], true), Vec::<usize>::new());
            assert_eq!(slotted(&[STOPPED, Ctrl { open: false, speaks: true }], 5), vec![]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bringup::{Entry, Failed, Step, chain_at, failed_at_boot, next};
    use super::registry::{DERIVED, MAX_ROUTES, STARTING_ROOM, base, derived, derives, valid_name};

    /// **Only a Ready's endpoint is kept**: a refusal, or any other first message, keeps none of
    /// what it brought.
    #[test]
    fn only_a_readys_endpoint_is_kept() {
        use super::ready::kept;
        use librsproto::{OP_PING, OP_READY, RS_FLAG_ERROR, RS_FLAG_REPLY};
        assert_eq!(kept(OP_READY, 0), Some(0));
        assert_eq!(kept(OP_READY, RS_FLAG_REPLY), Some(0));
        assert_eq!(kept(OP_READY, RS_FLAG_ERROR), None);
        assert_eq!(kept(OP_READY, RS_FLAG_ERROR | RS_FLAG_REPLY), None);
        assert_eq!(kept(OP_PING, 0), None);
    }

    const S: Entry = Entry { server: true, critical: false };
    const C: Entry = Entry { server: true, critical: true };
    const N: Entry = Entry { server: false, critical: false };

    fn order(entries: &[Entry]) -> std::vec::Vec<Step> {
        let (mut started, mut chain, mut out) = (0, false, std::vec::Vec::new());
        loop {
            let step = next(entries, started, chain);
            out.push(step);
            match step {
                Step::Start(_) => started += 1,
                Step::LoginChain => chain = true,
                Step::Done => return out,
            }
        }
    }

    #[test]
    fn the_login_chain_starts_after_the_last_server_and_before_the_rest() {
        use Step::*;
        assert_eq!(order(&[C, S, S, N, N]), [Start(0), Start(1), Start(2), LoginChain, Start(3), Start(4), Done]);
        assert_eq!(chain_at(&[C, S, S, N, N]), 3);
        assert_eq!(order(&[S, N, S, N]), [Start(0), Start(1), Start(2), LoginChain, Start(3), Done]);
        // No servers at all: the chain first.
        assert_eq!(order(&[N, N]), [LoginChain, Start(0), Start(1), Done]);
        assert_eq!(order(&[]), [LoginChain, Done]);
        assert_eq!(order(&[S]), [Start(0), LoginChain, Done]);
    }

    #[test]
    fn an_admin_request_is_decided_by_the_service_it_names() {
        use super::services::{Action, Found, decide};
        use libkern::error::KError;
        use librsproto::services::{
            OP_SERVICES_RESTART as RESTART, OP_SERVICES_START as START, OP_SERVICES_STOP as STOP,
        };
        let found = |essential, running, restart_due| Some(Found { essential, running, restart_due, reached: true });
        let (plain_up, plain_down) = (found(false, true, false), found(false, false, false));
        let essential_up = found(true, true, false);
        assert_eq!(decide(START, plain_down), Ok(Action::Start));
        assert_eq!(decide(START, plain_up).map_err(|e| e.0), Err(KError::AlreadyExists));
        assert_eq!(decide(STOP, plain_up), Ok(Action::Stop));
        assert_eq!(decide(STOP, plain_down).map_err(|e| e.0), Err(KError::InvalidArgument));
        assert_eq!(decide(RESTART, plain_up), Ok(Action::StopThenStart));
        assert_eq!(decide(RESTART, plain_down), Ok(Action::Start), "a stopped one's restart starts it");
        // An essential service is refused a stop and a restart, not a start.
        for op in [STOP, RESTART] {
            assert_eq!(decide(op, essential_up).map_err(|e| e.0), Err(KError::NoAccess));
            assert_eq!(decide(op, found(true, false, false)).map_err(|e| e.0), Err(KError::NoAccess));
        }
        assert_eq!(decide(START, found(true, false, false)), Ok(Action::Start));
        // A stop during a backoff cancels the restart, where "not running" would let it run.
        let backing_off = found(false, false, true);
        assert_eq!(decide(STOP, backing_off), Ok(Action::CancelRestart));
        assert_eq!(decide(START, backing_off), Ok(Action::Start));
        assert_eq!(decide(RESTART, backing_off), Ok(Action::Start));
        assert_eq!(decide(STOP, found(true, false, true)).map_err(|e| e.0), Err(KError::NoAccess));
        assert_eq!(decide(STOP, None).map_err(|e| e.0), Err(KError::NotFound));
        assert_eq!(decide(0x1103, plain_up).map_err(|e| e.0), Err(KError::Unsupported));
    }

    /// **A start bring-up has not reached is refused**, where bring-up later spawned a second
    /// instance over the first's process handle and control channel.
    #[test]
    fn a_start_bring_up_has_not_reached_is_refused() {
        use super::services::{Action, Found, decide};
        use libkern::error::KError;
        use librsproto::services::{OP_SERVICES_RESTART as RESTART, OP_SERVICES_START as START};
        let ahead = Found { essential: false, running: false, restart_due: false, reached: false };
        for op in [START, RESTART] {
            assert_eq!(decide(op, Some(ahead)).map_err(|e| e.0), Err(KError::WouldBlock));
        }
        assert_eq!(decide(START, Some(Found { reached: true, ..ahead })), Ok(Action::Start));
        let essential = Found { essential: true, ..ahead };
        assert_eq!(decide(RESTART, Some(essential)).map_err(|e| e.0), Err(KError::NoAccess));
        assert_eq!(decide(START, Some(essential)).map_err(|e| e.0), Err(KError::WouldBlock));
        assert!(!super::bringup::reached(2, 2) && super::bringup::reached(2, 3));
    }

    #[test]
    fn a_state_is_told_from_how_a_service_last_ended() {
        use super::services::{State, state};
        assert_eq!(state(true, true, false, false, None), State::Starting);
        assert_eq!(state(true, false, true, false, Some(Some(1))), State::Running, "running is running");
        assert_eq!(state(true, false, false, false, None), State::Failed, "no Ready in time");
        assert_eq!(state(false, false, false, true, Some(Some(1))), State::Stopped, "asked to stop");
        assert_eq!(state(false, false, false, false, None), State::Stopped, "never started");
        assert_eq!(state(false, false, false, false, Some(Some(0))), State::Stopped, "finished cleanly");
        assert_eq!(state(false, false, false, false, Some(Some(-1))), State::Failed);
        let never_came = state(false, false, false, false, Some(None));
        assert_eq!(never_came, State::Failed, "a code that never came");
    }

    #[test]
    fn the_list_is_a_table_and_a_session_cannot_reach_the_admin_endpoint() {
        use super::services::{Asked, State, asked, table};
        let bytes = table(&[("tty-server", State::Running, 0), ("heartbeat", State::Failed, 3)]);
        let t = libstream::wire::Table::decode(&bytes).expect("a table");
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.rows[1][0], libstream::wire::Value::Str("heartbeat".into()));
        assert_eq!(t.rows[1][1], libstream::wire::Value::Str("failed".into()));
        assert_eq!(t.rows[1][2], libstream::wire::Value::Int(3));
        assert_eq!(asked(b"all.tsm", true), Asked::Table);
        assert_eq!(asked(b"admin-endpoint", false), Asked::AdminEndpoint);
        assert_eq!(asked(b"admin-endpoint", true), Asked::Unknown);
        assert_eq!(asked(b"power-endpoint", false), Asked::PowerEndpoint);
        assert_eq!(asked(b"power-endpoint", true), Asked::Unknown, "a session reaches no shutdown");
        assert_eq!(asked(b"", false), Asked::Unknown);
    }

    #[test]
    fn a_shutdown_stops_the_services_last_first() {
        use super::shutdown::next_to_stop;
        let running = [true, false, true, true, false];
        let mut order = std::vec::Vec::new();
        let mut below = running.len();
        while let Some(i) = next_to_stop(&running, below) {
            order.push(i);
            below = i;
        }
        assert_eq!(order, [3, 2, 0]);
        assert_eq!(next_to_stop(&[false, false], 2), None, "nothing running");
        assert_eq!(next_to_stop(&[], 0), None, "nothing declared");
        assert_eq!(next_to_stop(&[true], 0), None, "none below the first");
    }

    #[test]
    fn declarations_without_a_critical_server_are_unfit_to_boot_with() {
        use super::bringup::unfit;
        assert_eq!(unfit(&[C, S, N], false), None);
        assert_eq!(unfit(&[S, C], false), None, "critical anywhere counts");
        assert_eq!(unfit(&[], false), Some("no declaration could be read"));
        assert_eq!(unfit(&[S, S, N], false), Some("no declaration is critical"));
        assert_eq!(unfit(&[C, S], true), Some("a critical declaration could not be read"));
        assert_eq!(unfit(&[], true), Some("a critical declaration could not be read"));
    }

    #[test]
    fn only_a_critical_server_stops_the_boot() {
        assert_eq!(failed_at_boot(C), Failed::Emergency);
        assert_eq!(failed_at_boot(S), Failed::Continue);
    }

    #[test]
    fn a_derived_endpoint_is_bound_where_no_server_can_be() {
        assert_eq!(base("auth-service"), "/auth-service");
        assert!(valid_name(&"a".repeat(32)) && !valid_name(&"a".repeat(33)));
        for bad in ["", "Upper", "a b", "a/b", "a.b", ".."] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        assert_eq!(derived("device-mgr", "info-endpoint"), "/device-mgr.info-endpoint");
        for &(name, suffix) in DERIVED {
            assert!(valid_name(name), "{name}");
            let at = derived(name, suffix);
            assert!(!valid_name(&at[1..]), "{at} is a name a server could have");
            assert!(!suffix.contains('/') && !suffix.is_empty(), "{suffix}");
        }
        assert_eq!(derives("device-mgr").collect::<std::vec::Vec<_>>(), ["info-endpoint"]);
        assert_eq!(derives("storage-service").collect::<std::vec::Vec<_>>(), ["session-endpoint"]);
        assert_eq!(derives("netstack").collect::<std::vec::Vec<_>>(), ["session-endpoint"]);
        assert_eq!(derives("tty-server").count(), 0);
    }

    #[test]
    fn the_routes_and_a_starting_server_fit_one_wait() {
        let used = 1 + MAX_ROUTES + crate::services::SLOTS + STARTING_ROOM;
        assert!(used <= libkern::abi::MAX_WAIT_HANDLES);
        const { assert!(STARTING_ROOM >= 1) };
        // The release image's servers, and their derived endpoints, with room for one more: a test
        // image declares more, and `test-qemu` fails on a server `service-mgr` has no route for.
        assert!(10 + DERIVED.len() < MAX_ROUTES);
    }
}
