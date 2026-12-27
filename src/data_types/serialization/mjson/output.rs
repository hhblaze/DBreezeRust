//! serde_json normally converts NaN and infinity to JSON null before
//! calling Formatter. Intercept primitive events throughout the graph,
//! including user-defined DTOs, with no second pass or intermediate DOM.
use serde::ser::*;

pub(super) struct Checked<T>(pub T);
impl<T: Serialize + ?Sized> Serialize for Checked<&T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(Checked(s))
    }
}
macro_rules! primitive {
    ($($name:ident:$t:ty),+$(,)?)=>{$(
        fn $name(self,v:$t)->Result<S::Ok,S::Error>{self.0.$name(v)}
    )+}
}
macro_rules! compound {
    ($($ty:ident $method:ident($($arg:ident:$t:ty),*)),+$(,)?)=>{$(
        type $ty = Checked<S::$ty>;
        fn $method(self,$($arg:$t),*)->Result<Self::$ty,S::Error>{
            self.0.$method($($arg),*).map(Checked)
        }
    )+}
}
impl<S: Serializer> Serializer for Checked<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    primitive!(
        serialize_bool:bool,serialize_i8:i8,serialize_i16:i16,serialize_i32:i32,serialize_i64:i64,
        serialize_i128:i128,serialize_u8:u8,serialize_u16:u16,serialize_u32:u32,serialize_u64:u64,
        serialize_u128:u128,serialize_str:&str,serialize_bytes:&[u8],
    );
    fn serialize_f32(self, v: f32) -> Result<S::Ok, S::Error> {
        if !v.is_finite() {
            return Err(S::Error::custom("non-finite MJSON number"));
        }
        self.0.serialize_f32(v)
    }
    fn serialize_f64(self, v: f64) -> Result<S::Ok, S::Error> {
        if !v.is_finite() {
            return Err(S::Error::custom("non-finite MJSON number"));
        }
        self.0.serialize_f64(v)
    }
    fn serialize_char(self, v: char) -> Result<S::Ok, S::Error> {
        if v.len_utf16() != 1 {
            return Err(S::Error::custom(".NET char requires one UTF-16 unit"));
        }
        self.0.serialize_char(v)
    }
    fn serialize_none(self) -> Result<S::Ok, S::Error> {
        self.0.serialize_none()
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_some(&Checked(v))
    }
    fn serialize_unit(self) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit()
    }
    fn serialize_unit_struct(self, name: &'static str) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit_struct(name)
    }
    fn serialize_unit_variant(
        self,
        name: &'static str,
        i: u32,
        variant: &'static str,
    ) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit_variant(name, i, variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        v: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0.serialize_newtype_struct(name, &Checked(v))
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        i: u32,
        variant: &'static str,
        v: &T,
    ) -> Result<S::Ok, S::Error> {
        self.0
            .serialize_newtype_variant(name, i, variant, &Checked(v))
    }
    compound!(
        SerializeSeq serialize_seq(len:Option<usize>),
        SerializeTuple serialize_tuple(len:usize),
        SerializeTupleStruct serialize_tuple_struct(name:&'static str,len:usize),
        SerializeTupleVariant serialize_tuple_variant(name:&'static str,i:u32,variant:&'static str,len:usize),
        SerializeMap serialize_map(len:Option<usize>),
        SerializeStruct serialize_struct(name:&'static str,len:usize),
        SerializeStructVariant serialize_struct_variant(name:&'static str,i:u32,variant:&'static str,len:usize),
    );
    fn collect_str<T: std::fmt::Display + ?Sized>(self, v: &T) -> Result<S::Ok, S::Error> {
        self.0.collect_str(v)
    }
    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }
}

macro_rules! fields{
    ($ty:ident, $($method:ident $(($name:ident))?),+) => {
        impl<C:$ty> $ty for Checked<C>{
            type Ok=C::Ok;
            type Error=C::Error;
            $(
            fn $method<T:Serialize+?Sized>(&mut self,$($name:&'static str,)? v:&T)->Result<(),C::Error>{
                self.0.$method($($name,)? &Checked(v))
            }
            )+
            fn end(self)->Result<C::Ok,C::Error>{self.0.end()}
        }
    }
}
fields!(SerializeSeq, serialize_element);
fields!(SerializeTuple, serialize_element);
fields!(SerializeTupleStruct, serialize_field);
fields!(SerializeTupleVariant, serialize_field);
fields!(SerializeStruct, serialize_field(name));
fields!(SerializeStructVariant, serialize_field(name));
fields!(SerializeMap, serialize_key, serialize_value);
