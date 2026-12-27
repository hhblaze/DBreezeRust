use dbreeze::{
    DBreezeEngine, Result,
    exceptions::{DBreezeErrorCode as Code, DBreezeException, TableNotOperableException},
};
use std::{error::Error, io::Error as IoError};

#[test]
fn factory_matches_pinned_assembly() {
    let mut report = String::new();
    fn append(report: &mut String, key: String, result: Result<DBreezeException>) {
        let e = result.unwrap();
        report.push_str(&format!(
            "{key} DBreezeException {} [{e}]\n",
            u8::from(e.source().is_some())
        ));
    }
    let cause = || IoError::other("System.InvalidOperationException: test");
    let msg = "T{1}Ж";
    append(
        &mut report,
        "db-msg".to_owned(),
        Ok(DBreezeException::new(msg)),
    );
    append(
        &mut report,
        "db-cause".to_owned(),
        Ok(DBreezeException::with_source(msg, cause())),
    );
    for (name, e) in [
        ("table-msg", TableNotOperableException::new(msg)),
        (
            "table-cause",
            TableNotOperableException::with_source(msg, cause()),
        ),
    ] {
        report.push_str(&format!(
            "{name} TableNotOperableException {} [{e}]\n",
            u8::from(e.source().is_some())
        ));
    }
    let mut emit = |key: String, result: Result<DBreezeException>| append(&mut report, key, result);
    emit("inner".to_string(), DBreezeException::from_cause(cause()));
    for &code in Code::ALL {
        let key = format!("{} {}", code as i32, code.name());
        emit(format!("{key} default"), DBreezeException::from_code(code));
        emit(
            format!("{key} cause"),
            DBreezeException::throw(code, "", Some(Box::new(cause()))),
        );
        emit(
            format!("{key} message"),
            DBreezeException::throw(code, "T{1}Ж", Some(Box::new(cause()))),
        );
    }
    let report = format!(
        "empty DBreezeException 0 [{}]\ntable TableNotOperableException 0 [{}]\n{report}",
        DBreezeException::default(),
        TableNotOperableException::default()
    );
    assert_eq!(Code::ALL.len(), 50);
    assert_eq!(report, include_str!("errors.txt").replace("\r\n", "\n"));
}
#[test]
fn direct_constructors_and_io_keep_source() {
    let a = TableNotOperableException::with_source("table", IoError::other("reason"));
    let b = DBreezeException::with_source("database", a);
    let e: IoError = b.into();
    let detail = DBreezeException::from_io(&e).unwrap();
    assert_eq!(detail.source().unwrap().to_string(), "table");
    assert_eq!(
        detail.source().unwrap().source().unwrap().to_string(),
        "reason"
    );
    assert!(DBreezeException::from_io(&IoError::other("native")).is_none());
}
#[test]
fn engine_classifies_errors_without_parsing_strings() -> Result<()> {
    let e = DBreezeEngine::memory()?;
    let mut tx = e.get_transaction()?;
    fn code(e: IoError) -> Code {
        DBreezeException::from_io(&e).unwrap().code
    }
    assert_eq!(
        code(e.get_transaction().err().unwrap()),
        Code::NestedTransaction
    );
    assert_eq!(
        code(tx.synchronize_tables(&[]).unwrap_err()),
        Code::EmptyReservation
    );
    assert_eq!(
        code(tx.synchronize_tables(&["x"]).unwrap_err()),
        Code::AlreadySynchronized
    );
    assert_eq!(
        code(tx.insert("x", vec![0u8; 65536], 42).unwrap_err()),
        Code::KeyTooLong
    );
    assert_eq!(
        code(dbreeze::user_tables::user_table_name_is_ok("x*").unwrap_err()),
        Code::ReservedTableName
    );
    assert_eq!(
        code(dbreeze::user_tables::user_table_pattern_is_ok("x#").unwrap_err()),
        Code::InvalidTablePattern
    );
    Ok(())
}

#[test]
fn nullable_messages_and_unknown_codes_match_the_reference() -> Result<()> {
    use dbreeze::data_types::EnumValue;
    let input = [0xd800, 0, 123, 48, 125, 0xdc00];
    let direct = TableNotOperableException::from_utf16(Some(&input), None);
    assert_eq!(&*direct.message_utf16(), input);
    assert_eq!(direct.to_string(), "�\0{0}�");
    assert_eq!(
        DBreezeException::from_utf16(None, None).to_string(),
        DBreezeException::default().to_string()
    );
    assert_eq!(
        DBreezeException::from_utf16(Some(&[]), None).to_string(),
        ""
    );
    let coded = DBreezeException::throw_net8(Code::Commit, Some(&input), None)?;
    let mut expected: Vec<_> = "Table \"".encode_utf16().collect();
    expected.extend(input);
    expected.extend("\" commit failed!".encode_utf16());
    assert_eq!(coded.message_utf16().as_ref(), expected);
    for other in [i32::MIN, -1, 50, i32::MAX] {
        let value = EnumValue::<Code>::from_raw(other);
        let e = DBreezeException::throw_net8(
            value,
            Some(&input),
            Some(Box::new(IoError::other("cause"))),
        )?;
        assert_eq!(e.code, Code::Unknown);
        assert_eq!(e.source().unwrap().to_string(), "cause");
        assert_eq!(
            e.to_string(),
            DBreezeException::from_code(Code::Unknown)?.to_string()
        );
    }
    Ok(())
}

#[test]
fn registration_preserves_literal_braces_and_the_original_source() -> Result<()> {
    use dbreeze::exceptions::ClrExceptionText;
    let code = Code::RegisterTableWrite;
    let prefix = "Transaction registration table for Write failed!";
    assert_eq!(DBreezeException::from_code(code)?.to_string(), prefix);
    for text in ["{", "}", "JSON {\"key\":2}", "{{{0}}}", "{0,3}"] {
        let cause = IoError::other(text);
        let e = DBreezeException::throw(code, "", Some(Box::new(cause)))?;
        assert_eq!(e.to_string(), format!("{prefix} {text}"));
        assert_eq!(e.source().unwrap().to_string(), text);
    }
    let raw = vec![123, 123, 0xd800, 125, 125];
    let cause = ClrExceptionText(raw.clone());
    let e = DBreezeException::throw(code, "not used {0}", Some(Box::new(cause)))?;
    assert!(e.message_utf16().ends_with(&raw));
    let retained = e
        .source()
        .unwrap()
        .downcast_ref::<ClrExceptionText>()
        .unwrap();
    assert_eq!(retained.0, raw);
    let ordinary = DBreezeException::throw(
        Code::Commit,
        "{{name}}",
        Some(Box::new(IoError::other("{}"))),
    )?;
    assert!(ordinary.to_string().contains("{{name}}"));
    Ok(())
}

#[test]
fn broken_display_does_not_replace_the_registration_error() -> Result<()> {
    #[derive(Debug)]
    struct Broken;
    impl std::fmt::Display for Broken {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("partial")?;
            Err(std::fmt::Error)
        }
    }
    impl Error for Broken {}
    let e = DBreezeException::throw(Code::RegisterTableWrite, "", Some(Box::new(Broken)))?;
    assert!(e.source().unwrap().is::<Broken>());
    assert_eq!(
        e.to_string(),
        "Transaction registration table for Write failed! System.Exception"
    );
    Ok(())
}

#[test]
fn unreserved_braced_name_terminates_only_the_failed_transaction() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    for name in ["right{0}", "right{{x}}", "right}", "right{"] {
        let mut tx = db.get_transaction()?;
        tx.insert("left", 1, 42)?;
        let error = tx.insert(name, 2, 99).unwrap_err();
        let db_error = DBreezeException::from_io(&error).unwrap();
        assert_eq!(db_error.code, Code::RegisterTableWrite);
        let cause = db_error.source().unwrap().to_string();
        assert!(cause.contains(name));
        assert_eq!(
            db_error.to_string(),
            format!("Transaction registration table for Write failed! System.Exception: {cause}")
        );
        assert!(tx.is_terminated());
        let mut next = db.get_transaction()?;
        next.synchronize_tables(&["left", name])?;
        assert!(!next.select::<_, i32>("left", 1)?.exists());
        next.insert("left", 3, 10)?;
        next.insert(name, 2, 20)?;
        next.commit()?;
    }
    Ok(())
}
