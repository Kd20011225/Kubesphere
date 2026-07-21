//! Minimal Kubernetes `resource.Quantity` parsing for the namespace usage
//! view. Only what the usage aggregation needs: CPU to millicores, memory to
//! bytes. Values are summed from live pod specs — never fabricated.

/// Parse a CPU quantity ("250m", "1", "0.5") into millicores.
pub fn cpu_to_millicores(q: &str) -> Option<i64> {
    let q = q.trim();
    if let Some(milli) = q.strip_suffix('m') {
        return milli.parse::<i64>().ok();
    }
    if let Some(micro) = q.strip_suffix('u') {
        return micro.parse::<i64>().ok().map(|v| v / 1000);
    }
    if let Some(nano) = q.strip_suffix('n') {
        return nano.parse::<i64>().ok().map(|v| v / 1_000_000);
    }
    q.parse::<f64>().ok().map(|v| (v * 1000.0) as i64)
}

/// Parse a memory quantity ("128Mi", "1Gi", "1024", "500M") into bytes.
pub fn memory_to_bytes(q: &str) -> Option<i64> {
    let q = q.trim();
    let (digits, multiplier) = if let Some(v) = q.strip_suffix("Ki") {
        (v, 1_024i64)
    } else if let Some(v) = q.strip_suffix("Mi") {
        (v, 1_024i64.pow(2))
    } else if let Some(v) = q.strip_suffix("Gi") {
        (v, 1_024i64.pow(3))
    } else if let Some(v) = q.strip_suffix("Ti") {
        (v, 1_024i64.pow(4))
    } else if let Some(v) = q.strip_suffix('k') {
        (v, 1_000i64)
    } else if let Some(v) = q.strip_suffix('M') {
        (v, 1_000i64.pow(2))
    } else if let Some(v) = q.strip_suffix('G') {
        (v, 1_000i64.pow(3))
    } else if let Some(v) = q.strip_suffix('T') {
        (v, 1_000i64.pow(4))
    } else {
        (q, 1i64)
    };
    digits.parse::<i64>().ok()?.checked_mul(multiplier)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_quantities() {
        assert_eq!(cpu_to_millicores("250m"), Some(250));
        assert_eq!(cpu_to_millicores("1"), Some(1000));
        assert_eq!(cpu_to_millicores("0.5"), Some(500));
        assert_eq!(cpu_to_millicores("2"), Some(2000));
        assert_eq!(cpu_to_millicores("bogus"), None);
    }

    #[test]
    fn memory_quantities() {
        assert_eq!(memory_to_bytes("128Mi"), Some(128 * 1_024 * 1_024));
        assert_eq!(memory_to_bytes("1Gi"), Some(1_024i64.pow(3)));
        assert_eq!(memory_to_bytes("1024"), Some(1024));
        assert_eq!(memory_to_bytes("500M"), Some(500_000_000));
        assert_eq!(memory_to_bytes("bogus"), None);
    }
}
