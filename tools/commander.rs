use dbreeze::{
    Result,
    remote::{Communicator, FileKind::*, Remote, RemoteInstanceCommander, RemoteTablesHandler},
    utils::BytesProcessing,
};
use std::sync::Arc;
struct Trace(RemoteTablesHandler);
impl Communicator for Trace {
    fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
        let response = self.0.send(packet)?;
        println!(
            "wire {} {}",
            BytesProcessing::to_hex(packet),
            BytesProcessing::to_hex(&response)
        );
        Ok(response)
    }
}
fn dump(state: &str, c: &RemoteInstanceCommander) {
    println!(
        "{state} {} {} {} {} {} {}",
        c.length(Data),
        c.length(Rollback),
        c.length(RollbackHelper),
        c.position(Data),
        c.position(Rollback),
        c.position(RollbackHelper)
    );
}
fn main() -> Result<()> {
    let path = std::env::args_os().nth(1).unwrap();
    let transport = Remote(Arc::new(Trace(RemoteTablesHandler::new(path)?)));
    let mut a = RemoteInstanceCommander::new(transport.clone());
    let mut b = RemoteInstanceCommander::new(transport);
    let name = r"черновик\список.v1";
    a.open_remote_table(name)?;
    a.set_position(Data, 2);
    a.set_position(Rollback, 3);
    a.set_position(RollbackHelper, 4);
    a.open_remote_table(name)?;
    assert!(a.open_remote_table("other").is_err());
    let source = [0, 255, 1, 2, 3, 4, 0];
    a.write(Data, &source[1..5], false)?;
    a.write(Rollback, &source[2..5], false)?;
    a.write(RollbackHelper, &source[3..5], true)?;
    a.flush(Data)?;
    a.flush(Rollback)?;
    dump("written", &a);
    b.open_remote_table(name)?;
    dump("shared", &b);
    let mut buffer = [0xab; 11];
    for (file, offset, count) in [
        (Data, 1, 9),
        (Rollback, 2, 7),
        (RollbackHelper, 3, 6),
        (Data, 0, 1),
        (Rollback, 0, 0),
    ] {
        let n = b.read(file, &mut buffer[offset..offset + count])?;
        println!("read {n} {}", BytesProcessing::to_hex(&buffer));
    }
    dump("read", &b);
    b.close_remote_table()?;
    b.close_remote_table()?;
    a.rollback_file_recreate()?;
    dump("recreated", &a);
    a.close_remote_table()?;
    a.open_remote_table(name)?;
    dump("reopened", &a);
    a.set_position(Data, 3);
    a.delete_remote_table()?;
    dump("deleted", &a);
    a.delete_remote_table()?;
    a.open_remote_table(name)?;
    dump("empty", &a);
    a.close_remote_table()?;
    Ok(())
}
