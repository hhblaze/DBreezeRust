use dbreeze::{
    Result,
    exceptions::{DBreezeErrorCode as Code, DBreezeException},
    user_tables::*,
    utils::FieldError,
};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn names_require_paired_surrogates_while_masks_preserve_every_code_unit() -> Result<()> {
    for unit in 0..=u16::MAX {
        let input = [unit];
        let name = user_table_name_is_ok_net8(Some(&input));
        let mask = user_table_pattern_is_ok_net8(Some(&input));
        if let Some(ch) = char::from_u32(u32::from(unit)) {
            let word = ch.to_string();
            assert_eq!(name.is_ok(), user_table_name_is_ok(&word).is_ok());
            assert_eq!(mask.is_ok(), user_table_pattern_is_ok(&word).is_ok());
        } else {
            assert!(
                name.unwrap_err()
                    .get_ref()
                    .unwrap()
                    .is::<TableNameEncodingError>()
            );
            assert_eq!(mask?, input);
        }
    }
    let raw = [0xd800, 42, 35, 0xdc00];
    assert_eq!(user_table_pattern_is_ok_net8(Some(&raw))?, &raw[..2]);
    assert!(patterns_intersect_net8(Some(&raw), Some(&[0xd800, 25]))?);
    assert!(!patterns_intersect_net8(Some(&raw), Some(&[0xd801, 25]))?);
    for value in [&raw[..], &[42, 0xd801][..]] {
        assert!(
            user_table_name_is_ok_net8(Some(value))
                .unwrap_err()
                .get_ref()
                .unwrap()
                .is::<TableNameEncodingError>()
        );
    }
    user_table_name_is_ok_net8(Some(&[0xd801, 0xdc00, 0xfffd]))?;
    Ok(())
}

#[test]
fn raw_wildcards_reproduce_validation_and_direct_comparison() -> Result<()> {
    let bad = units("#");
    let good = units("#/x");
    let dollar = units("$");
    let malformed = units("#unvalidated/x");
    let error = user_table_pattern_is_ok_net8(Some(&bad)).unwrap_err();
    assert_eq!(
        DBreezeException::from_io(&error).unwrap().code,
        Code::InvalidTablePattern
    );
    assert_eq!(
        FieldError::from_io(&patterns_intersect_net8(Some(&bad), Some(&good)).unwrap_err()),
        Some(FieldError::IndexOutOfRange)
    );
    assert!(patterns_intersect_net8(Some(&malformed), Some(&good))?);
    assert!(patterns_intersect_net8(Some(&dollar), Some(&bad))?);
    assert!(!patterns_intersect_net8(Some(&bad), Some(&dollar))?);
    let list = [Some(&bad[..]), None];
    let single = [Some(&dollar[..])];
    assert!(table_names_intersect_net8(Some(&list), Some(&single))?);
    assert!(table_names_intersect_net8(Some(&single), Some(&list))?);
    Ok(())
}

#[test]
fn null_lists_and_members_respect_evaluation_order() -> Result<()> {
    let key = units("x");
    let keys = [Some(&key[..]), None];
    assert!(table_names_contains_net8(Some(&keys), Some(&key))?);
    assert!(!table_names_contains_net8(Some(&[]), None)?);
    assert!(!table_names_intersect_net8(Some(&keys), Some(&[]))?);
    for e in [
        user_table_name_is_ok_net8(None).unwrap_err(),
        user_table_pattern_is_ok_net8(None).unwrap_err(),
        patterns_intersect_net8(Some(&key), None).unwrap_err(),
        table_names_contains_net8(Some(&keys), Some(&[])).unwrap_err(),
        table_names_intersect_net8(Some(&[None]), Some(&keys)).unwrap_err(),
    ] {
        assert_eq!(FieldError::from_io(&e), Some(FieldError::NullReference));
    }
    for e in [
        table_names_contains_net8(None, None).unwrap_err(),
        table_names_intersect_net8(Some(&[]), None).unwrap_err(),
    ] {
        assert_eq!(FieldError::from_io(&e), Some(FieldError::ArgumentNull));
    }
    Ok(())
}
