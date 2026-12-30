//! Sans-I/O token-bucket rate limiter for KiB/s bandwidth throttling.

/// Deterministic token-bucket rate limiter (`max_kbps == 0` means unlimited).
#[derive(Debug, Clone)]
pub struct RateLimiter {
    bytes_per_sec: u64,
    burst_bytes: u64,
    tokens_bytes: f64,
    last_refill_ms: u64,
}

impl RateLimiter {
    /// Creates a new limiter capped at `max_kbps` KiB/s (`0` disables throttling).
    #[must_use]
    pub fn new(max_kbps: u32, now_ms: u64) -> Self {
        let bytes_per_sec = u64::from(max_kbps).saturating_mul(1024);
        let burst_bytes = bytes_per_sec.max(16 * 1024);
        Self {
            bytes_per_sec,
            burst_bytes,
            tokens_bytes: burst_bytes as f64,
            last_refill_ms: now_ms,
        }
    }

    /// Consumes `bytes` at `now_ms`. Returns the number of milliseconds the caller
    /// should wait before sending the next chunk (`0` if within budget).
    pub fn consume(&mut self, bytes: u64, now_ms: u64) -> u64 {
        if self.bytes_per_sec == 0 {
            return 0;
        }
        let elapsed_ms = now_ms.saturating_sub(self.last_refill_ms);
        self.last_refill_ms = now_ms;

        let refilled = (elapsed_ms as f64 / 1000.0) * (self.bytes_per_sec as f64);
        self.tokens_bytes = (self.tokens_bytes + refilled).min(self.burst_bytes as f64);
        self.tokens_bytes -= bytes as f64;

        if self.tokens_bytes >= 0.0 {
            0
        } else {
            let deficit = -self.tokens_bytes;
            let wait_s = deficit / (self.bytes_per_sec as f64);
            (wait_s * 1000.0).ceil() as u64
        }
    }
}
