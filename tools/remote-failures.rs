//! Exercise both clients against a single surviving .NET RemoteTablesHandler.
use dbreeze::{
    Configuration, DBreezeEngine, DBreezeRemoteEngine, Net8TransactionsJournal, Result,
    Transaction,
    exceptions::TableNotOperableException,
    remote::{Communicator, Remote},
};
use std::{
    collections::HashSet,
    io::{ErrorKind, Read, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};

struct Pipe(Mutex<Child>);
impl Pipe {
    fn new(oracle: &str, root: &str) -> Result<Self> {
        Ok(Self(Mutex::new(
            Command::new("dotnet")
                .args([oracle, "remote-failures", root])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        )))
    }
    fn exchange(&self, p: &[u8]) -> Result<Vec<u8>> {
        let mut process = self.0.lock().unwrap();
        let writer = process.stdin.as_mut().unwrap();
        writer.write_all(&(p.len() as u32).to_le_bytes())?;
        writer.write_all(p)?;
        writer.flush()?;
        let reader = process.stdout.as_mut().unwrap();
        let mut n = [0; 4];
        reader.read_exact(&mut n)?;
        let n = u32::from_le_bytes(n) as usize;
        assert!((1..=2097152).contains(&n));
        let mut v = vec![0; n];
        reader.read_exact(&mut v)?;
        Ok(v)
    }
}
impl Drop for Pipe {
    fn drop(&mut self) {
        let child = self.0.get_mut().unwrap();
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(&[0; 4]);
        }
        let result = child.wait();
        if !std::thread::panicking() {
            assert!(result.unwrap().success());
        }
    }
}
#[derive(Default)]
struct Log {
    journal: HashSet<[u8; 8]>,
    active: bool,
    commands: Vec<u8>,
    target: usize,
    after: bool,
    failed: bool,
    down: bool,
    writes_after_marker_loss: usize,
}
struct Channel {
    server: Arc<Pipe>,
    log: Mutex<Log>,
}
impl Communicator for Channel {
    fn send(&self, p: &[u8]) -> Result<Vec<u8>> {
        let mut log = self.log.lock().unwrap();
        if log.failed && matches!(p[1], 3..=6 | 10..=12) && log.commands[log.target - 1] & 64 != 0 {
            log.writes_after_marker_loss += 1;
        }
        if log.down && log.failed {
            return Err(ErrorKind::NotConnected.into());
        }
        let mut fault = false;
        if log.active && matches!(p[1],3..=6|10..=12) {
            let mut tag = p[1];
            if log.journal.contains(&p[2..10]) {
                tag |= 128;
            }
            if tag & 63 == 6 && p[19..] == [128, 0, 0, 0, 0, 0, 0, 0] {
                tag |= 64;
            }
            log.commands.push(tag);
            fault = log.commands.len() == log.target;
            if fault && !log.after {
                log.failed = true;
                return Err(ErrorKind::ConnectionReset.into());
            }
        }
        let reply = self.server.exchange(p)?;
        if p[1] == 1 && p.ends_with(b"_DBreezeTranJrnl") && reply.len() == 33 {
            log.journal.insert(reply[1..9].try_into().unwrap());
        }
        if fault {
            assert_eq!(reply[0], 1);
            log.failed = true;
            return Err(ErrorKind::ConnectionReset.into());
        }
        Ok(reply)
    }
}
fn action(
    server: &Arc<Pipe>,
    net: bool,
    folder: &str,
    op: u8,
    target: u8,
    flags: u8,
) -> Result<Vec<u8>> {
    if net {
        return server.exchange(&[&[0, op, target, flags][..], folder.as_bytes()].concat());
    }
    let channel = Arc::new(Channel {
        server: server.clone(),
        log: Mutex::default(),
    });
    if op == 3 {
        {
            let mut l = channel.log.lock().unwrap();
            l.target = target as usize;
            l.after = flags & 1 != 0;
            l.down = true;
            l.active = true;
        }
        let epoch = execute(&channel, folder, 1, 0, 0);
        let l = channel.log.lock().unwrap();
        let state = if l.failed {
            assert!(epoch.is_err(), "lost recovery write ignored");
            2
        } else {
            epoch?[0]
        };
        return Ok([&[state][..], &l.commands].concat());
    }
    let result = execute(&channel, folder, op, target, flags)?;
    // Include implicit cleanup of both the transaction and the engine.
    assert_eq!(
        channel.log.lock().unwrap().writes_after_marker_loss,
        0,
        "{folder}"
    );
    Ok(result)
}
fn write_values(tx: &mut Transaction<'_>, names: &[&str], op: u8) -> Result<()> {
    tx.synchronize_tables(names)?;
    for table in names {
        tx.insert(table, 1, if op == 0 { 100 } else { 101 })?;
        tx.insert(table, 2, if op == 0 { "до" } else { "после" })?;
        if op == 2 {
            tx.insert(table, 3, 313)?;
        }
    }
    Ok(())
}
fn execute(channel: &Arc<Channel>, folder: &str, op: u8, target: u8, flags: u8) -> Result<Vec<u8>> {
    let engine = DBreezeEngine::with_config(Configuration {
        remote: Some(Remote(channel.clone())),
        folder: Some(folder.into()),
        ..Default::default()
    })?;
    let mut tx = engine.get_transaction()?;
    let names = if flags & 4 == 0 {
        &["alpha", "beta"][..]
    } else {
        &["alpha"][..]
    };
    if op == 1 {
        let epoch = tx.select::<i32, i32>("alpha", 1)?.value()?.unwrap() - 100;
        assert!((0..=1).contains(&epoch));
        for table in names {
            assert_eq!(tx.count(table)? as i32, 2 + epoch, "{folder} {table}");
            assert_eq!(
                tx.select::<i32, i32>(table, 1)?.value()?,
                Some(100 + epoch),
                "{folder} {table}"
            );
            assert_eq!(
                tx.select::<i32, String>(table, 2)?.value()?.as_deref(),
                Some(if epoch == 0 { "до" } else { "после" }),
                "{folder} {table}"
            );
            assert_eq!(
                tx.select::<i32, i32>(table, 3)?.value()?,
                (epoch == 1).then_some(313),
                "{folder} {table}"
            );
        }
        return Ok(vec![epoch as u8]);
    }
    write_values(&mut tx, names, op)?;
    {
        let mut l = channel.log.lock().unwrap();
        l.target = target as usize;
        l.after = flags & 1 != 0;
        l.down = flags & 2 != 0;
        l.active = op == 2;
    }
    let result = tx.commit();
    let mut l = channel.log.lock().unwrap();
    l.active = false;
    let failed = l.failed;
    let down = l.down;
    let trace = l.commands.clone();
    drop(l);
    assert_eq!(failed, target != 0, "{folder}");
    if failed {
        let error = result.unwrap_err();
        // A group can undo a failed prepare before its first journal
        // command. A persistent disconnect also interrupts that undo.
        let preparing =
            names.len() == 2 && trace[..target as usize].iter().all(|tag| tag & 128 == 0);
        if preparing && down {
            assert_eq!(error.kind(), ErrorKind::Other, "{folder}: {error}");
            assert_eq!(
                error.to_string(),
                format!(
                    "{}; rollback failed: {}",
                    std::io::Error::from(ErrorKind::ConnectionReset),
                    std::io::Error::from(ErrorKind::NotConnected)
                ),
                "{folder}"
            );
        } else {
            assert_eq!(
                error.kind(),
                ErrorKind::ConnectionReset,
                "{folder}: {error}"
            );
        }
        assert_eq!(engine.is_operable(), preparing && !down, "{folder}");
        if !engine.is_operable() {
            assert!(engine.get_transaction().is_err(), "{folder}");
        }
    } else {
        result?;
    }
    Ok([&[failed as u8][..], &trace].concat())
}
// Break a client on either side of the journal decision. A fresh client
// of the other implementation then loses a second frame while recovering.
// Open a third time and a fourth time, checking both readers on both sides.
fn recovery(server: &Arc<Pipe>) -> Result<()> {
    let mut total = 0;
    for (net, name, cut) in [(true, "net", 27), (false, "rust", 35)] {
        for expected in [0u8, 1] {
            let run = |target: u8, after: u8| -> Result<Vec<u8>> {
                let folder = format!("recovery-{name}-{expected}-{target}-{after}");
                action(server, !net, &folder, 0, 0, 0)?;
                let failed = action(server, net, &folder, 2, cut, 2 | expected)?;
                assert_eq!(failed[0], 1);
                assert_eq!(failed[cut as usize], 198);
                let read = action(server, !net, &folder, 3, target, 2 | after)?;
                assert_eq!(
                    read[0],
                    if target == 0 { expected } else { 2 },
                    "recovery result {folder}"
                );
                assert_eq!(
                    action(server, net, &folder, 1, 0, 0)?,
                    [expected],
                    "retry {folder}"
                );
                assert_eq!(
                    action(server, !net, &folder, 1, 0, 0)?,
                    [expected],
                    "reopen {folder}"
                );
                Ok(read[1..].to_vec())
            };
            let trace = run(0, 0)?;
            // 128 tags the journal ID and 64 a flushed zero helper.
            // Before the decision, undo the journal first, then each table.
            // After the decision, clear both helpers before Delete + root.
            let commands: &[u8] = match (net, expected) {
                (_, 1) => &[70, 70, 131, 132],
                (true, _) => &[132, 138, 198, 131, 132, 4, 4, 4, 10, 70, 4, 4, 4, 10, 70],
                (false, _) => &[
                    132, 138, 198, 131, 132, 4, 4, 4, 4, 4, 10, 70, 4, 4, 4, 4, 4, 10, 70,
                ],
            };
            assert_eq!(
                trace, commands,
                "review recovery after {name} decision {expected}"
            );
            println!(
                "PASS recovery control after {name} decision {expected} with {} commands",
                trace.len()
            );
            for i in 1..=trace.len() {
                for after in 0..=1 {
                    let commands = run(u8::try_from(i).unwrap(), after)?;
                    assert_eq!(
                        &commands[..i],
                        &trace[..i],
                        "recovery {name} {expected} {i}"
                    );
                    total += 1;
                }
            }
        }
    }
    assert_eq!(total, 84);
    println!("PASS {total} repeated failures in remote recovery");
    Ok(())
}
// A .NET server owns every handle. Historical replay is opt-in.
fn journal_reset(server: &Arc<Pipe>, replay: bool) -> Result<()> {
    for participant in [false, true] {
        for net_first in [false, true] {
            let folder = format!("journal-{replay}-{participant}-{net_first}");
            action(server, true, &folder, 0, 0, 0)?;
            {
                let channel = Arc::new(Channel {
                    server: server.clone(),
                    log: Mutex::default(),
                });
                let mut db = DBreezeRemoteEngine::new(Configuration {
                    folder: Some(folder.clone().into()),
                    remote: Some(Remote(channel.clone())),
                    ..Default::default()
                });
                drop(db.get_transaction()?);
                // Startup can recycle an empty physical journal. Compare
                // the live IDs immediately around the public constructor.
                let before = channel.log.lock().unwrap().journal.clone();
                assert!(!before.is_empty());
                {
                    let journal = if replay {
                        Net8TransactionsJournal::from_remote_replay_net8(&mut db)?
                    } else {
                        Net8TransactionsJournal::from_remote(&db)?
                    };
                    if participant {
                        let id = journal.get_transaction_number();
                        journal.add_callback(id, "alpha".into(), || Ok(()))?;
                        journal.finish_transaction(id)?;
                    }
                    journal.dispose()?;
                }
                // A reset must produce a genuinely different server ID.
                let after = channel.log.lock().unwrap().journal.clone();
                assert!(before.is_subset(&after));
                assert_eq!(after.len(), before.len() + usize::from(replay));
                let mut tx = db.get_transaction()?;
                write_values(&mut tx, &["alpha", "beta"], 2)?;
                let result = tx.commit();
                if replay {
                    let error = result.unwrap_err();
                    assert!(error.get_ref().unwrap().is::<TableNotOperableException>());
                    assert_eq!(error.to_string(), "DBreeze.TranJournal");
                    assert!(!db.is_operable());
                } else {
                    result?;
                    assert!(db.is_operable());
                }
            }
            for net in [net_first, !net_first] {
                assert_eq!(
                    action(server, net, &folder, 1, 0, 0)?,
                    [u8::from(!replay)],
                    "{folder}"
                );
            }
        }
    }
    println!(
        "PASS 4 remote journal reopen cases with a live .NET handler and both readers, historical replay={replay}"
    );
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let (journal_only, replay) = match &args[3..] {
        [] => (false, false),
        [arg] if arg == "--journal-only" => (true, false),
        [arg] if arg == "--journal-replay" => (true, true),
        _ => panic!("unexpected remote failure probe mode"),
    };
    let server = Arc::new(Pipe::new(&args[1], &args[2])?);
    journal_reset(&server, replay)?;
    if journal_only {
        return Ok(());
    }
    recovery(&server)?;
    let mut total = 0;
    for (net, name) in [(true, "net"), (false, "rust")] {
        for (single, tables) in [(0, "two"), (4, "one")] {
            let control = format!("{name}-{tables}-control");
            action(&server, !net, &control, 0, 0, single)?;
            let result = action(&server, net, &control, 2, 0, single)?;
            let trace = &result[1..];
            let baseline = match (net, single) {
                (true, 0) => (37, 27),
                (true, _) => (11, 11),
                (false, 0) => (43, 35),
                (false, _) => (15, 15),
            };
            assert_eq!(result[0], 0);
            assert_eq!(action(&server, !net, &control, 1, 0, single)?, [1]);
            // The helper stores signed zero as 80 00 ... 00. This ends the
            // commit of the decision (two tables) or of the table itself.
            let tag = if single == 0 { 128 + 64 + 6 } else { 64 + 6 };
            let cut = trace
                .iter()
                .position(|&x| x == tag)
                .expect("no commit point")
                + 1;
            assert_eq!(
                (trace.len(), cut),
                baseline,
                "review {name} {tables} commit phases"
            );
            for (down, loss) in [(2, "down"), (0, "once")] {
                let flags = single | down;
                let mut old = 0;
                let mut new = 0;
                for i in 1..=trace.len() {
                    for after in [false, true] {
                        let folder = format!("{name}-{tables}-{loss}-{i}-{after}");
                        let target = u8::try_from(i).unwrap();
                        action(&server, !net, &folder, 0, 0, flags)?;
                        let log = action(&server, net, &folder, 2, target, flags | after as u8)?;
                        assert_eq!(&log[1..=i], &trace[..i], "{folder}");
                        let actual = action(&server, !net, &folder, 1, 0, flags)?;
                        // Failed journal cleanup may undo its own patches until
                        // its final marker. It cannot change participant data.
                        if i >= cut {
                            let extra: &[u8] = match (net, single, down, i) {
                                (true, 0, 0, 31) => &[132, 138, 198],
                                (true, 0, 0, 32..=36) => &[132, 132, 138, 198],
                                _ => &[],
                            };
                            assert_eq!(&log[i + 1..], extra, "writes after loss in {folder}");
                        }
                        let expected = u8::from(i > cut || (i == cut && after));
                        assert_eq!(log[0], 1, "Commit must report failure in {folder}");
                        assert_eq!(actual, [expected], "first recovery {folder}");
                        total += 1;
                        assert_eq!(
                            action(&server, net, &folder, 1, 0, flags)?,
                            actual,
                            "{folder}"
                        );
                        if actual[0] == 0 {
                            old += 1
                        } else {
                            new += 1
                        };
                    }
                }
                println!(
                    "PASS {name} {tables} {loss} {} operations, commit at {cut}, old {old} new {new}",
                    trace.len()
                );
            }
        }
    }
    assert_eq!(total, 424);
    println!("PASS {total} remote commit failures, one surviving .NET handler");
    Ok(())
}
