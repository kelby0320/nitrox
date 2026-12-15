//! **Each socket's channel watched** (`libos::watch`), its key its slot and the slot's generation, so
//! a `Ready` for a channel the slot has since let go is known stale.

use libos::Notice;

/// The key a watch on slot `slot`'s channel carries, the slot's generation `generation`.
pub fn key(slot: usize, generation: u32) -> u64 {
    u64::from(generation) << 32 | slot as u64
}

/// **Mark the sockets `notice` asks for**: a `Ready`'s, if its key names the slot's generation now;
/// every one on a drop, which leaves no `Ready` to trust. Whether it was a drop.
pub fn mark(notice: Notice, generations: &[u32], asked: &mut [bool]) -> bool {
    match notice {
        Notice::Ready(key) => {
            let (slot, generation) = ((key & u64::from(u32::MAX)) as usize, (key >> 32) as u32);
            if generations.get(slot) == Some(&generation) {
                asked[slot] = true;
            }
            false
        }
        Notice::Dropped(_) => {
            asked.fill(true);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ready_marks_its_socket_and_a_stale_generation_none() {
        let (generations, mut asked) = ([0, 7, 3], [false; 3]);
        assert!(!mark(Notice::Ready(key(1, 7)), &generations, &mut asked));
        assert_eq!(asked, [false, true, false]);
        mark(Notice::Ready(key(2, 2)), &generations, &mut asked);
        mark(Notice::Ready(key(9, 0)), &generations, &mut asked);
        assert_eq!(asked, [false, true, false], "an earlier channel's, and a slot past the last");
    }

    #[test]
    fn a_drop_marks_every_socket_and_anything_else_none() {
        let (generations, mut asked) = ([0; 3], [false; 3]);
        assert!(!mark(Notice::Stop, &generations, &mut asked));
        assert_eq!(asked, [false; 3]);
        assert!(mark(Notice::Dropped(4), &generations, &mut asked));
        assert_eq!(asked, [true; 3]);
    }
}
