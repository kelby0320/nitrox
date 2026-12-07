use super::*;
use alloc::vec;

const T: Kind = Kind::Typed;
const B: Kind = Kind::Bytes;

fn k(stdin: Kind, stdout: Kind) -> Kinds {
    Kinds { stdin, stdout, stderr: stdout, as_program: false }
}

#[test]
fn an_adapter_goes_where_two_kinds_meet_and_nowhere_else() {
    use Step::{Asked, Lines, Text};
    assert_eq!(place(&[k(T, T), k(T, T)]), vec![Asked(0), Asked(1)]);
    assert_eq!(place(&[k(B, B), k(B, B)]), vec![Asked(0), Asked(1)], "bytes to bytes, a direct pipe");
    assert_eq!(place(&[k(B, B), k(T, T)]), vec![Asked(0), Lines, Asked(1)]);
    assert_eq!(place(&[k(T, T), k(B, B)]), vec![Asked(0), Text, Asked(1)]);
    assert_eq!(place(&[k(T, T), k(B, B), k(B, B), k(T, T)]), vec![Asked(0), Text, Asked(1), Asked(2), Lines, Asked(3)]);
    assert_eq!(place(&[k(B, T), k(T, B)]), vec![Asked(0), Asked(1)], "each reads what the one before writes");
    assert_eq!(place(&[k(B, B)]), vec![Asked(0)], "the shell's own ends are the host's");
    assert_eq!(place(&[]), vec![]);
}

#[test]
fn each_adapter_reads_what_it_follows_and_writes_what_it_precedes() {
    for (step, before, after) in [(Step::Lines, B, T), (Step::Text, T, B)] {
        let (_, kinds) = step.adapter().unwrap();
        assert_eq!((kinds.stdin, kinds.stdout, kinds.stderr), (before, after, T), "{step:?}");
        assert_eq!(place(&[k(T, before), kinds, k(after, T)]), vec![Step::Asked(0), Step::Asked(1), Step::Asked(2)]);
    }
    assert_eq!(Step::Asked(0).adapter(), None);
}

#[test]
fn each_senders_bytes_are_its_own_lines() {
    let (mut plain, mut lines) = (PlainLines::default(), Vec::new());
    let mut say = |l: String| lines.push(l);
    plain.push(7, b"thread 'main' pan", &mut say);
    plain.push(9, b"other: half", &mut say);
    plain.push(7, b"icked\nnext", &mut say);
    plain.push(9, b" a line\n", &mut say);
    plain.finish(&mut say);
    assert_eq!(lines, ["thread 'main' panicked", "other: half a line", "next"]);
}
