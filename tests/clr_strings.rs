use dbreeze::{
    DBreezeEngine, Decode, Encode, Key, Result,
    data_types::{
        DataTypesConvertor as C, DbAscii, DbText, DbTextEncoding, DbUnicode, DbUtf8, Utf16String,
        Utf16Unit, to_index,
    },
};

#[test]
fn clr_char_as_key_value_boxed_and_nullable() -> Result<()> {
    assert_eq!(C::convert_value(&None::<Utf16Unit>)?, None);
    assert_eq!(None::<Utf16Unit>.encode()?, [0; 3]);
    for n in 0..=u16::MAX {
        let unit = Utf16Unit(n);
        let canonical = if (0xd800..=0xdfff).contains(&n) {
            0xfffd
        } else {
            n
        };
        let [lo, hi] = canonical.to_le_bytes();
        assert_eq!(unit.key_bytes(&mut [0; 16])?.as_ref(), [lo, hi]);
        assert_eq!(unit.encode()?, [lo, hi]);
        assert_eq!(C::convert_value(&Some(unit))?, Some(vec![1, lo, hi]));
        assert_eq!(to_index(2, &[&Some(unit)])?, [2, lo, hi]);
        assert_eq!(Utf16Unit::decode(&n.to_le_bytes())?, Utf16Unit(canonical));
        assert_eq!(
            Option::<Utf16Unit>::decode(&[255, lo, hi])?,
            Some(Utf16Unit(canonical))
        );
    }
    assert_eq!(
        Utf16Unit::decode(&[0x01, 0xd8, 0, 0xdc])?,
        Utf16Unit(0xd801)
    );
    assert_eq!(Utf16Unit::decode(&[0x01])?, Utf16Unit(0xfffd));
    assert!(Utf16Unit::decode(&[]).is_err());
    for bytes in [&[][..], &[1], &[0, 42, 0], &[1, 42, 0, 0]] {
        assert_eq!(Option::<Utf16Unit>::decode(bytes)?, None);
    }
    Ok(())
}

#[test]
fn raw_text_retains_unpaired_units_until_encoding() -> Result<()> {
    let raw = vec![0xd800, 0x41, 0xdc00, 0xd801, 0xdc00];
    let repaired = [0xfffd, 0x41, 0xfffd, 0xd801, 0xdc00];
    let text = Utf16String(raw.clone());
    let utf8 = DbText::<DbUtf8>::new(Some(raw.clone()));
    let utf16 = DbText::<DbUnicode>::from(Some(raw.clone()));
    let ascii = DbText::<DbAscii>::new(Some(raw.clone()));
    assert_eq!(utf8.get(), Some(raw.as_slice()));
    assert_eq!(utf16.get(), utf8.get());
    assert_eq!(ascii.get(), utf8.get());
    assert_eq!(text.encode()?, "�A�𐐀".as_bytes());
    assert_eq!(utf8.encode()?, text.encode()?);
    assert_eq!(utf16.encode()?, [253, 255, 65, 0, 253, 255, 1, 216, 0, 220]);
    assert_eq!(ascii.encode()?, b"?A???");
    assert_eq!(
        DbText::<DbUnicode>::decode(&utf16.encode()?)?.get(),
        Some(repaired.as_slice())
    );
    assert_eq!(Utf16String::decode(&utf8.encode()?)?.0, repaired);
    assert_eq!(
        DbText::<DbUnicode>::from_bytes(Some(&[0, 216, 1]))?.get(),
        Some([0xfffd, 0xfffd].as_slice())
    );
    Ok(())
}

#[test]
fn null_wrappers_and_empty_wrappers_have_distinct_storage() -> Result<()> {
    fn check<E: DbTextEncoding>() -> Result<()> {
        let db = DBreezeEngine::memory()?;
        let mut tx = db.get_transaction()?;
        let mut text = DbText::<E>::from_bytes(None)?;
        assert_eq!(text.get(), None);
        assert_eq!(text.get_bytes()?, None);
        assert_eq!(C::convert_optional_key(Some(&&text))?, None);
        assert_eq!(C::convert_optional_key::<DbText<E>>(None)?, None);
        assert!(C::convert_key(&text).is_err());
        tx.insert("t", 1, &text)?;
        text.set(Some(Vec::new()));
        assert_eq!(text.get(), Some(&[][..]));
        assert_eq!(C::convert_optional_key(Some(&text))?, Some(vec![]));
        tx.insert("t", 2, &text)?;
        tx.commit()?;
        text.set(None);
        assert!(tx.insert("t", &text, 10).is_err());
        tx.rollback();
        let null = tx.select::<_, DbText<E>>("t", 1)?;
        assert!(null.exists());
        assert!(null.value()?.is_none());
        assert_eq!(
            tx.select::<_, DbText<E>>("t", 2)?.value()?.unwrap().get(),
            Some(&[][..])
        );
        Ok(())
    }
    check::<DbAscii>()?;
    check::<DbUtf8>()?;
    check::<DbUnicode>()
}

#[test]
fn units_collide_only_after_encoding_and_rollback_preserves_the_value() -> Result<()> {
    let db = DBreezeEngine::memory()?;
    let mut tx = db.get_transaction()?;
    tx.insert("keys", Utf16Unit(0xd800), Utf16String(vec![0xdfff]))?;
    tx.commit()?;
    tx.insert("keys", Utf16Unit(0xfffd), "later")?;
    assert_eq!(tx.count("keys")?, 1);
    assert_eq!(
        tx.select::<_, String>("keys", Utf16Unit(0xdc00))?
            .value()?
            .as_deref(),
        Some("later")
    );
    tx.rollback();
    assert_eq!(
        tx.select::<_, Utf16String>("keys", Utf16Unit(0xfffd))?
            .value()?,
        Some(Utf16String(vec![0xfffd]))
    );
    Ok(())
}
