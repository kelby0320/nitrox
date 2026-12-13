//! graviola's CPU features, asked before any TLS rather than met as its panic or an invalid opcode.

/// The six graviola asserts, and BMI2, whose `mulx` its P-256 code runs without asking.
pub const NEEDED: [&str; 7] = ["aes", "pclmulqdq", "bmi1", "bmi2", "adx", "avx", "avx2"];

/// Those of [`NEEDED`] that `has` says this CPU lacks.
pub fn missing(has: impl Fn(&str) -> bool) -> Vec<&'static str> {
    NEEDED.into_iter().filter(|feature| !has(feature)).collect()
}

/// Whether this CPU has `feature`, one of [`NEEDED`]; any other name is not had.
#[cfg(target_arch = "x86_64")]
pub fn detected(feature: &str) -> bool {
    match feature {
        "aes" => std::arch::is_x86_feature_detected!("aes"),
        "pclmulqdq" => std::arch::is_x86_feature_detected!("pclmulqdq"),
        "bmi1" => std::arch::is_x86_feature_detected!("bmi1"),
        "bmi2" => std::arch::is_x86_feature_detected!("bmi2"),
        "adx" => std::arch::is_x86_feature_detected!("adx"),
        "avx" => std::arch::is_x86_feature_detected!("avx"),
        "avx2" => std::arch::is_x86_feature_detected!("avx2"),
        _ => false,
    }
}

/// Elsewhere graviola asks after its own.
#[cfg(not(target_arch = "x86_64"))]
pub fn detected(_feature: &str) -> bool {
    true
}
