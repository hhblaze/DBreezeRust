use dbreeze::{
    Result,
    utils::{
        FieldError,
        compression::{gzip_compress_net8, gzip_decompress_net8},
    },
};
use std::io::{self, Read, Write};
fn integer(reader: &mut impl Read) -> Result<i32> {
    let mut n = [0; 4];
    reader.read_exact(&mut n)?;
    Ok(i32::from_le_bytes(n))
}
fn main() -> Result<()> {
    let mut input = io::stdin().lock();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for _ in 0..integer(&mut input)? {
        let mut flag = [0u8; 1];
        input.read_exact(&mut flag)?;
        let len = integer(&mut input)?;
        let mut bytes = vec![0; len.max(0) as usize];
        input.read_exact(&mut bytes)?;
        let data = (len >= 0).then_some(bytes.as_slice());
        let result = if flag[0] == 0 {
            gzip_compress_net8(data).map(Some)
        } else {
            gzip_decompress_net8(data, 8 * 1024 * 1024)
        };
        let tag = match &result {
            Ok(Some(data)) => data.len() as i32,
            Ok(None) => -1,
            Err(e) => match FieldError::from_io(e) {
                Some(FieldError::NullReference) => -2,
                Some(FieldError::ArgumentNull) => -3,
                _ if e.kind() == io::ErrorKind::InvalidData => -4,
                _ => panic!("unexpected GZip failure {e}"),
            },
        };
        out.write_all(&tag.to_le_bytes())?;
        if let Ok(Some(data)) = result {
            out.write_all(&data)?;
        }
    }
    out.flush()
}
