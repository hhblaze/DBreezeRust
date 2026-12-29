use dbreeze::{
    Configuration, DBreezeEngine, DBreezeRemoteEngine, LockMode, Result,
    remote::{
        Communicator,
        FileKind::{self, *},
        Remote, RemoteInstanceCommander, RemoteTablesHandler,
    },
};
use std::{
    fs,
    io::{Error, ErrorKind},
    path::PathBuf,
    sync::{
        Arc, Barrier,
        atomic::{AtomicUsize, Ordering},
    },
};

fn root() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    PathBuf::from(".artifacts/test").join(format!(
        "remote-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}
fn config(transport: Arc<dyn Communicator>) -> Configuration {
    Configuration {
        folder: Some("tenant/db".into()),
        remote: Some(Remote(transport)),
        ..Default::default()
    }
}

#[test]
fn group_rollback_checks_server_lengths_after_a_lost_write_reply() -> Result<()> {
    struct LostReply {
        server: RemoteTablesHandler,
        command: AtomicUsize,
        fail_undo: bool,
        refreshes: AtomicUsize,
    }
    impl Communicator for LostReply {
        fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
            let cmd = request[1] as usize;
            if cmd == 14 {
                self.refreshes.fetch_add(1, Ordering::Relaxed);
            }
            let reply = self.server.send(request)?;
            if self
                .command
                .compare_exchange(cmd, 0, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                if self.fail_undo && cmd == 4 {
                    self.command.store(8, Ordering::Relaxed);
                }
                return Err(Error::other(format!("lost reply {cmd}")));
            }
            Ok(reply)
        }
    }
    for (command, fail_undo) in [(4, false), (5, false), (6, false), (4, true)] {
        let path = root();
        let transport = Arc::new(LostReply {
            server: RemoteTablesHandler::new(&path)?,
            command: AtomicUsize::new(0),
            fail_undo,
            refreshes: AtomicUsize::new(0),
        });
        {
            let db = DBreezeEngine::with_config(config(transport.clone()))?;
            let mut tx = db.get_transaction()?;
            tx.synchronize_tables(&["a", "b"])?;
            tx.insert("a", 1, 1)?;
            tx.insert("b", 1, 1)?;
            tx.commit()?;
            tx.insert("a", 2, vec![42u8; 100_000])?;
            tx.insert("b", 1, 2)?;
            transport.command.store(command, Ordering::Relaxed);
            let error = tx.commit().unwrap_err().to_string();
            assert!(error.contains(&format!("lost reply {command}")), "{error}");
            assert_eq!(transport.refreshes.load(Ordering::Relaxed), 1);
            if fail_undo {
                assert!(error.contains("lost reply 8"), "{error}");
                assert!(!db.is_operable());
                assert!(tx.commit().is_err());
            } else {
                assert!(db.is_operable());
                assert_eq!(tx.count("a")?, 1);
                assert_eq!(tx.select::<_, i32>("b", 1)?.value()?, Some(1));
                tx.insert("a", 2, vec![24u8; 75_000])?;
                tx.insert("b", 1, 3)?;
                tx.commit()?;
            }
        }
        drop(transport);
        let db = DBreezeEngine::open(path.join("tenant/db"))?;
        let tx = db.get_transaction()?;
        assert_eq!(tx.select::<_, i32>("a", 1)?.value()?, Some(1));
        if fail_undo {
            assert_eq!(tx.count("a")?, 1);
            assert_eq!(tx.select::<_, i32>("b", 1)?.value()?, Some(1));
        } else {
            assert_eq!(
                tx.select::<_, Vec<u8>>("a", 2)?.value()?,
                Some(vec![24; 75_000])
            );
            assert_eq!(tx.select::<_, i32>("b", 1)?.value()?, Some(3));
        }
    }
    Ok(())
}

#[test]
fn recovery_commands_do_not_create_a_data_file_or_leak_a_reference() -> Result<()> {
    let path = root();
    let server = Arc::new(RemoteTablesHandler::new_net8(Some(&path))?);
    let connection = server.connection();
    let named = |command| {
        let name = "tenant/таблица";
        let mut packet = vec![1, command];
        packet.extend((name.len() as i32).to_le_bytes());
        packet.extend(name.as_bytes());
        connection.parse_protocol(&packet)
    };
    assert_eq!(connection.parse_protocol(&[1, 13]), [1, 13]);
    assert_eq!(named(13), [1, 255, 255, 255, 255, 255, 255, 255, 255]);
    assert_eq!(named(14), [255]);
    assert!(!path.exists());
    let folder = path.join("tenant");
    fs::create_dir_all(&folder)?;
    let file = folder.join("таблица");
    fs::write(&file, [0; 63])?;
    assert_eq!(named(13), [1, 63, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(named(14), [255]);
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    fs::write(&file, [0; 64])?;
    let opened = named(14);
    assert_eq!(opened.len(), 33);
    assert_eq!(named(13), [1, 64, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(named(14), opened);
    let mut close = vec![1, 2];
    close.extend(&opened[1..9]);
    assert_eq!(connection.parse_protocol(&close), [1]);
    drop(connection);
    assert_eq!(server.parse_protocol(&close), [255]);
    assert_eq!(fs::read(file)?, [0; 64]);
    server.dispose();
    assert_eq!(server.parse_protocol(&[1, 13]), [255]);
    Ok(())
}

#[test]
fn shared_opens_and_independent_stream_positions() -> Result<()> {
    let path = root();
    let handler = Arc::new(RemoteTablesHandler::new(&path)?);
    let mut a = RemoteInstanceCommander::new(Remote(handler.clone()));
    let mut b = RemoteInstanceCommander::new(Remote(handler.clone()));
    assert!(a.read(Data, &mut [0]).is_err());
    a.open_remote_table("tables/данные.v1")?;
    for (i, file) in [Data, Rollback, RollbackHelper].into_iter().enumerate() {
        a.set_position(file, i as u64);
        a.write(file, &[7, 8, 9], true)?;
        assert_eq!(a.position(file), i as u64 + 3);
        assert_eq!(a.length(file), i as u64 + 3);
    }
    a.open_remote_table("tables/данные.v1")?;
    assert_eq!(a.position(Data), 3);
    assert!(a.open_remote_table("other").is_err());
    b.open_remote_table("tables\\данные.v1")?;
    assert_eq!(b.length(Rollback), 4);
    assert!(a.flush(RollbackHelper).is_err());
    a.flush(Rollback)?;
    a.flush(Data)?;
    a.close_remote_table()?;
    a.close_remote_table()?;
    assert_eq!(a.length(RollbackHelper), 5);
    let mut buf = [0xFF; 9];
    assert_eq!(b.read(RollbackHelper, &mut buf[1..8])?, 5);
    assert_eq!(buf, [255, 0, 0, 7, 8, 9, 255, 255, 255]);
    assert_eq!(b.read(RollbackHelper, &mut buf)?, 0);
    b.set_position(Rollback, 123);
    b.rollback_file_recreate()?;
    assert_eq!(b.length(Rollback), 0);
    assert_eq!(b.position(Rollback), 0);
    assert_eq!(b.read(Rollback, &mut buf)?, 0);
    drop(b);
    assert_eq!(fs::read(path.join("tables/данные.v1"))?, [7, 8, 9]);
    assert_eq!(fs::metadata(path.join("tables/данные.v1.rol"))?.len(), 0);
    a.open_remote_table("tables/данные.v1")?;
    assert_eq!(a.position(Data), 0);
    a.delete_remote_table()?;
    assert_eq!(a.length(Data), 0);
    assert_eq!(fs::read_dir(path.join("tables"))?.count(), 0);
    Ok(())
}

#[test]
fn concurrent_commanders_use_their_own_offsets() -> Result<()> {
    let path = root();
    let remote = Remote(Arc::new(RemoteTablesHandler::new(&path)?));
    let start = Barrier::new(8);
    std::thread::scope(|s| -> Result<()> {
        let mut threads = Vec::new();
        for index in 0..8u8 {
            let mut commander = RemoteInstanceCommander::new(remote.clone());
            let start = &start;
            threads.push(s.spawn(move || -> Result<()> {
                start.wait();
                commander.open_remote_table("same")?;
                for j in 0..8 {
                    let pos = (j * 8 + u64::from(index)) * 17;
                    commander.set_position(Data, pos);
                    commander.write(Data, &[index; 17], false)?;
                    commander.set_position(Data, pos);
                    let mut buf = [0; 17];
                    assert_eq!(commander.read(Data, &mut buf)?, 17);
                    assert_eq!(buf, [index; 17]);
                }
                commander.close_remote_table()
            }));
        }
        for thread in threads {
            thread.join().unwrap()?;
        }
        Ok(())
    })?;
    let data = fs::read(path.join("same"))?;
    assert_eq!(data.len(), 8 * 8 * 17);
    for (n, chunk) in data.chunks(17).enumerate() {
        assert_eq!(chunk, &[(n % 8) as u8; 17]);
    }
    Ok(())
}

#[test]
fn default_remote_directory_is_the_handler_root() -> Result<()> {
    let path = root();
    let endpoint = Arc::new(RemoteTablesHandler::new(&path)?);
    {
        let db = DBreezeRemoteEngine::new(Configuration {
            remote: Some(Remote(endpoint.clone())),
            ..Default::default()
        });
        let mut tx = db.get_transaction()?;
        tx.insert("t", 1_i32, "ready")?;
        tx.commit()?;
    }
    assert!(path.join("_DBreezeSchema").is_file());
    let db = DBreezeEngine::open(path)?;
    assert_eq!(
        db.get_transaction()?
            .select::<_, String>("t", 1)?
            .value()?
            .as_deref(),
        Some("ready")
    );
    Ok(())
}

struct Counted {
    handler: RemoteTablesHandler,
    opens: AtomicUsize,
    fail: bool,
}
impl Communicator for Counted {
    fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
        if request[1] == 1 {
            self.opens.fetch_add(1, Ordering::Relaxed);
            if self.fail {
                return Err(Error::new(ErrorKind::ConnectionReset, "unavailable"));
            }
        }
        self.handler.send(request)
    }
}
#[test]
fn lazy_initialization_is_shared_across_success_and_failure() -> Result<()> {
    for fail in [true, false] {
        let counted = Arc::new(Counted {
            handler: RemoteTablesHandler::new(root())?,
            opens: AtomicUsize::new(0),
            fail,
        });
        let db = DBreezeRemoteEngine::new(config(counted.clone()));
        let status = db.status();
        assert!(status.is_operable() && db.is_operable());
        assert!(!status.disposed());
        assert_eq!(db.db_is_operable_reason(), "");
        assert_eq!(counted.opens.load(Ordering::Relaxed), 0);
        std::thread::scope(|s| -> Result<()> {
            let barrier = Arc::new(Barrier::new(8));
            let threads = (0..8)
                .map(|_| {
                    let b = barrier.clone();
                    let engine = &db;
                    s.spawn(move || -> Result<()> {
                        b.wait();
                        if fail {
                            assert_eq!(
                                engine.scheme().err().unwrap().kind(),
                                ErrorKind::ConnectionReset
                            );
                            assert_eq!(
                                engine.get_transaction().err().unwrap().to_string(),
                                "unavailable"
                            );
                        } else {
                            assert!(!engine.scheme()?.if_user_table_exists("absent")?);
                            let _tx = engine.get_transaction_with_lock(LockMode::Shared, &["t"])?;
                        }
                        Ok(())
                    })
                })
                .collect::<Vec<_>>();
            for thread in threads {
                thread.join().unwrap()?;
            }
            Ok(())
        })?;
        assert_eq!(
            counted.opens.load(Ordering::Relaxed),
            // Schema, transaction journal, resources and deferred indexing queue.
            if fail { 1 } else { 4 }
        );
        assert_eq!(status.is_operable(), !fail);
        assert_eq!(
            status.db_is_operable_reason(),
            if fail { "InitDb" } else { "" }
        );
        assert!(!status.disposed());
        drop(db);
        assert_eq!(status.db_is_operable_reason(), "DBreezeEngine.Dispose");
        assert!(status.disposed());
    }
    Ok(())
}

#[test]
fn native_remote_commit_spans_chunks_and_reopens_locally() -> Result<()> {
    let path = root();
    let remote = Arc::new(RemoteTablesHandler::new(&path)?);
    let large: Vec<_> = (0..2 * 1024 * 1024 + 57).map(|i| (i % 251) as u8).collect();
    {
        let db = DBreezeRemoteEngine::new(config(remote.clone()));
        let mut tx = db.get_transaction_with_lock(LockMode::Exclusive, &["t", "other"])?;
        tx.synchronize_tables(&["t", "other"])?;
        tx.insert("t", 1, &large[..])?;
        tx.insert("other", 1, 100)?;
        tx.commit()?;
        tx.insert("other", 1, 200)?;
        tx.rollback();
        assert_eq!(tx.select::<i32, i32>("other", 1)?.value()?, Some(100));
    }
    {
        let db = DBreezeRemoteEngine::new(config(remote.clone()));
        let tx = db.get_transaction()?;
        let row = tx.select::<_, Vec<u8>>("t", 1)?.pin_snapshot();
        let latest = tx.select::<_, Vec<u8>>("t", 1)?;
        std::thread::scope(|s| -> Result<()> {
            s.spawn(|| -> Result<()> {
                let mut writer = db.get_transaction()?;
                writer.insert("t", 1, vec![42u8; large.len()])?;
                writer.commit()
            })
            .join()
            .unwrap()
        })?;
        assert!(row.value_bytes()? == Some(&large[..]));
        let bytes = latest.value_bytes()?.unwrap();
        assert_eq!(bytes.len(), large.len());
        assert!(bytes.iter().all(|b| *b == 42));
    }
    let db = DBreezeEngine::open(path.join("tenant/db"))?;
    let tx = db.get_transaction()?;
    assert_eq!(tx.select::<i32, i32>("other", 1)?.value()?, Some(100));
    assert_eq!(
        tx.select::<i32, Vec<u8>>("t", 1)?.value()?,
        Some(vec![42; large.len()])
    );
    Ok(())
}

#[test]
fn reject_invalid_frames_before_writing() -> Result<()> {
    let path = root();
    let handler = RemoteTablesHandler::new(&path)?;
    let call = |request: &[u8]| handler.parse_protocol(request);
    for request in [
        &[][..],
        &[1],
        &[2, 1],
        &[1, 2],
        &[1, 1, 1, 0, 0, 0, 0xFF],
        &[1, 1, 2, 0, 0, 0, 1],
    ] {
        assert_eq!(call(request), [255]);
    }
    for name in [
        "",
        "../outside",
        "/root",
        "/",
        "dir/",
        "a/../../file",
        "C:/temp/file",
        "dir/\0bad",
    ] {
        let mut request = vec![1, 1];
        request.extend((name.len() as i32).to_le_bytes());
        request.extend(name.as_bytes());
        assert_eq!(call(&request), [255]);
    }
    assert_eq!(fs::read_dir(&path)?.count(), 0);
    let reply = call(&[1, 1, 1, 0, 0, 0, b't']);
    assert_eq!(reply.len(), 33);
    let mut command = vec![1, 4];
    command.extend(&reply[1..9]);
    command.extend([0; 8]);
    command.extend([2, 8, 9]);
    assert_eq!(call(&command), [255]);
    command[18] = 1;
    command[17] = 128;
    assert_eq!(call(&command), [255]);
    command[1] = 7;
    command[17] = 0;
    command.truncate(18);
    command.extend((64 * 1024 * 1024 + 1u32).to_le_bytes());
    assert_eq!(call(&command), [255]);
    command[1] = 2;
    command.truncate(10);
    assert_eq!(call(&command), [1]);
    assert_eq!(call(&command), [255]);
    assert!(fs::read(path.join("t"))?.is_empty());
    Ok(())
}

#[test]
fn bad_responses_preserve_cursor_and_length() -> Result<()> {
    struct Transport;
    impl Communicator for Transport {
        fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
            let mut data = match request[1] {
                1 => vec![0; 33],
                7 => vec![0; 4],
                4 => vec![0; 9],
                _ => vec![0],
            };
            data[0] = 1;
            Ok(data)
        }
    }
    let mut client = RemoteInstanceCommander::new(Remote(Arc::new(Transport)));
    client.open_remote_table("t")?;
    let kind = FileKind::Data;
    client.set_position(kind, 123);
    let mut buf = [4, 5];
    assert!(client.read(kind, &mut buf).is_err());
    assert_eq!(buf, [4, 5]);
    assert!(client.write(kind, &buf, true).is_err());
    assert_eq!(client.position(kind), 123);
    assert_eq!(client.length(kind), 0);
    Ok(())
}

#[test]
fn raw_commander_preserves_exact_utf8_name_in_open_packet() -> Result<()> {
    struct Transport;
    impl Communicator for Transport {
        fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
            assert_eq!(packet[0], 1);
            if packet[1] == 2 {
                return Ok(vec![1]);
            }
            assert_eq!(packet[1], 1);
            assert_eq!(
                u32::from_le_bytes(packet[2..6].try_into().unwrap()) as usize,
                packet.len() - 6
            );
            assert_eq!(&packet[6..], r"слово\📦.v1".as_bytes());
            let mut answer = vec![0; 33];
            answer[0] = 1;
            answer[1] = 7;
            Ok(answer)
        }
    }
    let mut client = RemoteInstanceCommander::new(Remote(Arc::new(Transport)));
    client.open_remote_table(r"слово\📦.v1")?;
    client.close_remote_table()
}

/// The server has applied close. Reporting the missing response must not
/// release the *other* owner's reference on retry or drop.
#[test]
fn lost_close_does_not_close_another_commander() -> Result<()> {
    struct LoseClose {
        handler: RemoteTablesHandler,
        closes: AtomicUsize,
    }
    impl Communicator for LoseClose {
        fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
            let response = self.handler.parse_protocol(request);
            if request[1] == 2 && self.closes.fetch_add(1, Ordering::Relaxed) == 0 {
                assert_eq!(response, [1]);
                return Err(ErrorKind::ConnectionReset.into());
            }
            Ok(response)
        }
    }
    let path = root();
    let transport = Arc::new(LoseClose {
        handler: RemoteTablesHandler::new(&path)?,
        closes: AtomicUsize::new(0),
    });
    let mut a = RemoteInstanceCommander::new(Remote(transport.clone()));
    let mut b = RemoteInstanceCommander::new(Remote(transport.clone()));
    a.open_remote_table("t")?;
    b.open_remote_table("t")?;
    assert_eq!(
        a.close_remote_table().unwrap_err().kind(),
        ErrorKind::ConnectionReset
    );
    a.close_remote_table()?;
    drop(a);
    b.write(Data, &[3], true)?;
    b.close_remote_table()?;
    assert_eq!(transport.closes.load(Ordering::Relaxed), 2);
    assert_eq!(fs::read(path.join("t"))?, [3]);
    Ok(())
}

#[test]
fn disconnected_client_releases_exactly_its_own_opens() -> Result<()> {
    let path = root();
    let server = Arc::new(RemoteTablesHandler::new(&path)?);
    let broken = server.connection();
    let other = server.connection();
    let open = [1, 1, 1, 0, 0, 0, b't'];
    let reply = broken.parse_protocol(&open);
    assert_eq!(reply.len(), 33);
    let id = &reply[1..9];
    let cmd = |code| [&[1u8, code][..], id].concat();
    // Two opens with no replies delivered to the first client.
    assert_eq!(broken.parse_protocol(&open), reply);
    for code in [2, 3, 10] {
        assert_eq!(other.parse_protocol(&cmd(code)), [255]);
    }
    assert_eq!(other.parse_protocol(&open), reply);
    assert_eq!(other.parse_protocol(&[1, 2]), [255]);
    assert_eq!(other.parse_protocol(&[cmd(2), vec![0]].concat()), [255]);
    drop(broken);
    assert_eq!(other.parse_protocol(&cmd(10)), [1]);
    assert_eq!(other.parse_protocol(&cmd(2)), [1]);
    assert_eq!(server.parse_protocol(&cmd(10)), [255]);
    // A close executed on the server but not acknowledged to the client
    // must not be repeated during disconnect.
    let broken = server.connection();
    let next = broken.parse_protocol(&open);
    assert_ne!(next, reply);
    let cmd = |code| [&[1u8, code][..], &next[1..9]].concat();
    assert_eq!(other.parse_protocol(&open), next);
    assert_eq!(broken.parse_protocol(&cmd(2)), [1]);
    assert_eq!(broken.parse_protocol(&cmd(2)), [255]);
    drop(broken);
    assert_eq!(other.parse_protocol(&cmd(10)), [1]);
    drop(other);
    assert_eq!(server.parse_protocol(&cmd(10)), [255]);
    Ok(())
}

#[test]
fn disconnect_after_delete_cannot_close_a_recreated_table() -> Result<()> {
    let path = root();
    let server = Arc::new(RemoteTablesHandler::new(&path)?);
    let first = server.connection();
    let second = server.connection();
    let open = [1, 1, 1, 0, 0, 0, b't'];
    let old = first.parse_protocol(&open);
    assert_eq!(second.parse_protocol(&open), old);
    assert_eq!(
        second.parse_protocol(&[&[1u8, 3][..], &old[1..9]].concat()),
        [1]
    );
    let new = second.parse_protocol(&open);
    assert_ne!(old, new);
    drop(first);
    let flush = [&[1u8, 10][..], &new[1..9]].concat();
    assert_eq!(second.parse_protocol(&flush), [1]);
    drop(second);
    assert_eq!(server.parse_protocol(&flush), [255]);
    Ok(())
}

#[test]
fn remote_name_matching_tracks_the_server_platform() -> Result<()> {
    let path = root();
    let handler = RemoteTablesHandler::new(&path)?;
    let open = |s: &str| {
        let packet = [&[1u8, 1][..], &(s.len() as i32).to_le_bytes(), s.as_bytes()].concat();
        let reply = handler.parse_protocol(&packet);
        assert_eq!(reply.len(), 33);
        reply[1..9].to_vec()
    };
    for (a, b) in [("Ας", "ασ"), ("мЁд/Мёд", "МЁД/МЁД"), ("µ", "Μ"), ("𐐀", "𐐨")]
    {
        let first = open(a);
        let second = open(b);
        assert_eq!(first == second, cfg!(windows), "{a} {b}");
        for id in [first, second] {
            assert_eq!(handler.parse_protocol(&[vec![1, 2], id].concat()), [1]);
        }
    }
    Ok(())
}

#[test]
fn short_resident_values_do_not_need_a_second_remote_request() -> Result<()> {
    struct Calls(RemoteTablesHandler, AtomicUsize);
    impl Communicator for Calls {
        fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.0.send(request)
        }
    }
    fn verify(row: dbreeze::Row<'_, u8, Vec<u8>>, n: u8, calls: &Calls) -> Result<()> {
        assert_eq!(row.key, n);
        let before = calls.1.load(Ordering::Relaxed);
        assert!(row.exists());
        assert!(!row.is_value_loaded());
        let expected = (n != 18).then(|| vec![n; n as usize]);
        assert_eq!(row.get_value_from(0)?, expected);
        assert!(!row.is_value_loaded());
        assert_eq!(row.value()?, expected);
        assert!(row.is_value_loaded());
        let after = calls.1.load(Ordering::Relaxed);
        if n == 17 {
            assert!(after > before);
        } else {
            assert_eq!(before, after, "length {n}");
        }
        assert_eq!(row.value()?, expected);
        assert_eq!(after, calls.1.load(Ordering::Relaxed));
        Ok(())
    }
    let calls = Arc::new(Calls(
        RemoteTablesHandler::new(root())?,
        AtomicUsize::new(0),
    ));
    let db = DBreezeEngine::with_cache(
        config(calls.clone()),
        dbreeze::CacheOptions {
            page_slots: 0,
            node_slots: 8,
        },
    )?;
    let mut tx = db.get_transaction()?;
    for n in 0..=17 {
        tx.insert("t", n, vec![n; n as usize])?;
    }
    tx.insert_null("t", 18u8)?;
    tx.commit()?;
    for n in 0u8..=18 {
        verify(tx.select_committed::<_, Vec<u8>>("t", n)?, n, &calls)?;
    }
    let mut scan = tx.select_forward::<u8, Vec<u8>>("t")?;
    for n in 0u8..=18 {
        verify(scan.next().unwrap()?, n, &calls)?;
    }
    assert!(scan.next().is_none());
    Ok(())
}

#[test]
fn nested_point_read_skips_sibling_slots_and_unrelated_remote_rows() -> Result<()> {
    struct Calls(RemoteTablesHandler, AtomicUsize);
    impl Communicator for Calls {
        fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.0.send(request)
        }
    }
    let folder = root();
    let calls = Arc::new(Calls(
        RemoteTablesHandler::new(&folder)?,
        AtomicUsize::new(0),
    ));
    {
        let db = DBreezeEngine::with_cache(
            config(calls.clone()),
            dbreeze::CacheOptions {
                page_slots: 0,
                node_slots: 0,
            },
        )?;
        let mut tx = db.get_transaction()?;
        tx.insert_table("t", 77, 0)?
            .insert_dictionary((0..4096).map(|k| (k, k + 1)), false)?;
        tx.insert_table("t", 77, 4095)?.insert(1, 2)?;
        tx.commit()?;
        calls.1.store(0, Ordering::Relaxed);
        let nested = tx.select_table("t", 77, 0)?;
        assert_eq!(nested.try_count()?, 4096);
        let opening = calls.1.swap(0, Ordering::Relaxed);
        assert!(opening < 24, "opening used {opening} requests");
        assert_eq!(nested.select::<i32>(4095)?, Some(4096));
        let first = calls.1.swap(0, Ordering::Relaxed);
        assert!(first < 24, "point lookup used {first} requests");
        assert_eq!(nested.select::<i32>(4094)?, Some(4095));
        let second = calls.1.swap(0, Ordering::Relaxed);
        assert!(second <= 4, "adjacent lookup used {second} requests");
        assert_eq!(nested.min::<i32, i32>()?.unwrap().value()?, Some(1));
        let boundary = calls.1.load(Ordering::Relaxed);
        assert!(boundary < 24, "first row used {boundary} requests");
        let pinned = nested.pin_snapshot();
        assert_eq!(pinned.select::<i32>(4095)?, Some(4096));
        calls.1.store(0, Ordering::Relaxed);
        assert_eq!(pinned.select::<i32>(4094)?, Some(4095));
        let pinned_second = calls.1.load(Ordering::Relaxed);
        assert!(
            pinned_second <= 4,
            "adjacent pinned lookup used {pinned_second} requests"
        );
        calls.1.store(0, Ordering::Relaxed);
        tx.insert_table("t", 77, 0)?.insert(4096, 4097)?;
        let edit = calls.1.load(Ordering::Relaxed);
        assert!(edit < 50, "editing a slot used {edit} requests");
        tx.commit()?;
    }
    let db = DBreezeEngine::open(folder.join("tenant/db"))?;
    let tx = db.get_transaction()?;
    tx.select_table("t", 77, 0)?.validate()?;
    assert_eq!(
        tx.select_table("t", 77, 0)?.select::<i32>(4096)?,
        Some(4097)
    );
    assert_eq!(tx.select_table("t", 77, 4095)?.select::<i32>(1)?, Some(2));
    Ok(())
}

#[test]
fn lazy_observer_follows_unopened_failed_and_initialized_engines() -> Result<()> {
    use dbreeze::exceptions::{DBreezeErrorCode, DBreezeException};
    let unopened = DBreezeRemoteEngine::new(Configuration::net8());
    let status = unopened.status();
    drop(unopened);
    assert!(status.disposed());
    let failed = DBreezeRemoteEngine::new(Configuration::net8());
    let status = failed.status();
    let first = failed.scheme().err().unwrap();
    let next = failed.get_transaction().err().unwrap();
    let a = DBreezeException::from_io(&first).unwrap();
    assert_eq!(a.code, DBreezeErrorCode::CreateDatabaseFolder);
    assert!(std::ptr::eq(a, DBreezeException::from_io(&next).unwrap()));
    assert_eq!(status.db_is_operable_reason(), "InitDb");
    drop(failed);
    assert_eq!(status.db_is_operable_reason(), "DBreezeEngine.Dispose");
    let db = DBreezeRemoteEngine::new(Default::default());
    let outer = db.status();
    let inner = db.engine()?.status();
    assert!(outer.is_operable() && inner.is_operable());
    drop(db);
    assert!(outer.disposed() && inner.disposed());
    Ok(())
}

#[test]
fn transport_can_observe_open_publish_recreation_and_shutdown() -> Result<()> {
    use std::sync::{OnceLock, mpsc};
    use std::time::Duration;
    struct Observed {
        handler: RemoteTablesHandler,
        status: OnceLock<dbreeze::EngineStatus>,
        opens: AtomicUsize,
        deletes: AtomicUsize,
        closed: AtomicUsize,
    }
    impl Communicator for Observed {
        fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
            let status = self.status.get().unwrap();
            if status.disposed() {
                assert!(!status.is_operable());
                assert_eq!(status.db_is_operable_reason(), "DBreezeEngine.Dispose");
                assert_eq!(request[1], 2);
                self.closed.fetch_add(1, Ordering::Relaxed);
            } else {
                assert!(status.is_operable());
                assert_eq!(status.db_is_operable_reason(), "");
                if request[1] == 1 {
                    self.opens.fetch_add(1, Ordering::Relaxed);
                }
                if request[1] == 3 {
                    self.deletes.fetch_add(1, Ordering::Relaxed);
                }
            }
            self.handler.send(request)
        }
    }
    let transport = Arc::new(Observed {
        handler: RemoteTablesHandler::new(root())?,
        status: OnceLock::new(),
        opens: AtomicUsize::new(0),
        deletes: AtomicUsize::new(0),
        closed: AtomicUsize::new(0),
    });
    let db = DBreezeRemoteEngine::new(config(transport.clone()));
    assert!(transport.status.set(db.status()).is_ok());
    let (done, wait) = mpsc::channel();
    let worker = std::thread::spawn(move || -> Result<()> {
        {
            let mut tx = db.get_transaction()?;
            tx.insert("t", 1, 23)?;
            tx.commit()?;
            tx.remove_all_keys_with_recreation("t")?;
            tx.insert("t", 2, 45)?;
            tx.commit()?;
        }
        drop(db);
        done.send(()).unwrap();
        Ok(())
    });
    let result = wait.recv_timeout(Duration::from_secs(30));
    if matches!(result, Err(mpsc::RecvTimeoutError::Timeout)) {
        panic!("remote status read blocked inside the transport");
    }
    worker.join().unwrap()?;
    // Four internal tables, one user table and a separate session for
    // delete followed by reopening the user table.
    assert_eq!(transport.opens.load(Ordering::Relaxed), 7);
    assert_eq!(transport.deletes.load(Ordering::Relaxed), 1);
    assert_eq!(transport.closed.load(Ordering::Relaxed), 5);
    Ok(())
}

#[test]
fn explicit_handler_disposal_releases_files_and_expires_every_connection() -> Result<()> {
    let path = root();
    let handler = Arc::new(RemoteTablesHandler::new_net8(Some(&path))?);
    let first = handler.connection();
    let second = handler.connection();
    assert_eq!(handler.parse_protocol_net8(None), [255]);
    assert!(!path.exists());
    let open = [1, 1, 1, 0, 0, 0, b't'];
    let reply = first.parse_protocol(&open);
    assert_eq!(reply.len(), 33);
    assert_eq!(second.parse_protocol(&open), reply);
    let mut write = vec![1, 4];
    write.extend_from_slice(&reply[1..9]);
    write.extend(0_i64.to_le_bytes());
    write.extend([1, 4, 5, 6]);
    assert_eq!(first.parse_protocol(&write)[0], 1);
    handler.dispose();
    assert_eq!(fs::read(path.join("t"))?, [4, 5, 6]);
    handler.dispose();
    assert_eq!(handler.parse_protocol(&open), [255]);
    assert_eq!(second.parse_protocol(&write), [255]);
    let reopened = RemoteTablesHandler::new_net8(Some(&path))?;
    assert_eq!(reopened.parse_protocol(&open).len(), 33);
    drop(first);
    drop(second);
    assert_eq!(reopened.parse_protocol(&write)[0], 1);
    Ok(())
}

#[test]
fn failed_directory_creation_consumes_one_table_id() -> Result<()> {
    let path = root();
    let handler = RemoteTablesHandler::new_net8(Some(&path))?;
    fs::create_dir_all(&path)?;
    fs::write(path.join("a"), b"file")?;
    assert_eq!(
        handler.parse_protocol(&[1, 1, 3, 0, 0, 0, b'a', b'/', b'b']),
        [255]
    );
    let reply = handler.parse_protocol(&[1, 1, 1, 0, 0, 0, b'b']);
    assert_eq!(&reply[1..9], &2u64.to_le_bytes());
    assert_eq!(fs::read(path.join("a"))?, b"file");
    Ok(())
}

#[test]
fn dispose_before_open_leaves_the_directory_absent() -> Result<()> {
    let path = root();
    let handler = RemoteTablesHandler::new_net8(Some(&path))?;
    handler.dispose();
    assert_eq!(handler.parse_protocol(&[1, 1, 1, 0, 0, 0, b't']), [255]);
    assert!(!path.exists());
    Ok(())
}

#[test]
fn remote_bm25_opens_only_after_first_deferred_write() -> Result<()> {
    use dbreeze::text_bm25::{Definition, Document};
    for local_writer in [false, true] {
        let home = root();
        let data = home.join("tenant/db");
        let remote = || -> Result<DBreezeEngine> {
            DBreezeEngine::with_config(config(Arc::new(RemoteTablesHandler::new(&home)?)))
        };
        {
            let db = if local_writer {
                DBreezeEngine::open(&data)?
            } else {
                remote()?
            };
            let mut tx = db.get_transaction()?;
            tx.text_bm25_create("s", &Definition::default())?;
            tx.commit()?;
            assert!(!data.join("_DBreezeBM25Indexer").try_exists()?);
            tx.text_bm25_insert_deferred(
                "s",
                Document {
                    id: 1,
                    text: [("body".into(), "remote".into())].into(),
                    ..Default::default()
                },
            )?;
            tx.commit()?;
        }
        let db = remote()?;
        db.wait_for_text_indexing()?;
        assert_eq!(db.get_transaction()?.text_bm25_verify("s")?.count, 1);
        assert!(data.join("_DBreezeBM25Indexer").try_exists()?);
    }
    Ok(())
}
