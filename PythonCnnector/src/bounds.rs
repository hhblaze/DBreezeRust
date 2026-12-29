//! Intersect a directional scan with a byte prefix before opening the iterator.
use dbreeze::Scan;
use std::io::Result;

type Edge = (Vec<u8>, bool);
pub type Limits = (Option<Edge>, Option<Edge>, Option<Vec<u8>>);

fn successor(mut key: Vec<u8>) -> Option<Vec<u8>> {
    while let Some(last) = key.pop() {
        if last != u8::MAX {
            key.push(last + 1);
            return Some(key);
        }
    }
    None
}

pub fn scan(backward: bool, (mut start, mut stop, prefix): Limits) -> Result<Option<Scan>> {
    let mut scan = Scan::default().pin_snapshot().eager();
    if backward {
        scan = scan.backward();
    }
    let (low, high) = if backward {
        (&mut stop, &mut start)
    } else {
        (&mut start, &mut stop)
    };
    if let Some(prefix) = prefix {
        if prefix.is_empty() {
            return Ok(None);
        }
        if low.is_none() && high.is_none() {
            return scan.prefix(prefix).map(Some);
        }
        // Prefix is [prefix, successor). Retain an exclusive lower edge on a tie.
        if low.as_ref().is_none_or(|(key, _)| key < &prefix) {
            *low = Some((prefix.clone(), true));
        }
        if let Some(end) = successor(prefix)
            && high.as_ref().is_none_or(|(key, _)| key >= &end)
        {
            *high = Some((end, false));
        }
    }
    if let (Some((a, ai)), Some((b, bi))) = (low.as_ref(), high.as_ref())
        && (a > b || (a == b && !(*ai && *bi)))
    {
        return Ok(None);
    }
    if let Some((key, inclusive)) = start {
        scan = scan.start(key, inclusive)?;
    }
    if let Some((key, inclusive)) = stop {
        scan = scan.stop(key, inclusive)?;
    }
    Ok(Some(scan))
}
