//! Writes the 6 MiB table the program carries in its image: words a function of their place, so a
//! page loaded where another belongs shows.

fn main() {
    let words = (6usize << 20) / 8;
    let mut table = Vec::with_capacity(words * 8);
    for i in 0..words {
        table.extend_from_slice(&word(i).to_le_bytes());
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::write(out.join("table.bin"), table).expect("the table written");
}

fn word(i: usize) -> u64 {
    (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5_A5A5
}
