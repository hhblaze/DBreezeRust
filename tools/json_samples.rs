use dbreeze::{
    Result,
    utils::biser::{DateTimeStyle, JsonSettings, JsonStringStyle},
};
use std::{cell::Cell, io::Write, rc::Rc};
pub fn values() -> impl Iterator<Item = u64> {
    let mut state = 17_u64;
    let edges = (0..64).flat_map(|i| {
        let x = 1_u64 << i;
        [x - 1, x, x + 1, !x, x.wrapping_neg()]
    });
    [
        0,
        1,
        2,
        63,
        64,
        127,
        128,
        255,
        256,
        0xd800,
        0xfffd,
        0x7f800000,
        0xff800000,
        0x7fc00000,
        0x80000000,
        0x7ff0000000000000,
        0xfff0000000000000,
        0x7ff8000000000000,
        0x8000000000000000,
        u64::MAX,
        3155378975999999999,
        621355967999999999,
        621355968000000000,
        621355968000000001,
    ]
    .into_iter()
    .chain(edges)
    .chain((0..4096).map(move |_| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        state
    }))
}
#[derive(Default)]
pub struct Group {
    count: u32,
    data: Vec<u8>,
}
impl Group {
    pub fn record(&mut self, bytes: &[u8]) {
        self.count += 1;
        self.data
            .extend(i16::try_from(bytes.len()).unwrap().to_le_bytes());
        self.data.extend_from_slice(bytes);
    }
    pub fn flush(&mut self, out: &mut impl Write, name: &str) -> Result<()> {
        writeln!(out, "{name}\t{}\t{}", self.count, self.data.len())?;
        out.write_all(&self.data)?;
        self.count = 0;
        self.data.clear();
        Ok(())
    }
}
pub fn settings(i: usize) -> Rc<Cell<JsonSettings>> {
    Rc::new(Cell::new(JsonSettings {
        date_format: [
            DateTimeStyle::Default,
            DateTimeStyle::Iso,
            DateTimeStyle::EpochTime,
            DateTimeStyle::Javascript,
        ][i % 4],
        json_string_format: [JsonStringStyle::Default, JsonStringStyle::Prettify][(i / 4) % 2],
    }))
}
