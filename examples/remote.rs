//! Interoperability probe for the actual .NET RemoteTablesHandler over child process pipes.
use dbreeze::{
    Configuration, DBreezeEngine, DBreezeRemoteEngine, LockMode, Result,
    remote::{Communicator, Remote},
};
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};
struct Pipe(Mutex<Child>);
impl Communicator for Pipe {
    fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
        let mut process = self.0.lock().unwrap();
        let input = process.stdin.as_mut().unwrap();
        input.write_all(&(request.len() as u32).to_le_bytes())?;
        input.write_all(request)?;
        input.flush()?;
        let output = process.stdout.as_mut().unwrap();
        let mut size = [0; 4];
        output.read_exact(&mut size)?;
        let length = u32::from_le_bytes(size) as usize;
        assert!(length < 2 * 1024 * 1024);
        let mut bytes = vec![0; length];
        output.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}
impl Drop for Pipe {
    fn drop(&mut self) {
        let child = self.0.get_mut().unwrap();
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(&[0; 4]);
        }
        let _ = child.wait();
    }
}
fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    let path = std::path::Path::new(&args[2]);
    std::fs::create_dir_all(path)?;
    let child = Command::new("dotnet")
        .arg(&args[1])
        .arg("remote")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let config = Configuration {
        folder: Some("tenant/db".into()),
        remote: Some(Remote(Arc::new(Pipe(Mutex::new(child))))),
        ..Default::default()
    };
    {
        let e = DBreezeEngine::with_config(config.clone())?;
        let mut tx = e.get_transaction()?;
        tx.synchronize_tables(&["users", "слова"])?;
        for (k, v) in [
            (1, "Alice"),
            (-2, "☃"),
            (i32::MAX, "max"),
            (i32::MIN, "min"),
        ] {
            tx.insert("users", k, v)?;
        }
        for k in ["a", "ab", "abc", "b", "я"] {
            tx.insert("слова", k, k)?;
        }
        tx.insert("слова", "empty", [])?;
        tx.insert_null("слова", "null")?;
        let p = tx.insert_data_block_with_fixed_address("слова", None, "hello")?;
        tx.insert("слова", "block", p)?;
        tx.commit()?;
    }
    let e = DBreezeRemoteEngine::new(config);
    let t = e.get_transaction_with_lock(LockMode::Shared, &["users"])?;
    assert_eq!(
        t.select::<_, String>("users", 1)?.value()?.as_deref(),
        Some("Alice")
    );
    println!("PASS RemoteInstance");
    Ok(())
}
