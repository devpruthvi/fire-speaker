//! Peak level metering for the `monitor` command and the stream status line.

/// Peak level in dBFS; silence reads as -inf.
pub fn dbfs(peak: f32) -> f32 {
    20.0 * peak.max(f32::MIN_POSITIVE).log10()
}

/// A text bar for `db` between -60 and 0 dBFS.
pub fn bar(db: f32, width: usize) -> String {
    let filled = (((db + 60.0) / 60.0).clamp(0.0, 1.0) * width as f32).round() as usize;
    format!("{}{}", "#".repeat(filled), "-".repeat(width - filled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_scale_is_zero_db() {
        assert!(dbfs(1.0).abs() < 1e-6);
        assert!((dbfs(0.5) + 6.02).abs() < 0.01);
    }

    #[test]
    fn bar_clamps() {
        assert_eq!(bar(0.0, 10), "##########");
        assert_eq!(bar(-30.0, 10), "#####-----");
        assert_eq!(bar(-200.0, 4), "----");
    }
}
