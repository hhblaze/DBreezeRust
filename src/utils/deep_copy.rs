//! Type-directed copying of owned values and shared reference graphs.
//! Rust has no reflection over private fields. Structs opt in explicitly by
//! implementing DeepCopy and traversing the desired fields in the same context.
use crate::{
    Result, check,
    data_types::{
        DateTime, DbAscii, DbEnum, DbObject, DbText, DbTextEncoding, DbUnicode, DbUtf8, Decimal,
        DecimalBits, EnumValue, Guid, Utf16String, Utf16Unit,
    },
    invalid,
};
use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    hash::{BuildHasher, Hash},
    rc::Rc,
    sync::{Arc, Mutex, RwLock},
};

pub trait DeepCopy: Sized {
    fn copy_with(&self, copies: &mut DeepCopyByExpressionTrees) -> Result<Self>;
    fn deep_copy(&self) -> Result<Self> {
        DeepCopyByExpressionTrees::default().deep_copy_by_expression_tree(self)
    }
}

/// A CLR rectangular array. The last dimension varies fastest
/// in the flat storage. Use a Vec of Vecs instead for independent rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RectangularArray<T> {
    shape: Box<[usize]>,
    lower: Option<Box<[i32]>>,
    data: Vec<T>,
}

impl<T> Default for RectangularArray<T> {
    fn default() -> Self {
        Self {
            shape: Box::new([0]),
            lower: None,
            data: Vec::new(),
        }
    }
}

impl<T> RectangularArray<T> {
    /// Build a rank 1..=32 array from elements in row-major order.
    /// Empty dimensions retain their original positions and lengths.
    pub fn from_vec(shape: impl Into<Box<[usize]>>, data: Vec<T>) -> Result<Self> {
        let shape = shape.into();
        check((1..=32).contains(&shape.len()), "invalid CLR array rank")?;
        check(
            shape.iter().all(|&n| i32::try_from(n).is_ok()),
            "invalid CLR dimension length",
        )?;
        let size = if shape.contains(&0) {
            Some(0)
        } else {
            shape.iter().copied().try_fold(1usize, usize::checked_mul)
        };
        check(size == Some(data.len()), "wrong rectangular array size")?;
        Ok(Self {
            shape,
            lower: None,
            data,
        })
    }

    /// Like [Self::from_vec], with one signed CLR lower bound per dimension.
    /// All coordinates of a nonempty dimension must fit in an Int32.
    pub fn from_vec_with_bounds(
        shape: impl Into<Box<[usize]>>,
        lower: &[i32],
        data: Vec<T>,
    ) -> Result<Self> {
        let mut array = Self::from_vec(shape, data)?;
        check(lower.len() == array.shape.len(), "wrong lower bound count")?;
        for (&first, &length) in lower.iter().zip(&array.shape) {
            check(
                length == 0 || first.checked_add((length - 1) as i32).is_some(),
                "CLR upper bound overflow",
            )?;
        }
        if lower.iter().any(|&i| i != 0) {
            array.lower = Some(lower.into());
        }
        Ok(array)
    }

    /// Signed index of the first element in each dimension.
    pub fn lower_bounds(&self) -> &[i32] {
        self.lower
            .as_deref()
            .unwrap_or(&[0; 32][..self.shape.len()])
    }

    pub fn shape(&self) -> &[usize] {
        &self.shape
    }

    pub fn as_slice(&self) -> &[T] {
        &self.data
    }

    pub fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.data
    }

    fn offset(&self, indices: &[usize]) -> Option<usize> {
        if indices.len() != self.shape.len() || self.data.is_empty() {
            return None;
        }
        let mut at = 0;
        for (&index, &len) in indices.iter().zip(&self.shape) {
            if index >= len {
                return None;
            }
            // Construction checked the product for every non-empty shape.
            at = at * len + index;
        }
        Some(at)
    }

    /// Read by zero-based offsets relative to the lower bounds.
    pub fn get(&self, indices: &[usize]) -> Option<&T> {
        self.data.get(self.offset(indices)?)
    }

    /// Write by zero-based offsets relative to the lower bounds.
    pub fn get_mut(&mut self, indices: &[usize]) -> Option<&mut T> {
        let at = self.offset(indices)?;
        self.data.get_mut(at)
    }

    fn clr_offset(&self, indices: &[i32]) -> Option<usize> {
        if indices.len() != self.shape.len() || self.data.is_empty() {
            return None;
        }
        let mut at = 0;
        for ((&i, &first), &length) in indices.iter().zip(self.lower_bounds()).zip(&self.shape) {
            let index = usize::try_from(i.checked_sub(first)?).ok()?;
            if index >= length {
                return None;
            }
            at = at * length + index;
        }
        Some(at)
    }

    /// Read at signed CLR coordinates, including the declared lower bounds.
    pub fn get_clr(&self, indices: &[i32]) -> Option<&T> {
        self.data.get(self.clr_offset(indices)?)
    }

    /// Write at signed CLR coordinates, including the declared lower bounds.
    pub fn get_clr_mut(&mut self, indices: &[i32]) -> Option<&mut T> {
        let at = self.clr_offset(indices)?;
        self.data.get_mut(at)
    }
}

impl<T: DeepCopy> DeepCopy for RectangularArray<T> {
    fn copy_with(&self, copies: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        if self.shape.iter().filter(|&&n| n > 1).count() <= 1 || self.data.is_empty() {
            return Ok(Self {
                shape: self.shape.clone(),
                lower: self.lower.clone(),
                data: self.data.copy_with(copies)?,
            });
        }
        // The CLR expression builds its first loop innermost. Keep this
        // observable order for callbacks, aliases and errors, while writing
        // the results in row-major order. Drop partially built values safely.
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(self.data.len())
            .map_err(|_| invalid("rectangular copy too large"))?;
        slots.resize_with(self.data.len(), || None);
        for mut ordinal in 0..self.data.len() {
            let mut at = 0;
            for &len in &self.shape {
                at = at * len + ordinal % len;
                ordinal /= len;
            }
            slots[at] = Some(self.data[at].copy_with(copies)?);
        }
        Ok(Self {
            shape: self.shape.clone(),
            lower: self.lower.clone(),
            data: slots
                .into_iter()
                .map(|x| x.expect("each coordinate visited once"))
                .collect(),
        })
    }
}

struct Reference {
    value: Box<dyn Any>,
    // Break strong edges owned by failed mutable copies. A caller-supplied
    // replacement is never reset, even when a later field fails.
    reset: Option<fn(&dyn Any)>,
}

type ArrayReplay = fn(&dyn Any, &mut dyn Any, &mut DeepCopyByExpressionTrees) -> Result<()>;

// DBreeze.Net8 memberwise-clones and registers the whole array before
// iterating from zero to GetLength(d) in each dimension. For a shifted
// array the first invalid index leaves the untouched cells shared.
fn reference_array_net8<T: DeepCopy + 'static>(
    source: &dyn Any,
    destination: &mut dyn Any,
    copies: &mut DeepCopyByExpressionTrees,
) -> Result<()> {
    let mut shallow = DeepCopyByExpressionTrees {
        alias_only: true,
        object_types: copies.object_types.clone(),
        ..Default::default()
    };
    // A one-dimensional, zero-based parent can contain a shifted array.
    // When the child fails, leave its reference and the rest untouched.
    if let Some(source) = source.downcast_ref::<Vec<T>>() {
        let destination = destination
            .downcast_mut::<Vec<T>>()
            .ok_or_else(|| invalid("incorrect reference vector destination"))?;
        *destination = source.copy_with(&mut shallow)?;
        for (src, dst) in source.iter().zip(destination) {
            *dst = src.copy_with(copies)?;
        }
        return Ok(());
    }
    let source = source
        .downcast_ref::<RectangularArray<T>>()
        .ok_or_else(|| invalid("incorrect reference array type"))?;
    let destination = destination
        .downcast_mut::<RectangularArray<T>>()
        .ok_or_else(|| invalid("incorrect reference array destination"))?;
    *destination = RectangularArray {
        shape: source.shape.clone(),
        lower: source.lower.clone(),
        data: source.data.copy_with(&mut shallow)?,
    };
    // The first loop is innermost. The flat representation itself is
    // still row-major. Empty arrays never evaluate an index.
    let mut indices = [0i32; 32];
    for mut ordinal in 0..source.data.len() {
        for (i, &length) in source.shape.iter().enumerate() {
            indices[i] = (ordinal % length) as i32;
            ordinal /= length;
        }
        let Some(at) = source.clr_offset(&indices[..source.shape.len()]) else {
            copies.array_faults = copies.array_faults.wrapping_add(1);
            return Err(crate::utils::FieldError::IndexOutOfRange.into());
        };
        destination.data[at] = source.data[at].copy_with(copies)?;
    }
    Ok(())
}

/// A reusable reference dictionary. Keep a single context to preserve shared
/// references across several roots. Drop or clear it before copying a changed
/// graph. Source weak handles prevent address reuse until the entry is gone.
#[derive(Default)]
pub struct DeepCopyByExpressionTrees {
    object_types: HashMap<TypeId, ObjectCopy>,
    array_replay: HashMap<TypeId, ArrayReplay>,
    array_faults: u64,
    alias_only: bool,
    plain_objects: bool,
    references: HashMap<(TypeId, usize), Reference>,
    order: Vec<(TypeId, usize)>,
    in_progress: HashSet<(TypeId, usize)>,
}
impl DeepCopyByExpressionTrees {
    /// Allow a concrete type to be copied from inside a [DbObject].
    /// Register the actual stored type, including smart pointers.
    /// This setting is local to this context and survives [Self::clear].
    pub fn register_object_type<T: DeepCopy + 'static>(&mut self) {
        self.object_types
            .insert(TypeId::of::<T>(), copy_object::<T>);
    }
    /// Treat shared unit values as instances of the exact CLR type
    /// System.Object. DBreeze.Net8 honors an explicit binding but makes
    /// a fresh, unregistered object for each otherwise unbound reference.
    /// This applies to Rc or Arc of (), including the supported mutable
    /// wrappers, even when stored inside a DbObject.
    pub fn register_plain_object_net8(&mut self) {
        self.plain_objects = true;
        self.register_object_type::<Rc<()>>();
        self.register_object_type::<Arc<()>>();
        self.register_object_type::<Rc<RefCell<()>>>();
        self.register_object_type::<Arc<Mutex<()>>>();
        self.register_object_type::<Arc<RwLock<()>>>();
    }

    fn is_plain_object<T: 'static>(&self) -> bool {
        self.plain_objects && TypeId::of::<T>() == TypeId::of::<()>()
    }
    /// Opt in to DBreeze.Net8's handling of shared reference arrays.
    /// Register the cell type, e.g. `Rc<RefCell<Vec<i32>>>` or
    /// `Option<DbObject>`. Use shared handles for mutable cell values.
    /// Place the `RectangularArray<T>` or `Vec<T>` in `Rc<RefCell<_>>`,
    /// `Arc<Mutex<_>>` or `Arc<RwLock<_>>`. Registration also enables
    /// these handles in DbObject.
    ///
    /// On a CLR index error this context retains the partly copied array.
    /// A retry can return references to the original mutable cells. Use a
    /// separate context for replay. [Self::clear] removes references and
    /// keeps registrations. Leave scalar and string arrays unregistered.
    pub fn register_reference_array_net8<T: DeepCopy + 'static>(&mut self) {
        self.array_replay
            .insert(TypeId::of::<Vec<T>>(), reference_array_net8::<T>);
        self.array_replay.insert(
            TypeId::of::<RectangularArray<T>>(),
            reference_array_net8::<T>,
        );
        self.register_object_type::<Rc<RefCell<RectangularArray<T>>>>();
        self.register_object_type::<Arc<Mutex<RectangularArray<T>>>>();
        self.register_object_type::<Arc<RwLock<RectangularArray<T>>>>();
        self.register_object_type::<Rc<RefCell<Vec<T>>>>();
        self.register_object_type::<Arc<Mutex<Vec<T>>>>();
        self.register_object_type::<Arc<RwLock<Vec<T>>>>();
    }
    pub fn len(&self) -> usize {
        self.references.len()
    }
    pub fn is_empty(&self) -> bool {
        self.references.is_empty()
    }
    pub fn clear(&mut self) {
        self.references.clear();
        self.order.clear();
    }
    pub fn deep_copy_by_expression_tree<T: DeepCopy>(&mut self, original: &T) -> Result<T> {
        let mark = self.order.len();
        let faults = self.array_faults;
        original.copy_with(self).inspect_err(|error| {
            if self.array_faults != faults
                && crate::utils::FieldError::from_io(error)
                    == Some(crate::utils::FieldError::IndexOutOfRange)
            {
                return;
            }
            while self.order.len() > mark {
                if let Some(entry) = self.references.remove(&self.order.pop().unwrap())
                    && let Some(reset) = entry.reset
                {
                    reset(entry.value.as_ref());
                }
            }
        })
    }
    pub fn clone_by_expression_tree<T: DeepCopy>(&mut self, original: &T) -> Result<T> {
        self.deep_copy_by_expression_tree(original)
    }
    /// Prepopulate the reference dictionary for one Rc-owned node.
    /// An existing binding cannot be replaced while traversing the graph.
    pub fn bind_rc<T: 'static>(&mut self, source: &Rc<T>, replacement: Rc<T>) -> Result<()> {
        self.seed(
            Rc::as_ptr(source) as usize,
            Rc::downgrade(source),
            replacement,
        )
    }
    /// Prepopulate the reference dictionary for one Arc-owned node.
    pub fn bind_arc<T: 'static>(&mut self, source: &Arc<T>, replacement: Arc<T>) -> Result<()> {
        self.seed(
            Arc::as_ptr(source) as usize,
            Arc::downgrade(source),
            replacement,
        )
    }
    fn seed<S: 'static, T: Clone + 'static>(
        &mut self,
        ptr: usize,
        source: S,
        replacement: T,
    ) -> Result<()> {
        check(
            !self.references.contains_key(&(TypeId::of::<T>(), ptr)),
            "copy already registered",
        )?;
        self.store(ptr, source, &replacement, None);
        Ok(())
    }
    fn lookup<S: 'static, T: Clone + 'static>(&self, ptr: usize) -> Option<T> {
        self.references
            .get(&(TypeId::of::<T>(), ptr))?
            .value
            .downcast_ref::<(S, T)>()
            .map(|(_, value)| value.clone())
    }
    fn store<S: 'static, T: Clone + 'static>(
        &mut self,
        ptr: usize,
        source: S,
        value: &T,
        reset: Option<fn(&dyn Any)>,
    ) {
        let key = (TypeId::of::<T>(), ptr);
        self.order.push(key);
        self.references.insert(
            key,
            Reference {
                value: Box::new((source, value.clone())),
                reset,
            },
        );
    }
}

macro_rules! by_value {
    ($($t:ty),+)=>{$(
        impl DeepCopy for $t{
            fn copy_with(&self,_:&mut DeepCopyByExpressionTrees)->Result<Self>{Ok(self.clone())}
        }
    )+}
}
by_value!(
    (),
    bool,
    char,
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    f32,
    f64,
    String,
    DateTime,
    Guid,
    Decimal,
    DecimalBits,
    Utf16Unit,
    Utf16String,
    DbAscii,
    DbUnicode,
    DbUtf8
);
// Type erasure drops the static DeepCopy bound. Only dispatch to an
// implementation registered for the exact concrete type of this value.
type ObjectCopy = fn(&dyn Any, &mut DeepCopyByExpressionTrees) -> Result<DbObject>;

fn copy_object<T: DeepCopy + 'static>(
    source: &dyn Any,
    copies: &mut DeepCopyByExpressionTrees,
) -> Result<DbObject> {
    let source = source
        .downcast_ref::<T>()
        .ok_or_else(|| invalid("incorrect object type"))?;
    Ok(Box::new(source.copy_with(copies)?))
}

fn builtin_objects() -> &'static HashMap<TypeId, ObjectCopy> {
    static TABLE: std::sync::OnceLock<HashMap<TypeId, ObjectCopy>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = HashMap::<TypeId, ObjectCopy>::new();
        macro_rules! register {
            ($($ty:ty),+ $(,)?) => {$(
                table.insert(TypeId::of::<$ty>(),copy_object::<$ty>);
            )+}
        }
        macro_rules! nullable {
            ($($ty:ty),+ $(,)?) => {$(register!($ty,Option<$ty>);)+}
        }
        // A boxed CLR array retains its concrete element type. Reuse the
        // ordinary typed graph copier so seeded and repeated references
        // resolve identically through a typed handle or through DbObject.
        type LocalArray<T> = Rc<RefCell<Vec<T>>>;
        type SharedArray<T> = Arc<Mutex<Vec<T>>>;
        // A jagged CLR array has independently nullable row references.
        // Copy both levels in the same context as other boxed and typed
        // roots so that an already copied (or prebound) row is reused.
        macro_rules! jagged {
            ($ty:ty) => {
                register!(
                    Vec<Vec<$ty>>,
                    Vec<Option<Vec<$ty>>>,
                    LocalArray<Option<LocalArray<$ty>>>,
                    SharedArray<Option<SharedArray<$ty>>>
                );
            };
        }
        macro_rules! rectangular {
            ($ty:ty) => {
                register!(
                    RectangularArray<$ty>,
                    Rc<RefCell<RectangularArray<$ty>>>,
                    Arc<Mutex<RectangularArray<$ty>>>
                );
            };
        }
        macro_rules! arrays {
            ($($ty:ty),+ $(,)?) => {$(
                nullable!($ty);
                rectangular!($ty);
                rectangular!(Option<$ty>);
                jagged!($ty);
                jagged!(Option<$ty>);
                register!(
                    Vec<$ty>, Vec<Option<$ty>>,
                    Rc<RefCell<Vec<$ty>>>, Rc<RefCell<Vec<Option<$ty>>>>,
                    Arc<Mutex<Vec<$ty>>>, Arc<Mutex<Vec<Option<$ty>>>>
                );
            )+}
        }
        arrays!(
            bool,
            char,
            i8,
            i16,
            i32,
            i64,
            u8,
            u16,
            u32,
            u64,
            f32,
            f64,
            String,
            DateTime,
            Guid,
            Decimal,
            DecimalBits,
            Utf16Unit,
            Utf16String,
        );
        jagged!(DbObject);
        jagged!(Option<DbObject>);
        nullable!(
            DbAscii,
            DbUtf8,
            DbUnicode,
            DbText<DbAscii>,
            DbText<DbUtf8>,
            DbText<DbUnicode>
        );
        register!(
            Option<Vec<u8>>,
            Rc<String>,
            Arc<String>,
            Rc<str>,
            Arc<str>,
            Rc<Utf16String>,
            Arc<Utf16String>,
            Vec<DbObject>,
            Vec<Option<DbObject>>,
            RectangularArray<DbObject>,
            RectangularArray<Option<DbObject>>,
            Rc<RefCell<RectangularArray<DbObject>>>,
            Rc<RefCell<RectangularArray<Option<DbObject>>>>,
            Rc<RefCell<Vec<DbObject>>>,
            Rc<RefCell<Vec<Option<DbObject>>>>,
            Rc<Vec<Rc<RefCell<Vec<Option<DbObject>>>>>>,
        );
        table
    })
}

impl DeepCopy for DbObject {
    fn copy_with(&self, copies: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        let id = self.as_ref().type_id();
        let copy = copies
            .object_types
            .get(&id)
            .or_else(|| builtin_objects().get(&id))
            .copied()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "unregistered DbObject type, use register_object_type",
                )
            })?;
        copy(self.as_ref(), copies)
    }
}
impl<E: DbEnum> DeepCopy for EnumValue<E> {
    fn copy_with(&self, _: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        Ok(*self)
    }
}
impl<E: DbTextEncoding> DeepCopy for DbText<E> {
    fn copy_with(&self, _: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        Ok(Self::new(self.get().map(<[u16]>::to_vec)))
    }
}
impl<T: DeepCopy> DeepCopy for Option<T> {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        self.as_ref().map(|x| x.copy_with(c)).transpose()
    }
}
impl<T: DeepCopy> DeepCopy for Box<T> {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        Ok(Box::new((**self).copy_with(c)?))
    }
}
impl<T: DeepCopy> DeepCopy for Vec<T> {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        self.iter().map(|x| x.copy_with(c)).collect()
    }
}
impl<T: DeepCopy, const N: usize> DeepCopy for [T; N] {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        self.iter()
            .map(|x| x.copy_with(c))
            .collect::<Result<Vec<_>>>()?
            .try_into()
            .map_err(|_| invalid("incorrect copy length"))
    }
}
macro_rules! tuples {
    ([$($t:ident:$i:tt,)*])=>{};
    ([$($t:ident:$i:tt,)*] $next:ident:$j:tt $(,$rest:ident:$k:tt)*)=>{
        impl<$($t:DeepCopy,)*$next:DeepCopy> DeepCopy for ($($t,)*$next,) {
            fn copy_with(&self,copies:&mut DeepCopyByExpressionTrees)->Result<Self>{
                Ok(($(self.$i.copy_with(copies)?,)*self.$j.copy_with(copies)?,))
            }
        }
        tuples!([$($t:$i,)*$next:$j,] $($rest:$k),*);
    };
}
tuples!([] A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9,K:10,L:11,M:12,N:13,O:14,P:15);
impl<K: DeepCopy + Hash + Eq, V: DeepCopy, S: BuildHasher + Clone> DeepCopy for HashMap<K, V, S> {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        let mut out = Self::with_capacity_and_hasher(self.len(), self.hasher().clone());
        for (k, v) in self {
            check(
                out.insert(k.copy_with(c)?, v.copy_with(c)?).is_none(),
                "duplicate copied key",
            )?;
        }
        Ok(out)
    }
}
impl<T: DeepCopy + Hash + Eq, S: BuildHasher + Clone> DeepCopy for HashSet<T, S> {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        let mut out = Self::with_capacity_and_hasher(self.len(), self.hasher().clone());
        for v in self {
            check(out.insert(v.copy_with(c)?), "duplicate copied item")?;
        }
        Ok(out)
    }
}
impl<K: DeepCopy + Ord, V: DeepCopy> DeepCopy for BTreeMap<K, V> {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        let mut out = Self::new();
        for (k, v) in self {
            check(
                out.insert(k.copy_with(c)?, v.copy_with(c)?).is_none(),
                "duplicate copied key",
            )?;
        }
        Ok(out)
    }
}
impl<T: DeepCopy + Ord> DeepCopy for BTreeSet<T> {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        let mut out = Self::new();
        for v in self {
            check(out.insert(v.copy_with(c)?), "duplicate copied item")?;
        }
        Ok(out)
    }
}

/// Install an empty target before visiting children so that back edges
/// can point to it. Do not block on a busy source lock. Copying is not
/// an atomic snapshot of a graph being modified by other threads.
macro_rules! graph {
    ($ptr:ident,$cell:ident,$weak:path,$read:ident,$write:ident) => {
        impl<T: DeepCopy + Default + 'static> DeepCopy for $ptr<$cell<T>> {
            fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
                if c.alias_only {
                    return Ok(self.clone());
                }
                let ptr = $ptr::as_ptr(self) as usize;
                if let Some(copy) = c.lookup::<$weak, Self>(ptr) {
                    return Ok(copy);
                }
                if c.is_plain_object::<T>() {
                    return Ok(Self::default());
                }
                let original = self
                    .$read()
                    .map_err(|_| invalid("source busy or poisoned"))?;
                let copy = Self::default();
                c.store(
                    ptr,
                    $ptr::downgrade(self),
                    &copy,
                    Some(|value| {
                        if let Some((_, node)) = value.downcast_ref::<($weak, Self)>()
                            && let Ok(mut node) = node.$write()
                        {
                            *node = T::default();
                        }
                    }),
                );
                if let Some(replay) = c.array_replay.get(&TypeId::of::<T>()).copied() {
                    let mut target = copy
                        .$write()
                        .map_err(|_| invalid("destination busy or poisoned"))?;
                    replay(&*original, &mut *target, c)?;
                    drop(target);
                    return Ok(copy);
                }
                let value = original.copy_with(c)?;
                *copy
                    .$write()
                    .map_err(|_| invalid("destination busy or poisoned"))? = value;
                Ok(copy)
            }
        }
    };
}
graph!(
    Rc,
    RefCell,
    std::rc::Weak<RefCell<T>>,
    try_borrow,
    try_borrow_mut
);
graph!(Arc, Mutex, std::sync::Weak<Mutex<T>>, try_lock, try_lock);
graph!(Arc, RwLock, std::sync::Weak<RwLock<T>>, try_read, try_write);

// CLR strings are immutable and can be shared across copies.
impl DeepCopy for Arc<str> {
    fn copy_with(&self, _: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        Ok(self.clone())
    }
}
impl DeepCopy for Rc<str> {
    fn copy_with(&self, _: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        Ok(self.clone())
    }
}

// A shared immutable owner can be cached only after copying its contents.
// Reject recursive entry through that owner. Mutable nodes above store a
// placeholder first, so they can be used as the root of a cyclic graph.
macro_rules! immutable {
    ($ptr:ident,$weak:path) => {
        impl<T: DeepCopy + 'static> DeepCopy for $ptr<T> {
            fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
                if c.alias_only
                    || TypeId::of::<T>() == TypeId::of::<String>()
                    || TypeId::of::<T>() == TypeId::of::<Utf16String>()
                {
                    return Ok(self.clone());
                }
                let ptr = $ptr::as_ptr(self) as usize;
                if let Some(copy) = c.lookup::<$weak, Self>(ptr) {
                    return Ok(copy);
                }
                if c.is_plain_object::<T>() {
                    return Ok(Self::new((**self).copy_with(c)?));
                }
                let id = (TypeId::of::<Self>(), ptr);
                check(
                    c.in_progress.insert(id),
                    "cycle through immutable reference",
                )?;
                let result = (**self).copy_with(c);
                c.in_progress.remove(&id);
                let copy = Self::new(result?);
                c.store(ptr, $ptr::downgrade(self), &copy, None);
                Ok(copy)
            }
        }
    };
}
immutable!(Rc, std::rc::Weak<T>);
immutable!(Arc, std::sync::Weak<T>);
