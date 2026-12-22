pub fn format_bytes(value: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    let mib = value as f64 / MIB;
    if mib >= 1024.0 {
        format!("{:.1} GiB", mib / 1024.0)
    } else {
        format!("{mib:.1} MiB")
    }
}

#[cfg(test)]
mod tests {
    use super::format_bytes;

    #[test]
    fn switches_unit_at_one_gib() {
        assert_eq!(format_bytes(0), "0.0 MiB");
        assert_eq!(format_bytes(512 * 1024), "0.5 MiB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.0 GiB");
    }
}
