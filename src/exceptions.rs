//! Named DBreeze exceptions inside std::io::Error. The code is retained
//! independently of the English message and the I/O error kind.
use std::{error::Error, fmt, io};

pub type Cause = Box<dyn Error + Send + Sync + 'static>;

macro_rules! codes {
    ($($id:literal => $variant:ident, $net:literal, $message:literal;)+)=>{
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
        #[repr(i32)]
        pub enum DBreezeErrorCode { $($variant=$id,)+ }
        impl DBreezeErrorCode {
            pub const ALL:&'static [Self]=&[$(Self::$variant,)+];
            pub fn name(self)->&'static str{match self{$(Self::$variant=>$net,)+}}
            fn template(self)->&'static str{match self{$(Self::$variant=>$message,)+}}
        }
    }
}
codes! {
0=>Unknown,"UNKNOWN","Unknown mistake occured";
1=>DatabaseNotOperable,"GENERAL_EXCEPTION_DB_NOT_OPERABLE","Database is not operable, please find out the problem and restart the engine! {table}";
2=>DatabaseOperable,"GENERAL_EXCEPTION_DB_OPERABLE","Database operation failed!";
3=>DatabaseUnavailable,"DB_IS_NOT_OPERABLE","Database is not operable, please find out the problem and restart the engine! {table}";
4=>CreateDatabaseFolder,"CREATE_DB_FOLDER_FAILED","Creation of the database folder failed!";
5=>SchemeGetTableWrite,"SCHEME_GET_TABLE_WRITE_FAILED","Getting table \"{table}\" from the schema failed!";
6=>UnknownSchemeProtocol,"SCHEME_FILE_PROTOCOL_IS_UNKNOWN","Scheme file protocol is unknown from the schema failed!";
7=>SchemeDeleteTable,"SCHEME_TABLE_DELETE_FAILED","User table \"{table}\" delete failed!";
8=>SchemeRenameTable,"SCHEME_TABLE_RENAME_FAILED","User table \"{table}\" rename failed!";
9=>EmptyTableName,"TABLE_NAMES_TABLENAMECANTBEEMPTY","Table name can't be empty!";
10=>ReservedTableName,"TABLE_NAMES_TABLENAMECANT_CONTAINRESERVEDSYMBOLS","Table name can not contain reserved symbols like * # @ \\ ^ $ ~ ´";
11=>EmptyTablePattern,"TABLE_PATTERN_CANTBEEMPTY","Table pattern can't be empty!";
12=>InvalidTablePattern,"TABLE_PATTERN_SYMBOLS_AFTER_SHARP","After # must follow / and any other symbol!";
13=>TableNotOperable,"TABLE_IS_NOT_OPEARABLE","Table is not operable!";
14=>Commit,"COMMIT_FAILED","Table \"{table}\" commit failed!";
15=>TransactionalCommit,"TRANSACTIONAL_COMMIT_FAILED","Transaction commit failed on table \"{table}\"!";
16=>Rollback,"ROLLBACK_FAILED","Rollback of the table \"{table}\" failed!";
17=>TransactionalRollback,"TRANSACTIONAL_ROLLBACK_FAILED","Transaction rollback failed on the table \"{table}\"!";
18=>RollbackNotOperable,"ROLLBACK_NOT_OPERABLE","Rollback of the file \"{table}\" is not operable!";
19=>PrepareRollbackFile,"PREPARE_ROLLBACK_FILE_FAILED","Rollback file \"{table}\" preparation failed!";
20=>KeyTooLong,"KEY_IS_TOO_LONG","Key is too long, maximal key size is: 65535!";
21=>RecreateTable,"RECREATE_TABLE_FAILED","Table \"{table}\" re-creation failed!";
22=>RestoreRollbackData,"RESTORE_ROLLBACK_DATA_FAILED","Restore rollback file \"{table}\" failed!";
23=>CleanRollbackFiles,"CLEAN_ROLLBACK_FILES_FOR_FINISHED_TRANSACTIONS_FAILED","Transaction journal couldn't clean rollback files of the finished transactions!";
24=>TransactionMissing,"TRANSACTION_DOESNT_EXIST","Transaction doesn't exist anymore!";
25=>TransactionWrongThread,"TRANSACTION_CANBEUSED_FROM_ONE_THREAD","One transaction can be used from one thread only!";
26=>TransactionDeadlock,"TRANSACTION_IN_DEADLOCK","Transaction is in a deadlock state and will be terminated. To avoid such case use Transaction.SynchronizeTables!";
27=>RegisterTableWrite,"TRANSACTION_TABLE_WRITE_REGISTRATION_FAILED","Transaction registration table for Write failed!";
28=>GetTransaction,"TRANSACTION_GETTING_TRANSACTION_FAILED","getting transaction failed!";
29=>ReserveTables,"TRANSACTION_TABLES_RESERVATION_FAILED","Reservation tables for modification or synchronized read failed! Use SynchronizeTables before any modification!";
30=>AlreadySynchronized,"TRANSACTION_TABLES_RESERVATION_CANBEDONE_ONCE","Reservation tables for modification or synchronized read failed! Only one synchronization call permitted per transaction!";
31=>EmptyReservation,"TRANSACTION_TABLES_RESERVATION_LIST_MUSTBEFILLED","Reservation tables for modification or synchronized read failed! Synchronization list must be filled!";
32=>UnsupportedType,"UNSUPPORTED_DATATYPE","Unsupported data type \"{table}\"!";
33=>UnsupportedValue,"UNSUPPORTED_DATATYPE_VALUE","Unsupported data type value \"{table}\"!";
34=>NullKey,"KEY_CANT_BE_NULL","Key can't be NULL!";
35=>NullPartialValue,"PARTIAL_VALUE_CANT_BE_NULL","Partial value can't be NULL!";
36=>DifferentKeySizes,"KEYS_IN_TABLES_HAVE_DIFFERENT_SIZE","Keys in tables have different sizes!";
37=>XmlSerialization,"XML_SERIALIZATION_ERROR","XML serialization error!";
38=>XmlDeserialization,"XML_DESERIALIZATION_ERROR","XML deserialization error!";
39=>MJsonSerialization,"MJSON_SERIALIZATION_ERROR","Microsoft JSON serialization error!";
40=>MJsonDeserialization,"MJSON_DESERIALIZATION_ERROR","Microsoft JSON deserialization error!";
41=>CustomSerialization,"CUSTOM_SERIALIZATION_ERROR","Custom serialization error!";
42=>CustomDeserialization,"CUSTOM_DESERIALIZATION_ERROR","Custom deserialization error!";
43=>ReadOnlyNestedTable,"DBINTABLE_CHANGEDATA_FROMSELECTVIEW","Changing data after SelectTable is not permitted, use InsertTable instead!";
44=>DynamicBlockTooLarge,"DYNAMIC_DATA_BLOCK_VALUE_IS_BIG","Value is too big, more then Int32.MaxValue!";
45=>CreateBackupFolder,"BACKUP_FOLDER_CREATE_FAILED","Backup folder creation has failed";
46=>StaleTableLinks,"TABLE_WAS_CHANGED_LINKS_ARE_NOT_ACTUAL","Table was changed (Table Recrete, Table RestoreTableFromTheOtherTable), links are not actual, repeat reading operation!";
47=>Resources,"DBREEZE_RESOURCES_CONCERNING","DBreeze.DbreezeResources err: \"{table}\"!";
48=>NestedTransaction,"TRANSACTION_NESTED_NOT_ALLOWED","NESTED TRANSACTIONS ARE NOT ALLOWED";
49=>InactiveTransaction,"ROW_TRANSACTION_IS_NOT_ACTIVE","ROW READ REQUIRES AN ACTIVE TRANSACTION. Load the required data before disposing the transaction.";
}

/// The original result of a CLR exception's ToString, including the type
/// name and stack if present. Pass this as a cause to keep lone surrogates
/// and avoid constructing a platform-specific stack trace in Rust.
#[derive(Debug)]
pub struct ClrExceptionText(pub Vec<u16>);
impl fmt::Display for ClrExceptionText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use fmt::Write;
        for c in char::decode_utf16(self.0.iter().copied()) {
            f.write_char(c.unwrap_or(char::REPLACEMENT_CHARACTER))?;
        }
        Ok(())
    }
}
impl Error for ClrExceptionText {}

#[derive(Debug)]
enum Message {
    Text(String),
    Units(ClrExceptionText),
}
impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(s) => f.write_str(s),
            Self::Units(s) => fmt::Display::fmt(s, f),
        }
    }
}
impl Message {
    fn utf16(&self) -> std::borrow::Cow<'_, [u16]> {
        match self {
            Self::Text(s) => std::borrow::Cow::Owned(s.encode_utf16().collect()),
            Self::Units(s) => std::borrow::Cow::Borrowed(&s.0),
        }
    }

    fn interpolate(template: &str, detail: &[u16]) -> Self {
        let Some((before, after)) = template.split_once("{table}") else {
            return Self::Text(template.to_owned());
        };
        let mut units = Vec::with_capacity(before.len() + detail.len() + after.len());
        units.extend(before.encode_utf16());
        units.extend_from_slice(detail);
        units.extend(after.encode_utf16());
        Self::Units(ClrExceptionText(units))
    }

    // The rendered exception is literal data. Braces in names and JSON
    // must not be interpreted as a second composite format string.
    fn registration(cause: &Cause) -> Self {
        let prefix = DBreezeErrorCode::RegisterTableWrite.template();
        if let Some(raw) = cause.downcast_ref::<ClrExceptionText>() {
            let mut units = Vec::with_capacity(prefix.len() + 1 + raw.0.len());
            units.extend(prefix.encode_utf16());
            units.push(b' ' as u16);
            units.extend_from_slice(&raw.0);
            return Self::Units(ClrExceptionText(units));
        }
        let mut text = format!("{prefix} ");
        // A custom Display can fail. The type name of an erased Rust
        // error is unavailable, but the original boxed error is retained.
        let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fmt::write(&mut text, format_args!("{cause}"))
        }));
        if !matches!(rendered, Ok(Ok(()))) {
            text.truncate(prefix.len() + 1);
            text.push_str("System.Exception");
        }
        Self::Text(text)
    }
}

#[derive(Debug)]
pub struct DBreezeException {
    pub code: DBreezeErrorCode,
    message: Message,
    cause: Option<Cause>,
}
#[derive(Debug)]
pub struct TableNotOperableException {
    message: Message,
    cause: Option<Cause>,
}
macro_rules! exception {
    ($name:ident,$default:literal,$($field:ident:$init:expr),*)=>{
        impl Default for $name{
            fn default()->Self {Self::new($default)}
        }
        impl $name{
            pub fn new(message:impl Into<String>)->Self{
                Self{message:Message::Text(message.into()),cause:None,$($field:$init),*}
            }
            /// Construct from an optional CLR string. Null selects the
            /// default exception message. The empty string stays empty.
            pub fn from_utf16(message:Option<&[u16]>,cause:Option<Cause>)->Self{
                let message=match message{
                    Some(units)=>Message::Units(ClrExceptionText(units.to_vec())),
                    None=>Message::Text($default.to_owned()),
                };
                Self{message,cause,$($field:$init),*}
            }
            /// Lossless CLR message, including unpaired surrogates.
            pub fn message_utf16(&self)->std::borrow::Cow<'_,[u16]>{self.message.utf16()}
            pub fn with_source(message:impl Into<String>,cause:impl Into<Cause>)->Self{
                Self{cause:Some(cause.into()),..Self::new(message)}
            }
        }
        impl fmt::Display for $name{
            fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{fmt::Display::fmt(&self.message,f)}
        }
        impl Error for $name{
            fn source(&self)->Option<&(dyn Error+'static)>{
                self.cause.as_deref().map(|e|e as &(dyn Error+'static))
            }
        }
        impl From<$name> for io::Error {
            fn from(e:$name)->Self{io::Error::other(e)}
        }
    }
}
exception!(DBreezeException,"Exception of type 'DBreeze.Exceptions.DBreezeException' was thrown.",code:DBreezeErrorCode::Unknown);
exception!(
    TableNotOperableException,
    "Exception of type 'DBreeze.Exceptions.TableNotOperableException' was thrown.",
);

impl DBreezeException {
    /// Downcast a DBreeze error without parsing the message. Native I/O
    /// failures and unclassified format errors return None.
    pub fn from_io(error: &io::Error) -> Option<&Self> {
        // A lazy engine must replay the original error to concurrent
        // callers, including causes that cannot be cloned.
        let mut current = error;
        while let Some(shared) = current
            .get_ref()?
            .downcast_ref::<std::sync::Arc<io::Error>>()
        {
            current = shared.as_ref();
        }
        current.get_ref()?.downcast_ref()
    }
    // The full CLR stack trace is process-specific. Match the first line
    // of Exception.ToString() and keep its unformatted Message as the cause.
    pub(crate) fn unreserved_write(name: &str) -> io::Result<Self> {
        let detail = format!(
            "Put table \"{name}\" into tran.SynchronizeTables statement, because it will be modified"
        );
        let text = format!("System.Exception: {detail}");
        let mut failure = Self::throw(DBreezeErrorCode::RegisterTableWrite, "", Some(text.into()))?;
        failure.cause = Some(detail.into());
        Ok(failure)
    }
    /// Reproduce the 1.144 Throw overloads, retaining the original cause.
    pub fn throw(code: DBreezeErrorCode, detail: &str, cause: Option<Cause>) -> io::Result<Self> {
        Ok(Self::make(code, cause, !detail.is_empty(), |template| {
            Message::Text(template.replace("{table}", detail))
        }))
    }
    /// Preserve CLR code units and the default switch branch for unnamed
    /// enum numbers.
    pub fn throw_net8(
        code: impl Into<crate::data_types::EnumValue<DBreezeErrorCode>>,
        detail: Option<&[u16]>,
        cause: Option<Cause>,
    ) -> io::Result<Self> {
        let code = code.into().variant().unwrap_or(DBreezeErrorCode::Unknown);
        let detail = detail.unwrap_or_default();
        Ok(Self::make(code, cause, !detail.is_empty(), |template| {
            Message::interpolate(template, detail)
        }))
    }
    fn make(
        code: DBreezeErrorCode,
        cause: Option<Cause>,
        has_detail: bool,
        render: impl FnOnce(&str) -> Message,
    ) -> Self {
        use DBreezeErrorCode::*;
        let message = match (code, cause.as_ref()) {
            (RegisterTableWrite, Some(source)) => Message::registration(source),
            (DatabaseOperable, _) if has_detail => render("{table}"),
            (TableNotOperable, _) if has_detail => render("Table \"{table}\" is not operable!"),
            _ => render(code.template()),
        };
        Self {
            code,
            message,
            cause,
        }
    }
    pub fn from_code(code: DBreezeErrorCode) -> io::Result<Self> {
        Self::throw(code, "", None)
    }
    pub fn from_cause(cause: impl Into<Cause>) -> io::Result<Self> {
        Self::throw(DBreezeErrorCode::DatabaseOperable, "", Some(cause.into()))
    }
}
impl DBreezeErrorCode {
    pub(crate) fn require(self, ok: bool) -> io::Result<()> {
        if ok {
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            DBreezeException::from_code(self)?,
        ))
    }
    pub(crate) fn wrap(self, source: io::Error) -> io::Error {
        let kind = source.kind();
        match DBreezeException::throw(self, "", Some(Box::new(source))) {
            Ok(error) => io::Error::new(kind, error),
            Err(error) => error,
        }
    }
}
