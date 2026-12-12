//! **The grants an endpoint makes**: one resolved at first need and held for the boot, bound as a
//! direct handle, whose holder the service behind it answers; and `net-listen`'s route.

use super::*;
use libos::Msg;

/// Where `net-listen` binds `netstack`'s route in a view: in place of the session's endpoint.
pub(crate) const NET_GRANT: &str = "/dev/net";

impl Broker {
    /// **An endpoint grant**: what it is resolved from, where it is bound, and why it is refused
    /// when it is not there.
    /// - `storage`: the service answers every request on a session opened at the binding, so
    ///   holding it is the authority;
    /// - `services`: as for storage, bar an essential service's stop, which `service-mgr` refuses;
    /// - `power`: a session opened there takes `Shutdown` and nothing else;
    /// - `logs`: any resolve there opens a read session.
    pub(crate) fn endpoint_grant(
        &mut self,
        g: Grant,
        view_ns: &Handle<Namespace, NsMutable>,
    ) -> Result<(), &'static str> {
        let (slot, from, at, refused) = match g {
            Grant::Storage => {
                (&mut self.storage.endpoint, STORAGE_ADMIN, STORAGE_GRANT, "the storage service is not there to grant")
            }
            Grant::Services => (
                &mut self.services_admin,
                SERVICES_ADMIN,
                SERVICES_GRANT,
                "service-mgr's admin endpoint is not there to grant",
            ),
            Grant::Power => {
                (&mut self.power, POWER_ENDPOINT, POWER_GRANT, "service-mgr's power endpoint is not there to grant")
            }
            Grant::Logs => (
                &mut self.logs,
                LOG_READ_ENDPOINT,
                LOGS_GRANT,
                "the logging service's read endpoint is not there to grant",
            ),
            _ => return Err("not an endpoint grant"),
        };
        if bind_endpoint_at(&self.root_ns, slot, from, view_ns, at) { Ok(()) } else { Err(refused) }
    }

    /// **`net-listen`**: the route bound as a server, so every path under it reaches `netstack`
    /// whole, through a restart too.
    pub(crate) fn net_listen(&self, view_ns: &Handle<Namespace, NsMutable>) -> Result<(), &'static str> {
        let Some(net) = &self.net else { return Err("service-mgr handed no route to netstack to grant") };
        if grant(view_ns, NET_GRANT, || view_ns.bind_server(NET_GRANT, net.as_ref(), "")) {
            Ok(())
        } else {
            Err("netstack's route could not be bound")
        }
    }
}

/// `netstack`'s route, which `service-mgr` hands on after the clock; `None` for a boot without one.
pub(crate) fn receive_route(control: Option<&Ch>) -> Option<Ch> {
    let control = control?;
    let mut set = WaitSet::<1>::new();
    let came = Deadline::after(view_broker::clock::RECEIVE_NS)
        .is_ok_and(|d| set.add(control).and_then(|_| set.wait(d)).is_ok_and(|s| !s.is_empty()));
    let route = came.then(|| control.recv(&mut Msg::new()).ok()?.take(0)).flatten();
    if route.is_none() {
        log::write(b"view-broker: no route to netstack from service-mgr -- net-listen is refused\n");
    }
    route
}
