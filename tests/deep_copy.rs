use dbreeze::{
    Result,
    data_types::{DataTypesConvertor, DbObject},
    utils::{BloomFilter, DeepCopy, DeepCopyByExpressionTrees, bloom::HashFunction},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{Hash, Hasher},
    rc::Rc,
    sync::{Arc, Mutex},
};
#[test]
fn signed_array_coordinates_and_offsets_describe_the_same_elements() -> Result<()> {
    use dbreeze::utils::RectangularArray as Array;
    let low = [i32::MIN, 5, i32::MAX - 2];
    let mut a = Array::from_vec_with_bounds([2, 2, 3], &low, (0..12).collect())?;
    assert_eq!(a.lower_bounds(), low);
    for pos in 0..12 {
        let point = [low[0] + pos / 6, low[1] + pos / 3 % 2, low[2] + pos % 3];
        assert_eq!(a.get_clr(&point), Some(&pos));
    }
    let last = [i32::MIN + 1, 6, i32::MAX];
    *a.get_clr_mut(&last).unwrap() = -1;
    assert_eq!(a.get(&[1, 1, 2]), Some(&-1));
    assert!(a.get_clr(&[i32::MAX, 5, low[2]]).is_none());
    assert!(a.get_clr(&[low[0], 4, low[2]]).is_none());
    assert!(a.get_clr_mut(&low[..2]).is_none());
    assert_eq!(a.deep_copy()?, a);
    let flat = Array::from_vec([2], vec![1, 2])?;
    assert_eq!(flat, Array::from_vec_with_bounds([2], &[0], vec![1, 2])?);
    assert_ne!(flat, Array::from_vec_with_bounds([2], &[1], vec![1, 2])?);
    assert!(Array::from_vec_with_bounds([2], &[], vec![1, 2]).is_err());
    assert!(Array::from_vec_with_bounds([2], &[i32::MAX], vec![1, 2]).is_err());
    let empty = Array::<u8>::from_vec_with_bounds([2, 0, 3], &low, vec![])?.deep_copy()?;
    assert_eq!(empty.lower_bounds(), low);
    assert!(empty.get_clr(&low).is_none());
    Ok(())
}

#[test]
fn shifted_arrays_keep_aliases_without_leaking_original_references_after_failure() -> Result<()> {
    use dbreeze::utils::RectangularArray as Array;
    for first in [-1, 1] {
        let x = Rc::new(RefCell::new(vec![1]));
        let y = Rc::new(RefCell::new(vec![2]));
        let a = Rc::new(RefCell::new(Array::from_vec_with_bounds(
            [2, 2],
            &[first, 0],
            vec![x.clone(), x.clone(), y.clone(), y.clone()],
        )?));
        let mut copies = DeepCopyByExpressionTrees::default();
        let locked = y.borrow_mut();
        assert!(copies.deep_copy_by_expression_tree(&a).is_err());
        assert!(copies.is_empty());
        drop(locked);
        let cloned = copies.clone_by_expression_tree(&a)?;
        assert!(Rc::ptr_eq(
            &cloned,
            &copies.deep_copy_by_expression_tree(&a)?
        ));
        let result = cloned.borrow();
        assert_eq!(result.lower_bounds(), [first, 0]);
        let row = result.get_clr(&[first, 0]).unwrap();
        assert!(Rc::ptr_eq(row, result.get_clr(&[first, 1]).unwrap()));
        assert!(!Rc::ptr_eq(row, &x));
        assert!(!Rc::ptr_eq(result.get_clr(&[first + 1, 0]).unwrap(), &y));
        x.borrow_mut()[0] = 99;
        assert_eq!(row.borrow()[0], 1);
        assert_eq!(copies.len(), 3);
    }
    Ok(())
}

#[test]
fn net8_array_retry_preserves_only_the_visited_cells_and_seeded_references() -> Result<()> {
    use dbreeze::utils::{FieldError, RectangularArray};
    type Cell = Rc<RefCell<Vec<i32>>>;
    let shared = Rc::new(RefCell::new(vec![1]));
    let other = Rc::new(RefCell::new(vec![2]));
    let seed = Rc::new(RefCell::new(vec![3]));
    let grid = Rc::new(RefCell::new(RectangularArray::from_vec_with_bounds(
        [2, 3],
        &[0, -1],
        vec![
            Some(shared.clone()),
            Some(shared.clone()),
            Some(other.clone()),
            Some(shared.clone()),
            Some(shared.clone()),
            None,
        ],
    )?));
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.register_reference_array_net8::<Option<Cell>>();
    copies.bind_rc(&other, seed.clone())?;
    // Busy sources are Rust errors. Only a CLR bounds fault should
    // keep the new array in the reference dictionary.
    let guard = shared.borrow_mut();
    assert!(copies.deep_copy_by_expression_tree(&grid).is_err());
    assert_eq!(copies.len(), 1);
    drop(guard);
    let e = copies.clone_by_expression_tree(&grid).unwrap_err();
    assert_eq!(FieldError::from_io(&e), Some(FieldError::IndexOutOfRange));
    assert_eq!(copies.len(), 3);
    shared.borrow_mut()[0] = 99;
    let result = copies.deep_copy_by_expression_tree(&grid)?;
    let bound = copies.clone_by_expression_tree(&shared)?;
    assert!(Rc::ptr_eq(
        &result,
        &copies.clone_by_expression_tree(&grid)?
    ));
    let data = result.borrow();
    assert_eq!(data.lower_bounds(), [0, -1]);
    for row in [0, 1] {
        let untouched = data.get_clr(&[row, -1]).unwrap().as_ref().unwrap();
        let visited = data.get_clr(&[row, 0]).unwrap().as_ref().unwrap();
        assert!(Rc::ptr_eq(untouched, &shared));
        assert!(Rc::ptr_eq(visited, &bound));
        assert_eq!(untouched.borrow()[0], 99);
        assert_eq!(visited.borrow()[0], 1);
    }
    assert!(Rc::ptr_eq(
        data.get_clr(&[0, 1]).unwrap().as_ref().unwrap(),
        &seed
    ));
    assert!(data.get_clr(&[1, 1]).unwrap().is_none());
    copies.clear();
    assert!(copies.is_empty());
    assert!(copies.clone_by_expression_tree(&grid).is_err());
    let fresh = copies.deep_copy_by_expression_tree(&grid)?;
    assert!(!Rc::ptr_eq(&fresh, &result));
    assert_eq!(
        fresh
            .borrow()
            .get_clr(&[0, 0])
            .unwrap()
            .as_ref()
            .unwrap()
            .borrow()[0],
        99
    );
    // Another context uses signed offsets and never sees the partial copy.
    let strict = grid.deep_copy()?;
    assert!(!Rc::ptr_eq(
        strict.borrow().as_slice()[0].as_ref().unwrap(),
        &shared
    ));
    Ok(())
}

#[test]
fn net8_parent_retry_keeps_original_child_and_separate_incomplete_copy() -> Result<()> {
    use dbreeze::utils::{FieldError, RectangularArray};
    type Grid = Rc<RefCell<RectangularArray<DbObject>>>;
    let values = Rc::new(RefCell::new(vec![7i32]));
    let item = || Box::new(values.clone()) as DbObject;
    let child: Grid = Rc::new(RefCell::new(RectangularArray::from_vec_with_bounds(
        [2, 2],
        &[-1, 0],
        vec![item(), item(), item(), item()],
    )?));
    let parent = Rc::new(RefCell::new(vec![
        item(),
        Box::new(child.clone()) as DbObject,
        item(),
    ]));
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.register_reference_array_net8::<DbObject>();
    let e = copies.clone_by_expression_tree(&parent).err().unwrap();
    assert_eq!(FieldError::from_io(&e), Some(FieldError::IndexOutOfRange));
    assert_eq!(copies.len(), 3);
    let outer = copies.deep_copy_by_expression_tree(&parent)?;
    let inner = copies.clone_by_expression_tree(&child)?;
    let outer = outer.borrow();
    let cell = |v: &DbObject| v.downcast_ref::<Rc<RefCell<Vec<i32>>>>().unwrap().clone();
    assert!(Rc::ptr_eq(outer[1].downcast_ref::<Grid>().unwrap(), &child));
    assert!(!Rc::ptr_eq(&child, &inner));
    assert!(Rc::ptr_eq(&cell(&outer[2]), &values));
    assert!(!Rc::ptr_eq(&cell(&outer[0]), &values));
    assert!(Rc::ptr_eq(
        &cell(&inner.borrow().as_slice()[2]),
        &cell(&outer[0])
    ));
    assert!(Rc::ptr_eq(&cell(&inner.borrow().as_slice()[0]), &values));
    Ok(())
}

#[test]
fn net8_array_replay_shares_untouched_arc_handles_and_isolates_failed_retries() -> Result<()> {
    use dbreeze::utils::{FieldError, RectangularArray};
    use std::sync::RwLock;
    type Cell = Arc<Mutex<Vec<u8>>>;
    let shared = Arc::new(Mutex::new(vec![7u8]));
    let grid = Arc::new(RwLock::new(RectangularArray::from_vec_with_bounds(
        [2],
        &[-1],
        vec![shared.clone(), shared.clone()],
    )?));
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.register_reference_array_net8::<Cell>();
    let e = copies.deep_copy_by_expression_tree(&grid).unwrap_err();
    assert_eq!(FieldError::from_io(&e), Some(FieldError::IndexOutOfRange));
    let result = copies.clone_by_expression_tree(&grid)?;
    let read = result.read().unwrap();
    assert!(Arc::ptr_eq(&read.as_slice()[0], &shared));
    assert!(!Arc::ptr_eq(&read.as_slice()[1], &shared));
    let matrix = Arc::new(Mutex::new(RectangularArray::from_vec(
        [2],
        vec![shared.clone(), shared.clone()],
    )?));
    let copy = copies.clone_by_expression_tree(&matrix)?;
    assert!(Arc::ptr_eq(
        &copy.lock().unwrap().as_slice()[0],
        &read.as_slice()[1]
    ));
    let blocked = Arc::new(Mutex::new(vec![0u8]));
    let other = Arc::new(Mutex::new(RectangularArray::from_vec(
        [1],
        vec![blocked.clone()],
    )?));
    let guard = blocked.lock().unwrap();
    assert!(copies.clone_by_expression_tree(&other).is_err());
    assert_eq!(copies.len(), 3);
    drop(guard);
    let fresh = copies.deep_copy_by_expression_tree(&other)?;
    assert!(!Arc::ptr_eq(&fresh.lock().unwrap().as_slice()[0], &blocked));
    Ok(())
}

#[test]
fn rectangular_shapes_and_row_major_offsets_are_checked() -> Result<()> {
    use dbreeze::utils::RectangularArray as Array;
    let mut a = Array::from_vec([2, 3, 4], (0..24).collect())?;
    for (pos, v) in a.as_slice().iter().enumerate() {
        assert_eq!(a.get(&[pos / 12, pos / 4 % 3, pos % 4]), Some(v));
    }
    for ix in [
        &[0, 0][..],
        &[0, 3, 0],
        &[2, 0, 0],
        &[1, 2, 4],
        &[usize::MAX, 0, 0],
    ] {
        assert_eq!(a.get_mut(ix), None);
    }
    *a.get_mut(&[1, 2, 3]).unwrap() = -1;
    assert_eq!(a.as_slice()[23], -1);
    let mut empty = [i32::MAX as usize; 32];
    assert!(Array::<i32>::from_vec(empty, vec![]).is_err());
    empty[31] = 0;
    let b = Array::<i32>::from_vec(empty, vec![])?.deep_copy()?;
    assert_eq!(b.shape(), empty);
    assert!(b.get(&[0; 32]).is_none());
    for shape in [vec![], vec![0; 33], vec![usize::MAX, 0], vec![1, 1]] {
        assert!(Array::<i32>::from_vec(shape, vec![]).is_err());
    }
    assert!(Array::from_vec([1, 0], vec![42]).is_err());
    Ok(())
}

#[test]
fn rectangular_callbacks_visit_the_first_dimension_innermost() -> Result<()> {
    use dbreeze::utils::RectangularArray;
    struct Probe(usize, Rc<RefCell<Vec<usize>>>);
    impl DeepCopy for Probe {
        fn copy_with(&self, _: &mut DeepCopyByExpressionTrees) -> Result<Self> {
            self.1.borrow_mut().push(self.0);
            Ok(Self(self.0, self.1.clone()))
        }
    }
    let order = Rc::new(RefCell::new(Vec::new()));
    let data = (0..12).map(|i| Probe(i, order.clone())).collect();
    let result = RectangularArray::from_vec([2, 3, 2], data)?.deep_copy()?;
    assert_eq!(*order.borrow(), [0, 6, 2, 8, 4, 10, 1, 7, 3, 9, 5, 11]);
    assert!(result.as_slice().iter().enumerate().all(|(i, x)| x.0 == i));
    Ok(())
}

#[test]
fn rectangular_objects_copy_back_edges_and_undo_partial_results() -> Result<()> {
    use dbreeze::utils::RectangularArray;
    type Grid = Rc<RefCell<RectangularArray<Option<DbObject>>>>;
    let grid: Grid = Rc::new(RefCell::new(RectangularArray::from_vec(
        [2, 2],
        vec![None, None, None, None],
    )?));
    let bytes = Rc::new(RefCell::new(vec![1u8, 2]));
    let root: DbObject = Box::new(grid.clone());
    *grid.borrow_mut().get_mut(&[0, 0]).unwrap() = Some(Box::new(grid.clone()));
    *grid.borrow_mut().get_mut(&[0, 1]).unwrap() = Some(Box::new(bytes.clone()));
    let mut copies = DeepCopyByExpressionTrees::default();
    let guard = bytes.borrow_mut();
    assert!(copies.deep_copy_by_expression_tree(&root).is_err());
    assert!(copies.is_empty());
    drop(guard);
    let copied = copies.clone_by_expression_tree(&root)?;
    let other = copied.downcast_ref::<Grid>().unwrap();
    assert!(!Rc::ptr_eq(other, &grid));
    assert_eq!(copies.len(), 2);
    let mut data = other.borrow_mut();
    let back = data.get_mut(&[0, 0]).unwrap().take().unwrap();
    assert!(Rc::ptr_eq(other, back.downcast_ref::<Grid>().unwrap()));
    *grid.borrow_mut().get_mut(&[0, 0]).unwrap() = None;
    bytes.borrow_mut()[0] = 3;
    let value = data.get(&[0, 1]).unwrap().as_ref().unwrap();
    assert_eq!(
        *value
            .downcast_ref::<Rc<RefCell<Vec<u8>>>>()
            .unwrap()
            .borrow(),
        [1, 2]
    );
    Ok(())
}

#[test]
fn rectangular_nullable_values_share_seeded_and_typed_arc_handles() -> Result<()> {
    use dbreeze::utils::RectangularArray;
    type Handle = Arc<Mutex<RectangularArray<Option<u32>>>>;
    let grid = Arc::new(Mutex::new(RectangularArray::from_vec(
        [1, 2],
        vec![Some(3u32), None],
    )?));
    let ready = Arc::new(Mutex::new(RectangularArray::from_vec(
        [1, 2],
        vec![None, Some(4u32)],
    )?));
    let root: DbObject = Box::new(grid.clone());
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.bind_arc(&grid, ready.clone())?;
    let result = copies.clone_by_expression_tree(&root)?;
    assert!(Arc::ptr_eq(
        result.downcast_ref::<Handle>().unwrap(),
        &ready
    ));
    copies.clear();
    let typed = copies.deep_copy_by_expression_tree(&grid)?;
    let erased = copies.clone_by_expression_tree(&root)?;
    assert!(Arc::ptr_eq(
        erased.downcast_ref::<Handle>().unwrap(),
        &typed
    ));
    assert!(!Arc::ptr_eq(&typed, &grid));
    assert_eq!(typed.lock().unwrap().as_slice(), [Some(3), None]);
    Ok(())
}

fn reference(line: usize) -> &'static str {
    include_str!("copy-145.txt").lines().nth(line).unwrap()
}

type Link = Rc<RefCell<Node>>;
#[derive(Default)]
struct Node {
    name: String,
    next: Option<Link>,
    items: Option<Rc<RefCell<Vec<Link>>>>,
    notify: Option<fn()>,
}
impl DeepCopy for Node {
    fn copy_with(&self, copies: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        Ok(Self {
            name: self.name.copy_with(copies)?,
            next: self.next.copy_with(copies)?,
            items: self.items.copy_with(copies)?,
            notify: None,
        })
    }
}
#[test]
fn shared_nodes_cycles_and_reusing_reference_dictionary() -> Result<()> {
    let shared = Rc::new(RefCell::new(Node {
        name: "a".into(),
        ..Default::default()
    }));
    let parent = Rc::new(RefCell::new(Node {
        name: "b".into(),
        next: Some(shared.clone()),
        items: Some(Rc::new(RefCell::new(vec![shared.clone(), shared.clone()]))),
        notify: Some(|| {}),
    }));
    shared.borrow_mut().next = Some(parent.clone());
    let mut copies = DeepCopyByExpressionTrees::default();
    let target = copies.deep_copy_by_expression_tree(&parent)?;
    let link = target.borrow().next.clone().unwrap();
    let items = target.borrow().items.clone().unwrap();
    assert!(!Rc::ptr_eq(&target, &parent));
    assert!(!Rc::ptr_eq(&link, &shared));
    assert!(Rc::ptr_eq(link.borrow().next.as_ref().unwrap(), &target));
    assert!(Rc::ptr_eq(&link, &items.borrow()[0]));
    assert!(Rc::ptr_eq(&items.borrow()[0], &items.borrow()[1]));
    assert!(target.borrow().notify.is_none());
    assert_eq!(reference(0), "graph True True True True True True");
    assert!(Rc::ptr_eq(
        &copies.clone_by_expression_tree(&shared)?,
        &link
    ));
    assert_eq!(reference(1), format!("reuse True {}", copies.len()));
    link.borrow_mut().name.push_str(" modified");
    assert_eq!(shared.borrow().name, "a");
    copies.clear();
    assert!(copies.is_empty());
    // Release both strong cycles explicitly.
    shared.borrow_mut().next = None;
    link.borrow_mut().next = None;
    Ok(())
}
#[test]
fn locked_sources_do_not_publish_incomplete_copies() -> Result<()> {
    let a = Arc::new(Mutex::new(vec![1i32, 2]));
    let b = Arc::new(Mutex::new(vec![3i32, 4]));
    let links = [a.clone(), b.clone(), a.clone()];
    let mut copies = DeepCopyByExpressionTrees::default();
    let old = copies.deep_copy_by_expression_tree(&Arc::new(Mutex::new(100)))?;
    let guard = b.lock().unwrap();
    assert!(copies.deep_copy_by_expression_tree(&links).is_err());
    assert_eq!(copies.len(), 1);
    drop(guard);
    let cloned = copies.deep_copy_by_expression_tree(&links)?;
    assert_eq!(copies.len(), 3);
    assert!(Arc::ptr_eq(&cloned[0], &cloned[2]));
    assert!(!Arc::ptr_eq(&cloned[0], &a));
    cloned[0].lock().unwrap()[0] = 7;
    assert_eq!(a.lock().unwrap()[0], 1);
    assert_eq!(*old.lock().unwrap(), 100);
    Ok(())
}
struct Identity(Box<i32>);
impl PartialEq for Identity {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0.as_ref(), other.0.as_ref())
    }
}
impl Eq for Identity {}
impl Hash for Identity {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::ptr::hash(self.0.as_ref(), state);
    }
}
impl DeepCopy for Identity {
    fn copy_with(&self, c: &mut DeepCopyByExpressionTrees) -> Result<Self> {
        Ok(Self(self.0.copy_with(c)?))
    }
}
#[test]
fn plain_object_replay_retains_only_explicit_bindings() -> Result<()> {
    use std::sync::RwLock;
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.register_plain_object_net8();
    let x = Rc::new(());
    let a = copies.deep_copy_by_expression_tree(&x)?;
    let b = copies.clone_by_expression_tree(&x)?;
    assert!(!Rc::ptr_eq(&x, &a) && !Rc::ptr_eq(&a, &b));
    let y = Arc::new(());
    let first = copies.clone_by_expression_tree(&y)?;
    let next = copies.deep_copy_by_expression_tree(&y)?;
    assert!(!Arc::ptr_eq(&y, &first) && !Arc::ptr_eq(&first, &next));
    let cell = Rc::new(RefCell::new(()));
    let locked = Arc::new(Mutex::new(()));
    let shared = Arc::new(RwLock::new(()));
    let _cell = cell.borrow_mut();
    let _mutex = locked.lock().unwrap();
    let _write = shared.write().unwrap();
    assert!(!Rc::ptr_eq(&cell, &copies.clone_by_expression_tree(&cell)?));
    assert!(!Arc::ptr_eq(
        &locked,
        &copies.clone_by_expression_tree(&locked)?
    ));
    assert!(!Arc::ptr_eq(
        &shared,
        &copies.clone_by_expression_tree(&shared)?
    ));
    assert_eq!(copies.len(), 0);
    copies.bind_arc(&y, first.clone())?;
    copies.bind_rc(&x, b.clone())?;
    assert!(Arc::ptr_eq(
        &first,
        &copies.deep_copy_by_expression_tree(&y)?
    ));
    assert!(Rc::ptr_eq(&b, &copies.clone_by_expression_tree(&x)?));
    assert_eq!(copies.len(), 2);
    copies.clear();
    assert!(!Arc::ptr_eq(&first, &copies.clone_by_expression_tree(&y)?));
    assert_eq!(copies.len(), 0);
    Ok(())
}

#[test]
fn plain_objects_in_a_failed_array_keep_unvisited_originals() -> Result<()> {
    use dbreeze::utils::{FieldError, RectangularArray};
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.register_reference_array_net8::<DbObject>();
    copies.register_plain_object_net8();
    let value = Rc::new(());
    let cells: Vec<DbObject> = (0..2)
        .map(|_| Box::new(value.clone()) as DbObject)
        .collect();
    let grid = Rc::new(RefCell::new(RectangularArray::from_vec_with_bounds(
        [2],
        &[-1],
        cells,
    )?));
    let err = copies.deep_copy_by_expression_tree(&grid).err().unwrap();
    assert_eq!(FieldError::from_io(&err), Some(FieldError::IndexOutOfRange));
    assert_eq!(copies.len(), 1);
    let replacement = Rc::new(());
    copies.bind_rc(&value, replacement.clone())?;
    let result = copies.clone_by_expression_tree(&grid)?;
    let result = result.borrow();
    let at = |i| {
        result
            .get_clr(&[i])
            .unwrap()
            .downcast_ref::<Rc<()>>()
            .unwrap()
    };
    assert!(Rc::ptr_eq(at(-1), &value));
    assert!(!Rc::ptr_eq(at(0), &value));
    assert!(!Rc::ptr_eq(at(0), &replacement));
    assert!(Rc::ptr_eq(
        &copies.clone_by_expression_tree(&value)?,
        &replacement
    ));
    assert_eq!(copies.len(), 2);
    Ok(())
}

#[test]
fn copied_keys_are_rehashed_and_plain_nodes_keep_aliases() -> Result<()> {
    let one = Rc::new(RefCell::new(()));
    let [a, b] = [one.clone(), one.clone()].deep_copy()?;
    assert!(Rc::ptr_eq(&a, &b));
    assert!(!Rc::ptr_eq(&a, &one));
    assert_eq!(reference(2), "plain True False");
    let source = HashMap::from([(Identity(Box::new(3)), 5)]);
    let copy = source.deep_copy()?;
    let key = copy.keys().next().unwrap();
    assert_eq!(copy.get(key), Some(&5));
    assert!(!source.contains_key(key));
    assert_eq!(reference(3), "map 1 True True");
    Ok(())
}
#[test]
fn hash_delegate_preserves_net8_unsupported_async_entry_points() -> Result<()> {
    let hash = HashFunction::new(|x: &i32| x + 5);
    assert_eq!(format!("hash {}", hash.invoke(&19)), reference(4));
    let err = hash.begin_invoke(&1, None, None).err().unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
    assert_eq!(
        hash.end_invoke(None).unwrap_err().kind(),
        std::io::ErrorKind::Unsupported
    );
    assert_eq!(reference(5), "begin PlatformNotSupportedException");
    assert_eq!(reference(6), "end PlatformNotSupportedException");
    let mut filter = BloomFilter::with_hashes(10, 0.01, Box::new(|v| *v), hash.into_hash())?;
    filter.add(&19)?;
    assert!(filter.contains(&19)?);
    Ok(())
}
#[test]
fn erased_objects_are_rejected_except_for_null() -> Result<()> {
    let value: DbObject = Box::new(1i32);
    assert_eq!(
        DataTypesConvertor::type_object(),
        std::any::TypeId::of::<DbObject>()
    );
    assert!(DataTypesConvertor::convert_value(&None::<DbObject>)?.is_none());
    assert!(DataTypesConvertor::convert_back::<DbObject>(None)?.is_none());
    assert_eq!(reference(7), "object True True True");
    let errors = [
        DataTypesConvertor::convert_key(&value).unwrap_err(),
        DataTypesConvertor::convert_value(&value).unwrap_err(),
        DataTypesConvertor::convert_back::<DbObject>(Some(&[1]))
            .err()
            .unwrap(),
    ];
    for (i, error) in errors.iter().enumerate() {
        assert_eq!(error.to_string(), reference(8 + i));
    }
    Ok(())
}

#[test]
fn seeded_nodes_and_shared_immutable_owners_survive_copy_and_clear() -> Result<()> {
    use std::sync::RwLock;
    let input = Arc::new(RwLock::new(vec![7i32, 8]));
    let replacement = Arc::new(RwLock::new(vec![9]));
    let source = Arc::new(vec![input.clone(), input.clone()]);
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.bind_arc(&input, replacement.clone())?;
    assert!(copies.bind_arc(&input, Arc::default()).is_err());
    let guard = input.write().unwrap();
    let target = copies.clone_by_expression_tree(&source)?;
    assert!(!Arc::ptr_eq(&target, &source));
    assert!(target.iter().all(|node| Arc::ptr_eq(node, &replacement)));
    assert!(Arc::ptr_eq(
        &target,
        &copies.deep_copy_by_expression_tree(&source)?
    ));
    assert_eq!(copies.len(), 2);
    drop(guard);
    copies.clear();
    let fresh = source.deep_copy()?;
    assert!(!Arc::ptr_eq(&fresh[0], &input));
    assert!(Arc::ptr_eq(&fresh[0], &fresh[1]));
    fresh[0].write().unwrap().push(10);
    assert_eq!(*input.read().unwrap(), [7, 8]);
    assert_eq!(*fresh[1].read().unwrap(), [7, 8, 10]);
    let text = Rc::new("x".to_owned());
    assert!(Rc::ptr_eq(&text, &text.deep_copy()?));
    let text: Arc<str> = Arc::from("привет");
    assert!(Arc::ptr_eq(&text, &text.deep_copy()?));
    Ok(())
}

#[test]
fn failed_copy_releases_new_cycles_without_touching_a_seeded_replacement() -> Result<()> {
    use std::cell::Cell;
    #[derive(Default)]
    struct Tracked {
        next: Option<Rc<RefCell<Tracked>>>,
        drops: Option<Rc<Cell<usize>>>,
        copied: bool,
    }
    impl Drop for Tracked {
        fn drop(&mut self) {
            if self.copied {
                let drops = self.drops.as_ref().unwrap();
                drops.set(drops.get() + 1);
            }
        }
    }
    impl DeepCopy for Tracked {
        fn copy_with(&self, copies: &mut DeepCopyByExpressionTrees) -> Result<Self> {
            Ok(Self {
                next: self.next.copy_with(copies)?,
                drops: self.drops.clone(),
                copied: true,
            })
        }
    }
    let drops = Rc::new(Cell::new(0));
    let node = Rc::new(RefCell::new(Tracked::default()));
    node.borrow_mut().next = Some(node.clone());
    node.borrow_mut().drops = Some(drops.clone());
    let locked = Rc::new(RefCell::new(1));
    let seed = Rc::new(RefCell::new(2));
    let replacement = Rc::new(RefCell::new(3));
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.bind_rc(&seed, replacement.clone())?;
    let guard = locked.borrow_mut();
    let input = (seed.clone(), node.clone(), locked.clone());
    assert!(copies.clone_by_expression_tree(&input).is_err());
    assert_eq!(copies.len(), 1);
    assert_eq!(drops.get(), 1);
    assert_eq!(*replacement.borrow(), 3);
    drop(guard);
    let cloned = copies.deep_copy_by_expression_tree(&input)?;
    assert!(Rc::ptr_eq(&cloned.0, &replacement));
    assert!(Rc::ptr_eq(
        &cloned.1,
        cloned.1.borrow().next.as_ref().unwrap()
    ));
    cloned.1.borrow_mut().next = None;
    node.borrow_mut().next = None;
    drop(cloned);
    copies.clear();
    assert_eq!(drops.get(), 2);
    Ok(())
}

#[test]
fn cycle_via_an_immutable_owner_returns_an_error_and_allows_retry() -> Result<()> {
    struct Outer(Rc<RefCell<Option<Rc<Outer>>>>);
    impl DeepCopy for Outer {
        fn copy_with(&self, copies: &mut DeepCopyByExpressionTrees) -> Result<Self> {
            Ok(Self(self.0.copy_with(copies)?))
        }
    }
    let outer = Rc::new(Outer(Default::default()));
    *outer.0.borrow_mut() = Some(outer.clone());
    let mut copies = DeepCopyByExpressionTrees::default();
    assert!(copies.deep_copy_by_expression_tree(&outer).is_err());
    assert!(copies.is_empty());
    *outer.0.borrow_mut() = None;
    let target = copies.deep_copy_by_expression_tree(&outer)?;
    assert!(target.0.borrow().is_none());
    assert_eq!(copies.len(), 2);
    Ok(())
}

#[test]
fn erased_values_retain_types_and_raw_text() -> Result<()> {
    use dbreeze::data_types::{DbText, DbUnicode, DecimalBits, Utf16Unit};
    let text = DbText::<DbUnicode>::new(Some(vec![0xd800, 0, 0xdead]));
    let nan = f64::from_bits(0xfff8000012345678);
    let list: Vec<Option<DbObject>> = vec![
        None,
        Some(Box::new(text)),
        Some(Box::new(nan)),
        Some(Box::new(Option::<String>::None)),
        Some(Box::new(Utf16Unit(0xd810))),
        Some(Box::new(DecimalBits([1, 2, 3, 4]))),
        Some(Box::new(Vec::<u8>::new())),
    ];
    let copy = list.deep_copy()?;
    assert!(copy[0].is_none());
    let at = |i: usize| copy[i].as_deref().unwrap();
    assert_eq!(
        at(1)
            .downcast_ref::<DbText<DbUnicode>>()
            .unwrap()
            .get()
            .unwrap(),
        [0xd800, 0, 0xdead]
    );
    assert_eq!(
        at(2).downcast_ref::<f64>().unwrap().to_bits(),
        nan.to_bits()
    );
    assert_eq!(at(3).downcast_ref::<Option<String>>(), Some(&None));
    assert_eq!(at(4).downcast_ref::<Utf16Unit>().unwrap().0, 0xd810);
    assert_eq!(at(5).downcast_ref::<DecimalBits>().unwrap().0, [1, 2, 3, 4]);
    assert!(at(6).downcast_ref::<Vec<u8>>().unwrap().is_empty());
    Ok(())
}

#[test]
fn erased_array_reuses_typed_bindings_and_cycles() -> Result<()> {
    type List = Rc<RefCell<Vec<Option<DbObject>>>>;
    let list = List::default();
    let data = Rc::new(RefCell::new(vec![1u8]));
    let prior = Rc::new(RefCell::new(vec![2u8]));
    list.borrow_mut().extend([
        Some(Box::new(list.clone()) as DbObject),
        Some(Box::new(data.clone())),
        None,
    ]);
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.bind_rc(&data, prior.clone())?;
    let erased: DbObject = Box::new(list.clone());
    let copy = copies.clone_by_expression_tree(&erased)?;
    let target = copy.downcast_ref::<List>().unwrap();
    assert!(!Rc::ptr_eq(&list, target));
    assert!(Rc::ptr_eq(
        target,
        &copies.deep_copy_by_expression_tree(&list)?
    ));
    assert!(Rc::ptr_eq(
        target,
        target.borrow()[0]
            .as_ref()
            .unwrap()
            .downcast_ref::<List>()
            .unwrap()
    ));
    assert!(Rc::ptr_eq(
        &prior,
        target.borrow()[1].as_ref().unwrap().downcast_ref().unwrap()
    ));
    assert!(target.borrow()[2].is_none());
    assert_eq!(copies.len(), 2);
    list.borrow_mut().clear();
    target.borrow_mut().clear();
    Ok(())
}

#[test]
fn erased_arrays_preserve_the_element_type_even_when_empty() -> Result<()> {
    use dbreeze::data_types::{DateTime, Decimal, DecimalBits, Guid, Utf16String, Utf16Unit};
    fn check<T: DeepCopy + Send + 'static>() -> Result<()> {
        for value in [
            Box::new(Vec::<T>::new()) as DbObject,
            Box::new(Vec::<Option<T>>::new()),
            Box::new(Rc::new(RefCell::new(Vec::<T>::new()))),
            Box::new(Rc::new(RefCell::new(Vec::<Option<T>>::new()))),
            Box::new(Arc::new(Mutex::new(Vec::<T>::new()))),
            Box::new(Arc::new(Mutex::new(Vec::<Option<T>>::new()))),
        ] {
            let copy = value.deep_copy()?;
            assert_eq!(copy.as_ref().type_id(), value.as_ref().type_id());
        }
        Ok(())
    }
    macro_rules! cases {
        ($($ty:ty),+ $(,)?) => {$(check::<$ty>()?;)+};
    }
    cases!(
        bool,
        char,
        i8,
        u8,
        i16,
        u16,
        i32,
        u32,
        i64,
        u64,
        f32,
        f64,
        String,
        Utf16String,
        Utf16Unit,
        DateTime,
        Decimal,
        DecimalBits,
        Guid
    );
    let values: DbObject = Box::new(vec![Some(String::from("a\0β")), None, Some(String::new())]);
    let copy = values.deep_copy()?;
    assert_eq!(
        copy.downcast_ref::<Vec<Option<String>>>(),
        values.downcast_ref::<Vec<Option<String>>>()
    );
    assert!(copy.is::<Vec<Option<String>>>());
    Ok(())
}

#[test]
fn erased_shared_arrays_release_partial_copies_and_keep_bindings() -> Result<()> {
    type Data = Arc<Mutex<Vec<Option<i64>>>>;
    let first = Data::default();
    let prior = Data::default();
    let second = Arc::new(Mutex::new(vec![Some(i64::MAX), None]));
    let busy = Arc::new(Mutex::new(vec![None, Some(i64::MIN)]));
    let graph: Vec<DbObject> = vec![
        Box::new(first.clone()),
        Box::new(second.clone()),
        Box::new(busy.clone()),
        Box::new(second.clone()),
    ];
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.bind_arc(&first, prior.clone())?;
    {
        let _hold = busy.lock().unwrap();
        assert!(copies.clone_by_expression_tree(&graph).is_err());
        assert_eq!(copies.len(), 1);
    }
    second.lock().unwrap()[0] = Some(17);
    let cloned = copies.deep_copy_by_expression_tree(&graph)?;
    assert_eq!(copies.len(), 3);
    second.lock().unwrap().clear();
    let at = |i: usize| cloned[i].downcast_ref::<Data>().unwrap();
    assert!(Arc::ptr_eq(at(0), &prior));
    assert!(Arc::ptr_eq(at(1), at(3)));
    assert!(Arc::ptr_eq(
        at(1),
        &copies.clone_by_expression_tree(&second)?
    ));
    assert_eq!(*at(1).lock().unwrap(), [Some(17), None]);
    assert_eq!(*at(2).lock().unwrap(), [None, Some(i64::MIN)]);
    Ok(())
}

#[test]
fn jagged_object_array_keeps_shared_rows_without_registration() -> Result<()> {
    type Row = Rc<RefCell<Vec<Option<DbObject>>>>;
    type Grid = Rc<Vec<Row>>;
    let row = Row::default();
    let data = Rc::new(RefCell::new(vec![Some(1u32), None]));
    row.borrow_mut().push(Some(Box::new(data.clone())));
    let original: DbObject = Box::new(Rc::new(vec![row.clone(), row.clone(), Row::default()]));
    let copy = original.deep_copy()?;
    let grid = copy.downcast_ref::<Grid>().unwrap();
    assert!(!Rc::ptr_eq(&row, &grid[0]));
    assert!(Rc::ptr_eq(&grid[0], &grid[1]));
    assert!(grid[2].borrow().is_empty());
    data.borrow_mut()[0] = None;
    let target = grid[1].borrow();
    let values = target[0]
        .as_ref()
        .unwrap()
        .downcast_ref::<Rc<RefCell<Vec<Option<u32>>>>>()
        .unwrap();
    assert_eq!(&*values.borrow(), &[Some(1), None]);
    Ok(())
}

#[test]
fn boxed_owned_object_rows_keep_nulls_and_prebound_cells() -> Result<()> {
    type Grid = Vec<Option<Vec<Option<DbObject>>>>;
    let original = Rc::new(RefCell::new(vec![1u8]));
    let replacement = Rc::new(RefCell::new(vec![9u8]));
    let cell = || Some(Box::new(original.clone()) as DbObject);
    let rows: Grid = vec![None, Some(vec![]), Some(vec![cell(), None, cell()])];
    let boxed: DbObject = Box::new(rows);
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.bind_rc(&original, replacement.clone())?;
    let copy = copies.clone_by_expression_tree(&boxed)?;
    let result = copy.downcast_ref::<Grid>().unwrap();
    assert!(result[0].is_none());
    assert!(result[1].as_ref().unwrap().is_empty());
    let row = result[2].as_ref().unwrap();
    assert!(row[1].is_none());
    for i in [0, 2] {
        let value = row[i]
            .as_ref()
            .unwrap()
            .downcast_ref::<Rc<RefCell<Vec<u8>>>>()
            .unwrap();
        assert!(Rc::ptr_eq(value, &replacement));
    }
    let values: Vec<Vec<DbObject>> = vec![vec![Box::new(23i32), Box::new(String::from("β"))]];
    let input: DbObject = Box::new(values);
    let copy = copies.deep_copy_by_expression_tree(&input)?;
    let rows = copy.downcast_ref::<Vec<Vec<DbObject>>>().unwrap();
    assert_eq!(rows[0][0].downcast_ref::<i32>(), Some(&23));
    assert_eq!(rows[0][1].downcast_ref::<String>().unwrap(), "β");
    Ok(())
}

#[test]
fn boxed_jagged_objects_preserve_null_rows_aliases_and_cycles() -> Result<()> {
    type Row = Rc<RefCell<Vec<Option<DbObject>>>>;
    type Grid = Rc<RefCell<Vec<Option<Row>>>>;
    let row = Row::default();
    let grid: Grid = Rc::new(RefCell::new(vec![
        Some(row.clone()),
        None,
        Some(Row::default()),
        Some(row.clone()),
    ]));
    row.borrow_mut().extend([
        None,
        Some(Box::new(42i32) as DbObject),
        Some(Box::new(grid.clone())),
    ]);
    let boxed: DbObject = Box::new(grid.clone());
    let mut copies = DeepCopyByExpressionTrees::default();
    let guard = row.borrow_mut();
    assert!(copies.clone_by_expression_tree(&boxed).is_err());
    assert!(copies.is_empty());
    drop(guard);
    let cloned = copies.deep_copy_by_expression_tree(&boxed)?;
    let target = cloned.downcast_ref::<Grid>().unwrap();
    assert!(Rc::ptr_eq(target, &copies.clone_by_expression_tree(&grid)?));
    assert!(!Rc::ptr_eq(target, &grid));
    row.borrow_mut().clear();
    let rows = target.borrow();
    assert!(rows[1].is_none());
    assert!(rows[2].as_ref().unwrap().borrow().is_empty());
    let first = rows[0].as_ref().unwrap();
    assert!(Rc::ptr_eq(first, rows[3].as_ref().unwrap()));
    let mut cells = first.borrow_mut();
    assert!(cells[0].is_none());
    assert_eq!(cells[1].as_ref().unwrap().downcast_ref::<i32>(), Some(&42));
    let back = cells.pop().unwrap().unwrap();
    assert!(Rc::ptr_eq(target, back.downcast_ref::<Grid>().unwrap()));
    Ok(())
}

#[test]
fn boxed_jagged_values_distinguish_null_rows_empty_rows_and_null_elements() -> Result<()> {
    let source = vec![Some(vec![Some(-2i32), None]), None, Some(vec![])];
    let input: DbObject = Box::new(source.clone());
    let copy = input.deep_copy()?;
    assert_eq!(
        copy.downcast_ref::<Vec<Option<Vec<Option<i32>>>>>(),
        Some(&source)
    );
    let bytes = vec![vec![0u8, 255], vec![], vec![3, 4, 5]];
    let input: DbObject = Box::new(bytes.clone());
    assert_eq!(
        input.deep_copy()?.downcast_ref::<Vec<Vec<u8>>>(),
        Some(&bytes)
    );
    Ok(())
}

#[test]
fn boxed_jagged_rows_preserve_shared_arcs_and_release_failed_copies() -> Result<()> {
    type Array<T> = Arc<Mutex<Vec<T>>>;
    type Grid = Array<Option<Array<Option<u8>>>>;
    let first = Arc::new(Mutex::new(vec![Some(1u8), None]));
    let second = Arc::new(Mutex::new(vec![Some(2u8)]));
    let grid: Grid = Arc::new(Mutex::new(vec![
        Some(first.clone()),
        None,
        Some(second.clone()),
        Some(first.clone()),
    ]));
    let root: DbObject = Box::new(grid.clone());
    let mut copies = DeepCopyByExpressionTrees::default();
    let guard = second.lock().unwrap();
    assert!(copies.deep_copy_by_expression_tree(&root).is_err());
    assert!(copies.is_empty());
    drop(guard);
    let cloned = copies.clone_by_expression_tree(&root)?;
    let typed = copies.deep_copy_by_expression_tree(&grid)?;
    assert!(Arc::ptr_eq(&typed, cloned.downcast_ref::<Grid>().unwrap()));
    assert_eq!(copies.len(), 3);
    first.lock().unwrap().clear();
    let target = typed.lock().unwrap();
    assert!(target[1].is_none());
    let a = target[0].as_ref().unwrap();
    assert!(Arc::ptr_eq(a, target[3].as_ref().unwrap()));
    assert!(!Arc::ptr_eq(a, &first));
    assert_eq!(*a.lock().unwrap(), [Some(1), None]);
    Ok(())
}

#[test]
fn seeded_jagged_rows_are_shared_across_typed_and_erased_roots() -> Result<()> {
    type Array<T> = Rc<RefCell<Vec<T>>>;
    type Grid = Array<Option<Array<u16>>>;
    let row = Rc::new(RefCell::new(vec![1u16]));
    let prior = Rc::new(RefCell::new(vec![42u16]));
    let grid: Grid = Rc::new(RefCell::new(vec![
        Some(row.clone()),
        None,
        Some(row.clone()),
    ]));
    let root: DbObject = Box::new(grid.clone());
    let mut copies = DeepCopyByExpressionTrees::default();
    copies.bind_rc(&row, prior.clone())?;
    let result = copies.clone_by_expression_tree(&root)?;
    let target = result.downcast_ref::<Grid>().unwrap();
    assert!(!Rc::ptr_eq(target, &grid));
    assert!(Rc::ptr_eq(
        target,
        &copies.deep_copy_by_expression_tree(&grid)?
    ));
    let cells = target.borrow();
    for index in [0, 2] {
        assert!(Rc::ptr_eq(cells[index].as_ref().unwrap(), &prior));
    }
    assert!(cells[1].is_none());
    assert_eq!(copies.len(), 2);
    Ok(())
}

#[test]
fn registered_types_are_local_and_failure_unwinds_new_nodes() -> Result<()> {
    type Custom = Rc<RefCell<Node>>;
    let custom = Custom::default();
    custom.borrow_mut().name = "typed".into();
    let root = Rc::new(RefCell::new(Vec::<DbObject>::new()));
    root.borrow_mut().push(Box::new(root.clone()));
    root.borrow_mut().push(Box::new(custom.clone()));
    let mut copies = DeepCopyByExpressionTrees::default();
    let error = copies.deep_copy_by_expression_tree(&root).err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert!(copies.is_empty());
    copies.register_object_type::<Custom>();
    let result = copies.clone_by_expression_tree(&root)?;
    let node = result.borrow()[1].downcast_ref::<Custom>().unwrap().clone();
    assert!(!Rc::ptr_eq(&node, &custom));
    assert_eq!(node.borrow().name, "typed");
    assert!(Rc::ptr_eq(
        &copies.deep_copy_by_expression_tree(&custom)?,
        &node
    ));
    copies.clear();
    let fresh = copies.deep_copy_by_expression_tree(&root.borrow()[1])?;
    assert!(!Rc::ptr_eq(fresh.downcast_ref().unwrap(), &node));
    assert!(root.borrow()[1].deep_copy().is_err());
    root.borrow_mut().clear();
    result.borrow_mut().clear();
    Ok(())
}
