//! Fold property names only when the target type declares struct fields.
//! Dictionary keys remain data, and integer fields retain their JSON token syntax.
use serde::de::{DeserializeSeed, Deserializer, IntoDeserializer, MapAccess, SeqAccess, Visitor};
use std::fmt;

pub(super) struct Input<D>(pub D);
type Fields = &'static [&'static str];
struct Members<V>(V, Fields);

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for Input<S> {
    type Value = S::Value;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        self.0.deserialize(Input(d))
    }
}
impl<'de, A: MapAccess<'de>> MapAccess<'de> for Members<A> {
    type Error = A::Error;
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        if self.1.is_empty() {
            return self.0.next_key_seed(seed);
        }
        let Some(key) = self.0.next_key::<String>()? else {
            return Ok(None);
        };
        let name = self
            .1
            .iter()
            .copied()
            .find(|f| crate::casing::ordinal_ignore_case(f, &key));
        match name {
            Some(field) => seed.deserialize(field.into_deserializer()).map(Some),
            None => seed.deserialize(key.into_deserializer()).map(Some),
        }
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        self.0.next_value_seed(Input(seed))
    }
    fn size_hint(&self) -> Option<usize> {
        self.0.size_hint()
    }
}
impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for Input<A> {
    type Error = A::Error;
    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        self.0.next_element_seed(Input(seed))
    }
    fn size_hint(&self) -> Option<usize> {
        self.0.size_hint()
    }
}
impl<'de, V: Visitor<'de>> Visitor<'de> for Members<V> {
    type Value = V::Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.expecting(f)
    }
    fn visit_map<A: MapAccess<'de>>(self, a: A) -> Result<Self::Value, A::Error> {
        self.0.visit_map(Members(a, self.1))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, a: A) -> Result<Self::Value, A::Error> {
        if !self.1.is_empty() {
            return Err(serde::de::Error::custom("MJSON object expected"));
        }
        self.0.visit_seq(Input(a))
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        self.0.visit_some(Input(d))
    }
    fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        self.0.visit_none()
    }
    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        self.0.visit_newtype_struct(Input(d))
    }
}

macro_rules! delegate{
    ($($method:ident),*)=>{$(
        fn $method<V:Visitor<'de>>(self,v:V)->Result<V::Value,Self::Error>{self.0.$method(v)}
    )*}
}
// serde_json represents the JSON token -0 as a float, but the CLR
// accepts it for signed integers. Read the validated token by reference
// so -0.0, -0e0 and quoted numbers still fail without allocating a DOM.
macro_rules! signed {
    ($($method:ident => $visit:ident($ty:ty)),+ $(,)?)=>{$(
        fn $method<V:Visitor<'de>>(self,v:V)->Result<V::Value,Self::Error>{
            let raw: &'de serde_json::value::RawValue=serde::Deserialize::deserialize(self.0)?;
            let n=raw.get().parse::<$ty>().map_err(serde::de::Error::custom)?;
            v.$visit(n)
        }
    )+}
}
impl<'de, D: Deserializer<'de>> Deserializer<'de> for Input<D> {
    type Error = D::Error;
    delegate!(
        deserialize_any,
        deserialize_bool,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_unit,
        deserialize_identifier,
        deserialize_ignored_any,
        deserialize_i128,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_u128,
        deserialize_f32,
        deserialize_f64
    );
    signed!(
        deserialize_i8=>visit_i8(i8), deserialize_i16=>visit_i16(i16),
        deserialize_i32=>visit_i32(i32), deserialize_i64=>visit_i64(i64),
    );
    fn deserialize_char<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Self::Error> {
        let c = <char as serde::Deserialize>::deserialize(self.0)?;
        if c.len_utf16() != 1 {
            return Err(serde::de::Error::custom(
                ".NET char requires one UTF-16 unit",
            ));
        }
        v.visit_char(c)
    }
    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        v: V,
    ) -> Result<V::Value, Self::Error> {
        self.0.deserialize_unit_struct(name, v)
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: Fields,
        v: V,
    ) -> Result<V::Value, Self::Error> {
        self.0.deserialize_enum(name, variants, v)
    }
    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Self::Error> {
        self.0.deserialize_option(Members(v, &[]))
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        v: V,
    ) -> Result<V::Value, Self::Error> {
        self.0.deserialize_newtype_struct(name, Members(v, &[]))
    }
    fn deserialize_seq<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Self::Error> {
        self.0.deserialize_seq(Members(v, &[]))
    }
    fn deserialize_tuple<V: Visitor<'de>>(self, n: usize, v: V) -> Result<V::Value, Self::Error> {
        self.0.deserialize_tuple(n, Members(v, &[]))
    }
    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        n: usize,
        v: V,
    ) -> Result<V::Value, Self::Error> {
        self.0.deserialize_tuple_struct(name, n, Members(v, &[]))
    }
    fn deserialize_map<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Self::Error> {
        self.0.deserialize_map(Members(v, &[]))
    }
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: Fields,
        v: V,
    ) -> Result<V::Value, Self::Error> {
        self.0.deserialize_struct(name, fields, Members(v, fields))
    }
}

#[test]
fn folds_struct_names_inside_collections_without_changing_dictionary_keys() {
    use super::JsonSerializator;
    use std::collections::BTreeMap;
    #[derive(Debug, PartialEq)]
    struct Item(i32);
    impl<'de> serde::Deserialize<'de> for Item {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct Read;
            impl<'de> Visitor<'de> for Read {
                type Value = Item;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("Item")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Item, A::Error> {
                    assert_eq!(a.next_key::<String>()?.as_deref(), Some("Id"));
                    Ok(Item(a.next_value()?))
                }
            }
            d.deserialize_struct("Item", &["Id"], Read)
        }
    }
    let data: BTreeMap<String, Vec<Option<Item>>> =
        JsonSerializator::deserialize_mjson(r#"{"kEy":[{"ID":1},{"id":42},null]}"#).unwrap();
    assert_eq!(data["kEy"], [Some(Item(1)), Some(Item(42)), None]);
    assert!(JsonSerializator::deserialize_mjson::<i32>("4 5").is_err());
}
