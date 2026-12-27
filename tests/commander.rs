use dbreeze::{
    Result,
    remote::{
        CommanderError, Communicator, FileKind::*, Net8RemoteInstanceCommander as Client, Remote,
    },
};
use std::{
    io,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Peer {
    sent: Mutex<Vec<Vec<u8>>>,
    reply: Mutex<Option<Vec<u8>>>,
}
impl Peer {
    fn returning(&self, reply: &[u8]) {
        *self.reply.lock().unwrap() = Some(reply.to_vec());
    }
    fn count(&self) -> usize {
        self.sent.lock().unwrap().len()
    }
}
impl Communicator for Peer {
    fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
        self.sent.lock().unwrap().push(request.to_vec());
        self.reply
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| io::Error::other("lost response"))
    }
}
fn opened(peer: &Arc<Peer>) -> Result<Client> {
    let mut c = Client::new(Remote(peer.clone()));
    let mut packet = vec![1];
    for n in [-7_i64, 1, 2, 3] {
        packet.extend(n.to_le_bytes());
    }
    peer.returning(&packet);
    c.open_remote_table(Some("name"))?;
    Ok(c)
}
fn error<T>(result: Result<T>) -> CommanderError {
    CommanderError::from_io(&result.err().expect("expected an error")).unwrap()
}

#[test]
fn invalid_arguments_do_not_reach_the_peer() -> Result<()> {
    let peer = Arc::new(Peer::default());
    let mut c = Client::new(Remote(peer.clone()));
    assert_eq!(
        error(c.read(Data, None, -1, 0)),
        CommanderError::InvalidOperation
    );
    assert_eq!(
        error(c.open_remote_table(None)),
        CommanderError::ArgumentNull("tableName")
    );
    assert_eq!(peer.count(), 0);
    let mut c = opened(&peer)?;
    c.set_position(Rollback, -1);
    assert_eq!(
        error(c.write(Rollback, None, -1, 1, true)),
        CommanderError::ArgumentNull("array")
    );
    assert_eq!(
        error(c.read(Rollback, Some(&mut [0]), 1, 1)),
        CommanderError::ArgumentOutOfRange("offset/count")
    );
    assert_eq!(
        error(c.read(Rollback, Some(&mut [0]), 1, 0)),
        CommanderError::ArgumentOutOfRange("position")
    );
    c.set_position(Data, i64::MAX);
    assert_eq!(
        error(c.write(Data, Some(&[1]), 0, 1, false)),
        CommanderError::ArgumentOutOfRange("position/count")
    );
    c.open_remote_table(Some("name"))?;
    assert_eq!(c.position(Data), i64::MAX);
    assert_eq!(peer.count(), 1);
    Ok(())
}

#[test]
fn response_bounds_are_checked_before_publishing_results() -> Result<()> {
    for file in [Data, Rollback, RollbackHelper] {
        let peer = Arc::new(Peer::default());
        let mut c = opened(&peer)?;
        let mut dest = [8; 4];
        c.set_position(file, i64::MAX);
        for (reply, expected) in [
            (&[1, 2, 3][..], CommanderError::InvalidOperation),
            (&[1, 42][..], CommanderError::InvalidData),
        ] {
            peer.returning(reply);
            assert_eq!(error(c.read(file, Some(&mut dest), 1, 1)), expected);
            assert_eq!(dest, [8; 4]);
            assert_eq!(c.position(file), i64::MAX);
        }
        peer.returning(&[1]);
        assert_eq!(c.read(file, Some(&mut dest), 1, 2)?, 0);
        c.set_position(file, i64::MAX - 1);
        peer.returning(&[1, 42]);
        assert_eq!(c.read(file, Some(&mut dest), 1, 2)?, 1);
        assert_eq!(dest, [8, 42, 8, 8]);
        assert_eq!(c.position(file), i64::MAX);
        c.set_position(file, 8);
        peer.returning(&[1, 255, 255, 255, 255, 255, 255, 255, 255]);
        assert_eq!(
            error(c.write(file, Some(&[0, 7, 9]), 1, 2, true)),
            CommanderError::InvalidData
        );
        assert_eq!(c.length(file), file as i64 + 1);
        assert_eq!(c.position(file), 8);
        peer.returning(&[1, 2]);
        assert_eq!(
            error(c.rollback_file_recreate()),
            CommanderError::InvalidData
        );
        assert_eq!(c.length(Rollback), 2);
    }
    Ok(())
}

fn uncertain(c: &mut Client) -> Result<()> {
    c.close_remote_table()?;
    assert_eq!(
        error(c.delete_remote_table()),
        CommanderError::InvalidOperation
    );
    assert_eq!(error(c.flush(Data)), CommanderError::InvalidOperation);
    assert_eq!(
        error(c.open_remote_table(None)),
        CommanderError::ArgumentNull("tableName")
    );
    assert_eq!(
        error(c.open_remote_table(Some("name"))),
        CommanderError::InvalidOperation
    );
    assert_eq!(
        error(c.open_remote_table_utf16(Some(&[1]))),
        CommanderError::InvalidOperation
    );
    assert_eq!(
        error(c.read(Data, None, -1, 0)),
        CommanderError::InvalidOperation
    );
    Ok(())
}

#[test]
fn invalid_open_leaves_all_three_streams_unchanged_and_sends_no_close() -> Result<()> {
    for invalid in [Data, Rollback, RollbackHelper] {
        let peer = Arc::new(Peer::default());
        let mut c = opened(&peer)?;
        peer.returning(&[1]);
        c.close_remote_table()?;
        let mut packet = vec![1];
        packet.extend(9_u64.to_le_bytes());
        for file in [Data, Rollback, RollbackHelper] {
            c.set_position(file, 12 + file as i64);
            packet.extend(if file == invalid { -1_i64 } else { i64::MAX }.to_le_bytes());
        }
        peer.returning(&packet);
        assert_eq!(
            error(c.open_remote_table(Some("other"))),
            CommanderError::InvalidData
        );
        for file in [Data, Rollback, RollbackHelper] {
            assert_eq!(c.length(file), 1 + file as i64);
            assert_eq!(c.position(file), 12 + file as i64);
        }
        uncertain(&mut c)?;
        drop(c);
        assert_eq!(peer.count(), 3);
        let mut native = dbreeze::remote::RemoteInstanceCommander::new(Remote(peer.clone()));
        peer.returning(&packet);
        assert!(native.open_remote_table("other").is_err());
        assert!(native.open_remote_table("other").is_err());
        drop(native);
        assert_eq!(peer.count(), 4);
    }
    Ok(())
}

#[test]
fn unconfirmed_ownership_change_cannot_be_retried() -> Result<()> {
    for command in 1..=3 {
        let peer = Arc::new(Peer::default());
        let mut c = if command == 1 {
            Client::new(Remote(peer.clone()))
        } else {
            opened(&peer)?
        };
        c.set_position(RollbackHelper, 73);
        let lost = match command {
            1 => c.open_remote_table(Some("name")),
            2 => c.close_remote_table(),
            _ => c.delete_remote_table(),
        };
        assert_eq!(lost.unwrap_err().to_string(), "lost response");
        uncertain(&mut c)?;
        assert_eq!(c.position(RollbackHelper), 73);
        assert_eq!(c.length(RollbackHelper), if command == 1 { 0 } else { 3 });
        drop(c);
        assert_eq!(peer.count(), if command == 1 { 1 } else { 2 });
    }
    Ok(())
}

#[test]
fn same_wire_bytes_do_not_merge_distinct_clr_names() -> Result<()> {
    let peer = Arc::new(Peer::default());
    let mut c = Client::new(Remote(peer.clone()));
    let mut response = [0; 33];
    response[0] = 1;
    peer.returning(&response);
    c.open_remote_table_utf16(Some(&[0xd800]))?;
    c.open_remote_table_utf16(Some(&[0xd800]))?;
    assert_eq!(
        error(c.open_remote_table(Some("�"))),
        CommanderError::InvalidOperation
    );
    assert_eq!(
        error(c.open_remote_table_utf16(Some(&[0xdfff]))),
        CommanderError::InvalidOperation
    );
    assert_eq!(peer.count(), 1);
    assert_eq!(
        peer.sent.lock().unwrap()[0],
        [1, 1, 3, 0, 0, 0, 0xef, 0xbf, 0xbd]
    );
    peer.returning(&[1]);
    c.close_remote_table()?;
    peer.returning(&response);
    c.open_remote_table(Some("🌍"))?;
    c.open_remote_table_utf16(Some(&[0xd83c, 0xdf0d]))?;
    assert_eq!(peer.count(), 3);
    Ok(())
}
