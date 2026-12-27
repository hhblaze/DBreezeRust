pub(crate) fn year_start(year: u64) -> u64 {
    let y = year - 1;
    365 * y + y / 4 - y / 100 + y / 400
}
pub(crate) fn months(year: u64) -> [u64; 12] {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    [31, 28 + leap as u64, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}
pub(crate) fn date(days: u64) -> (u64, u64, u64) {
    let mut lo = 1;
    let mut hi = 10000;
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if year_start(mid) <= days {
            lo = mid
        } else {
            hi = mid
        }
    }
    let mut remaining = days - year_start(lo);
    let mut month = 1;
    for m in months(lo) {
        if remaining < m {
            break;
        }
        remaining -= m;
        month += 1;
    }
    (lo, month, remaining + 1)
}
