//! Sizes in sentences, written exactly as the window writes them (`bytes()` in `renderer/js/lib/format.js`): steps of
//! 1024, three figures. One table (`tests/fixtures/sizes.json`) holds both to the same answers.

const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// `n` divided by `unit`, with `places` decimals, half rounded up (as JavaScript's `toFixed` does), in whole numbers so
/// that nothing is lost on the way. The first value is the number without its point.
fn rounded(n: u64, unit: u128, places: u32) -> (u128, String) {
    let ten = 10u128.pow(places);
    let v = (u128::from(n) * ten * 2 + unit) / (unit * 2);
    (v, if places == 0 { v.to_string() } else { format!("{}.{:0w$}", v / ten, v % ten, w = places as usize) })
}

/// "231 GB", "1.82 TB", "546 MB".
pub fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut i = 1;
    let mut unit = 1024u128;
    while u128::from(n) >= unit * 1024 && i < UNITS.len() - 1 {
        unit *= 1024;
        i += 1;
    }
    // Three figures: two decimals under ten, one under a hundred.
    let written = |unit: u128| rounded(n, unit, if u128::from(n) < unit * 10 { 2 } else if u128::from(n) < unit * 100 { 1 } else { 0 });
    let (v, mut text) = written(unit);
    // 1023.6 MB would round to "1024 MB": that is 1.00 GB.
    if i < UNITS.len() - 1 && u128::from(n) >= unit * 100 && v >= 1024 {
        i += 1;
        text = written(unit * 1024).1;
    }
    format!("{text} {}", UNITS[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_in_a_sentence_reads_as_it_does_in_the_window() {
        let table: Vec<(u64, String)> = serde_json::from_str(include_str!("../tests/fixtures/sizes.json")).unwrap();
        assert!(table.len() > 30);
        for (n, want) in table {
            assert_eq!(bytes(n), want, "{n}");
        }
        assert_eq!(bytes(u64::MAX), "16777216 TB");
    }
}
