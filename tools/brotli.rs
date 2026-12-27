use dbreeze::{
    Result,
    utils::{CompressionBrotli as B, CompressionLevel::*},
};
use std::{fs, io::Cursor, path::Path};
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let writing = args[1] == "write";
    let p = Path::new(&args[2]);
    fs::create_dir_all(p)?;
    let data = [
        vec![],
        vec![0],
        vec![255, 1, 1, 2, 255],
        "Москва Straße 東京 🐝\0\n".as_bytes().to_vec(),
        vec![42; 131073],
        (0u32..200003)
            .map(|n| ((n.wrapping_mul(n) >> 3) ^ n ^ (n >> 8)) as u8)
            .collect(),
    ];
    use dbreeze::utils::compression::{gzip, gzip_decompress};
    for i in 0..=data.len() {
        let path = p.join(format!("{i}.gz"));
        if writing {
            let encoded = if i < data.len() {
                gzip(&data[i])?
            } else {
                let mut stream = Vec::new();
                for part in &data {
                    stream.extend(gzip(part)?);
                }
                stream
            };
            fs::write(path, encoded)?;
        } else {
            let expected = data.get(i).cloned().unwrap_or_else(|| data.concat());
            let bytes = fs::read(&path)?;
            let decoded = gzip_decompress(&bytes, expected.len())?;
            assert!(
                decoded == (!expected.is_empty()).then_some(expected),
                "GZip mismatch {path:?}"
            );
        }
    }
    for (j, level) in [Optimal, Fastest, NoCompression, SmallestSize]
        .into_iter()
        .enumerate()
    {
        for (i, bytes) in data.iter().enumerate() {
            let file = p.join(format!("{j}-{i}.br"));
            if writing {
                fs::write(file, B::compress_bytes(bytes, level)?)?;
            } else {
                let compressed = fs::read(&file)?;
                if j == 0 && i == 5 {
                    assert!(
                        B::decompress_bytes(&compressed[..compressed.len() - 1], bytes.len())
                            .is_err()
                    );
                }
                let plain = B::decompress_bytes(&compressed, bytes.len())?;
                assert!(plain == *bytes, "Brotli byte mismatch at {file:?}");
            }
        }
    }
    let file = p.join("file.br");
    let stream = p.join("stream.br");
    let other = p.join("fast.br");
    if writing {
        let original = p.join("original");
        fs::write(&original, &data[5])?;
        B::compress_file(&original, &file, Optimal)?;
        B::compress_file(&original, &other, Fastest)?;
        B::compress_stream(
            &mut Cursor::new(&data[4]),
            &mut fs::File::create(stream)?,
            Optimal,
        )?;
    } else {
        let expanded = p.join("expanded");
        B::decompress_file(&file, &expanded, 200003)?;
        assert!(fs::read(&expanded)? == data[5]);
        B::decompress_file(&other, &expanded, 200003)?;
        assert!(fs::read(&expanded)? == data[5]);
        let mut bytes = Vec::new();
        B::decompress_stream(&mut fs::File::open(stream)?, &mut bytes, 131073)?;
        assert!(bytes == data[4]);
    }
    Ok(())
}
