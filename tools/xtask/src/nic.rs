//! `test-qemu`'s NICs: two on QEMU's user network, and their links set as boot-probe asks.

use crate::*;

/// What boot-probe's line asking for a NIC's link says after its MAC, then `down` or `up`
/// (`bootprobe/net.rs`'s `LINK_ASK`).
const LINK_ASK: &str = " asks for its link ";

/// The MACs [`gate_nics`] gives, but their last digit, the NIC's number.
const GATE_MAC: &str = "52:54:00:4e:58:0";

/// **The machine's two NICs**, each on a `user` network of its own, `nic1` and `nic2`: an `e1000e`
/// where QEMU's default NIC sits, over MSI, and an `e1000`, over INTx, at the addresses boot-probe
/// exchanges frames on (`bootprobe/net.rs`). Their slots are given, so the xHCI keeps `00:03.0`. The
/// first forwards a host port to the guest's listener ([`forward`]): `bootprobe/sockets.rs`.
pub(crate) fn gate_nics(cmd: &mut Command) -> R<()> {
    crate::qemu::require_user_network()?;
    for (i, model, slot) in [(1, "e1000e", "02.0"), (2, "e1000", "04.0")] {
        let forward = if i == 1 { format!(",{}", forward()) } else { String::new() };
        cmd.arg("-netdev").arg(format!("user,id=nic{i}{forward}"));
        cmd.arg("-device").arg(format!("{model},netdev=nic{i},mac={GATE_MAC}{i},addr={slot}"));
    }
    Ok(())
}

/// **The NICs' links, set as boot-probe asks**: each whole line asking for one's link `down` or
/// `up` answered once, in order, by `set_link` on its network. **QEMU serves one QMP client**: the
/// hot-plug's connection is used while it holds one, else one made for the answer and let go.
#[derive(Default)]
pub(crate) struct LinkFlaps {
    answered: usize,
    /// Why a link could not be set, reported after the run rather than ending it unexplained.
    failed: Option<String>,
}

impl LinkFlaps {
    /// Answer what boot-probe has asked so far, over `held` or `sock`. A failure is kept for
    /// [`check_link_flaps`].
    pub(crate) fn step(&mut self, transcript: &[u8], sock: &Path, held: &mut Option<Qmp>) {
        if self.failed.is_none()
            && let Err(e) = self.answer(transcript, sock, held)
        {
            self.failed = Some(e.to_string());
        }
    }

    /// Why a link could not be set, if one could not.
    pub(crate) fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    fn answer(&mut self, transcript: &[u8], sock: &Path, held: &mut Option<Qmp>) -> R<()> {
        let text = String::from_utf8_lossy(transcript);
        let whole = &text[..text.rfind('\n').map_or(0, |at| at + 1)];
        let asks: Vec<(&str, &str)> = whole.lines().filter_map(|l| l.split_once(LINK_ASK)).collect();
        for &(who, want) in asks.iter().skip(self.answered) {
            let nic = who.rsplit_once(GATE_MAC).map(|(_, n)| n).filter(|n| matches!(*n, "1" | "2"));
            let nic = nic.ok_or_else(|| format!("a link asked for no NIC of the gate's: {who:?}"))?;
            let up = match want.trim_end() {
                "down" => false,
                "up" => true,
                other => return Err(format!("a link asked to be {other:?}").into()),
            };
            let mut own = None;
            let qmp = match held {
                Some(qmp) => qmp,
                None => own.insert(Qmp::connect(sock)?),
            };
            qmp.execute(&format!(r#"{{"execute":"set_link","arguments":{{"name":"nic{nic}","up":{up}}}}}"#))?;
            self.answered += 1;
        }
        Ok(())
    }
}

/// **Each NIC's link was taken down and brought back when boot-probe asked**: four answers.
pub(crate) fn check_link_flaps(flaps: &LinkFlaps) -> R<()> {
    if let Some(why) = flaps.failed() {
        return Err(format!("a NIC's link could not be set: {why}").into());
    }
    if flaps.answered != 4 {
        return Err(
            format!("boot-probe asked for {} link changes, not a down and an up for each NIC", flaps.answered).into()
        );
    }
    println!("xtask: each NIC's link was taken down and brought back as boot-probe asked ✓");
    Ok(())
}
