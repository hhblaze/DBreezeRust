//! Local RemoteInstance v1 handler. Each message is prefixed by a u32
//! little-endian length. A zero length ends this private pipe transport.
use dbreeze::{Result, remote::RemoteTablesHandler};
use std::io::{self, Read, Write};

fn main() -> Result<()> {
    let root = std::env::args_os()
        .nth(1)
        .ok_or_else(|| io::Error::other("missing database directory"))?;
    let server = std::sync::Arc::new(RemoteTablesHandler::new(root)?);
    let handler = server.connection();
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut request = Vec::new();
    loop {
        let mut size = [0; 4];
        input.read_exact(&mut size)?;
        let n = u32::from_le_bytes(size) as usize;
        if n == 0 {
            break;
        }
        if n > 64 * 1024 * 1024 + 19 {
            return Err(io::Error::other("oversize pipe message"));
        }
        request.resize(n, 0);
        input.read_exact(&mut request)?;
        let reply = handler.parse_protocol(&request);
        output.write_all(&(reply.len() as u32).to_le_bytes())?;
        output.write_all(&reply)?;
        output.flush()?;
    }
    Ok(())
}
