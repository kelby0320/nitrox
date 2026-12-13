use super::*;

/// **What the login supervisors are handed**, in order. `fs` and `profile` are `init`'s servers'
/// own endpoints, couriered: this manager uses neither. Every other is a **route**, so a
/// restarted server is reached again from every session. `None` for one this boot lacks; a set
/// no supervisor took closes as it drops, as this manager never exits and would hold it for good.
#[derive(Default)]
pub(crate) struct ChainEndpoints {
    pub(crate) fs: Option<Endpoint>,
    pub(crate) profile: Option<Endpoint>,
    pub(crate) tty: Option<Endpoint>,
    /// The compositor's, which only the graphical column takes.
    pub(crate) draw: Option<Endpoint>,
    pub(crate) clip: Option<Endpoint>,
    pub(crate) views: Option<Endpoint>,
    pub(crate) devices: Option<Endpoint>,
    pub(crate) storage: Option<Endpoint>,
    /// The session endpoint for `/svc/services`: the table, and no admin.
    pub(crate) services: Option<Endpoint>,
    /// `netstack`'s session endpoint: connecting out, and no listener.
    pub(crate) net: Option<Endpoint>,
}

/// A copy of `h` to hand on, or `None`.
pub(crate) fn dup_endpoint(h: Option<&Endpoint>) -> Option<Endpoint> {
    h?.duplicate(Rights::TRANSFER | Rights::DUPLICATE).ok()
}

impl ChainEndpoints {
    /// **The routes a session binds**, each `route(server, through)`: a server's, or one it derives.
    pub(crate) fn routes(mut route: impl FnMut(&str, Option<&'static str>) -> Option<Endpoint>) -> ChainEndpoints {
        ChainEndpoints {
            tty: route("tty-server", None),
            draw: route("compositor", None),
            clip: route("clipboard-server", None),
            views: route("view-broker", None),
            devices: route("device-mgr", Some("info-endpoint")),
            storage: route("storage-service", Some("session-endpoint")),
            net: route("netstack", Some("session-endpoint")),
            ..ChainEndpoints::default()
        }
    }

    /// The handle a supervisor receives as `name`, taken.
    fn take(&mut self, name: &str) -> Option<Endpoint> {
        match name {
            "fs" => self.fs.take(),
            "profile" => self.profile.take(),
            "tty" => self.tty.take(),
            "draw" => self.draw.take(),
            "clipboard" => self.clip.take(),
            "views" => self.views.take(),
            "devices" => self.devices.take(),
            "storage" => self.storage.take(),
            "services" => self.services.take(),
            "net" => self.net.take(),
            _ => None,
        }
    }

    fn duplicate(&self) -> ChainEndpoints {
        ChainEndpoints {
            fs: dup_endpoint(self.fs.as_ref()),
            profile: dup_endpoint(self.profile.as_ref()),
            tty: dup_endpoint(self.tty.as_ref()),
            draw: None,
            clip: dup_endpoint(self.clip.as_ref()),
            views: dup_endpoint(self.views.as_ref()),
            devices: dup_endpoint(self.devices.as_ref()),
            storage: dup_endpoint(self.storage.as_ref()),
            services: dup_endpoint(self.services.as_ref()),
            net: dup_endpoint(self.net.as_ref()),
        }
    }
}

/// Bring up the login chain: `session-mgr`, then `desktop-session-mgr`, each handed its
/// endpoints over its control channel. **The serial set is duplicated before it is sent**, since
/// `send_handle` moves: a failure here then costs the graphical login, not both.
pub(crate) fn bring_up_login_chain(root: &Handle<Namespace, NsReadOnly>, chain: ChainEndpoints) -> [Supervisor; 2] {
    let mut supervisors = [None, None];
    if chain.fs.is_none() {
        log::write(b"service-mgr: no fs endpoint; skipping login chain\n");
        return supervisors;
    }
    if chain.profile.is_none() {
        log::write(b"service-mgr: no profile endpoint; sessions will have no /bin\n");
    }
    let mut serial = chain;
    let draw = serial.draw.take();
    let mut desktop = serial.duplicate();
    desktop.draw = draw;
    let Some((sess_h, sess_ctrl)) = spawn_supervisor(root, "/bin/session-mgr") else {
        log::write(b"service-mgr: session-mgr spawn FAIL\n");
        return supervisors;
    };
    // **Positional**: a reorder silently makes a session bind its home to the profile server.
    for name in handoff::SERIAL {
        send_handle(&sess_ctrl, serial.take(name));
    }
    // Kept, not closed: shutdown asks the supervisors to end their sessions.
    supervisors[0] = Some((sess_h, sess_ctrl));
    supervisors[1] = bring_up_desktop_session(root, desktop);
    if supervisors[1].is_none() {
        log::write(b"service-mgr: no graphical login (serial login is unaffected)\n");
    }
    log::write(b"service-mgr: login chain up (auth-service + session-mgr)\n");
    supervisors
}

/// A login supervisor's process and control channel, kept for a shutdown.
pub(crate) type Supervisor = Option<(Handle<Process, Only>, Endpoint)>;

fn bring_up_desktop_session(root: &Handle<Namespace, NsReadOnly>, mut set: ChainEndpoints) -> Supervisor {
    set.fs.as_ref()?;
    let Some((h, ctrl)) = spawn_supervisor(root, "/bin/desktop-session-mgr") else {
        log::write(b"service-mgr: desktop-session-mgr spawn FAIL\n");
        return None;
    };
    for name in handoff::DESKTOP {
        send_handle(&ctrl, set.take(name));
    }
    Some((h, ctrl))
}

impl Mgr {
    /// What service `i` is handed after its clock node: a copy of the profile server's endpoint if
    /// it declares `profile`, then a route to each server its `routes` names.
    pub(crate) fn handed(&mut self, i: usize) -> Vec<Option<Endpoint>> {
        let named = self.svcs[i].decl.routes.clone();
        let mut handed = Vec::new();
        if self.svcs[i].decl.profile {
            handed.push(dup_endpoint(self.profile_endpoint.as_ref()));
        }
        handed.extend(named.iter().map(|n| self.route_copy(n, None)));
        handed
    }
}
