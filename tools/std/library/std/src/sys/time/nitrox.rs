//! `Instant` on the monotonic clock, which nothing sets, in nanoseconds since boot. `SystemTime` is
//! `unsupported`'s until the wall clock's arm.

use crate::time::Duration;

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct Instant(Duration);

impl Instant {
    pub fn now() -> Instant {
        match libos::time::now() {
            Ok(ns) => Instant(Duration::from_nanos(ns)),
            Err(e) => rtabort!("the monotonic clock could not be read: {e:?}"),
        }
    }

    pub fn checked_sub_instant(&self, other: &Instant) -> Option<Duration> {
        self.0.checked_sub(other.0)
    }

    pub fn checked_add_duration(&self, other: &Duration) -> Option<Instant> {
        Some(Instant(self.0.checked_add(*other)?))
    }

    pub fn checked_sub_duration(&self, other: &Duration) -> Option<Instant> {
        Some(Instant(self.0.checked_sub(*other)?))
    }
}
