use dbreeze::{
    Result,
    remote::{
        CommanderError, Communicator, FileKind::*, Net8RemoteInstanceCommander as Client, Remote,
    },
    utils::BytesProcessing,
};
use std::{
    io::{self, BufRead},
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Script {
    reply: String,
    sent: Vec<String>,
}
struct Peer(Mutex<Script>);
impl Communicator for Peer {
    fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
        let mut state = self.0.lock().unwrap();
        state.sent.push(BytesProcessing::to_hex(packet));
        match state.reply.as_str() {
            "io" => Err(io::Error::other("lost reply")),
            "null" | "-" => Ok(vec![]),
            hex => Ok(bytes(hex)),
        }
    }
}
fn bytes(s: &str) -> Vec<u8> {
    if s == "-" {
        return vec![];
    }
    (0..s.len())
        .step_by(2)
        .map(|p| u8::from_str_radix(&s[p..p + 2], 16).unwrap())
        .collect()
}
fn call(action: impl FnOnce() -> Result<String>) -> String {
    match action() {
        Ok(result) => result,
        Err(e) => match CommanderError::from_io(&e) {
            Some(error) => match error {
                CommanderError::ArgumentNull(p) | CommanderError::ArgumentOutOfRange(p) => {
                    format!("{}/{p}", error.exception_name())
                }
                _ => error.exception_name().into(),
            },
            None if e.to_string() == "lost reply" => "IOException".into(),
            None => panic!("unexpected error {e}"),
        },
    }
}
fn table_files(path: &std::path::Path) -> Result<Vec<u8>> {
    fn visit(
        root: &std::path::Path,
        dir: &std::path::Path,
        all: &mut Vec<(String, String)>,
    ) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let item = entry?;
            let path = item.path();
            if item.file_type()?.is_dir() {
                visit(root, &path, all)?;
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                all.push((name, BytesProcessing::to_hex(&std::fs::read(path)?)));
            }
        }
        Ok(())
    }
    let mut all = Vec::new();
    visit(path, path, &mut all)?;
    all.sort_unstable_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    Ok(all
        .into_iter()
        .map(|(name, data)| format!("{name}={data}"))
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes())
}
fn main() -> Result<()> {
    use dbreeze::remote::RemoteTablesHandler;
    use std::{
        path::Path,
        time::{SystemTime, UNIX_EPOCH},
    };
    let path = Path::new(".artifacts/test").join(format!(
        "frames-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let handler = RemoteTablesHandler::new_net8(Some(&path))?;
    for line in io::stdin().lock().lines() {
        let line = line?;
        let v: Vec<_> = line.split(' ').collect();
        if v[0].starts_with("server-") {
            let result = match v[1] {
                "dispose" => {
                    handler.dispose();
                    vec![]
                }
                "exists" => vec![u8::from(path.is_dir())],
                "files" => table_files(&path)?,
                "defaults" => {
                    let a = RemoteTablesHandler::new_net8(None)?;
                    let b = RemoteTablesHandler::new_net8(Some(Path::new("")))?;
                    [a.parse_protocol_net8(None), b.parse_protocol(&[])].concat()
                }
                "null" => handler.parse_protocol_net8(None),
                other => handler.parse_protocol_net8(Some(&bytes(other))),
            };
            println!("server {}", BytesProcessing::to_hex(&result));
            continue;
        }
        let peer = Arc::new(Peer(Mutex::new(Script::default())));
        let mut c = Client::new(Remote(peer.clone()));
        if v[1] != "0" {
            peer.0.lock().unwrap().reply =
                "01EFCDAB89674523F10B0000000000000016000000000000002100000000000000".into();
            if v[1] == "2" {
                c.open_remote_table_utf16(Some(&[0xd800]))?;
            } else {
                c.open_remote_table(Some("same"))?;
            }
        }
        *peer.0.lock().unwrap() = Script {
            reply: v[2].into(),
            ..Default::default()
        };
        let pos = v[3].parse().unwrap();
        c.set_position(Data, pos);
        c.set_position(Rollback, if v[0].ends_with('1') { pos } else { -23 });
        c.set_position(RollbackHelper, if v[0].ends_with('2') { pos } else { 51 });
        let mut buf = (v[4] != "null").then(|| bytes(v[4]));
        let off = v[5].parse().unwrap();
        let count = v[6].parse().unwrap();
        let name = match v[8] {
            "null" => None,
            "empty" => Some(""),
            "utf8" => Some("Ёж\\🌍\0/ß"),
            n => Some(n),
        };
        let file = match v[0].as_bytes().last() {
            Some(b'1') => Rollback,
            Some(b'2') => RollbackHelper,
            _ => Data,
        };
        let result = call(|| {
            match v[0] {
                "open" => match v[8] {
                    "high" => c.open_remote_table_utf16(Some(&[0xd800]))?,
                    "low" => c.open_remote_table_utf16(Some(&[0xdfff]))?,
                    "replacement" => c.open_remote_table(Some("�"))?,
                    "pair" => c.open_remote_table_utf16(Some(&[0xd800, 0xd800, 0xdc00, 0xdfff]))?,
                    _ => c.open_remote_table(name)?,
                },
                "close" => c.close_remote_table()?,
                "delete" => c.delete_remote_table()?,
                "flush0" | "flush1" => c.flush(file)?,
                "recreate" => c.rollback_file_recreate()?,
                "write0" | "write1" | "write2" => {
                    c.write(file, buf.as_deref(), off, count, v[7] == "1")?
                }
                "read0" | "read1" | "read2" => {
                    return Ok(c.read(file, buf.as_deref_mut(), off, count)?.to_string());
                }
                _ => panic!("unknown operation"),
            }
            Ok("ok".into())
        });
        peer.0.lock().unwrap().reply = "01".into();
        let status = call(|| c.flush(Data).map(|()| "ok".into()));
        let data = buf
            .as_deref()
            .map_or_else(|| "null".to_owned(), BytesProcessing::to_hex);
        println!(
            "{result} {data} {} {} {} {} {} {} {status} {}",
            c.length(Data),
            c.length(Rollback),
            c.length(RollbackHelper),
            c.position(Data),
            c.position(Rollback),
            c.position(RollbackHelper),
            peer.0.lock().unwrap().sent.join(",")
        );
    }
    Ok(())
}
