//! Directional raw-trie iterators. The root borrows the trie, so yielded
//! rows remain valid even after the iterator object has been dropped.
use super::{LTrie, LTrieRootNode, LTrieRow};
use crate::{
    Result, Scan,
    storage::{Storage, StorageLayer},
};

pub struct Forward<'a, S: Storage = StorageLayer> {
    tree: &'a LTrie<S>,
    pub return_key_value_pair: bool,
    /// Last matched branch index, starting at -1 for no match.
    pub prefix_deep: i32,
}
pub struct Backward<'a, S: Storage = StorageLayer> {
    tree: &'a LTrie<S>,
    return_key_value_pair: bool,
}
impl<'a, S: Storage> Forward<'a, S> {
    pub fn new(root: &LTrieRootNode<'a, S>, lazy: bool) -> Self {
        Self {
            tree: root.tree,
            return_key_value_pair: !lazy,
            prefix_deep: -1,
        }
    }
    pub fn for_minimal(&self, committed: bool) -> Result<LTrieRow<'a, S>> {
        self.tree
            .iterate_forward_for_minimal(committed, !self.return_key_value_pair)
    }
    /// Accumulates the matched depth just like the public .NET helper.
    /// The closest-prefix operation below resets it before probing.
    pub fn prefix_helper(&mut self, key: &[u8], committed: bool) -> Result<()> {
        self.prefix_deep = self
            .prefix_deep
            .wrapping_add(self.tree.prefix_steps(key, committed)? as i32);
        Ok(())
    }
    pub fn closest_prefix(
        &mut self,
        key: &[u8],
        committed: bool,
    ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
        let prefix = if key.is_empty() {
            key
        } else {
            self.prefix_deep = -1;
            self.prefix_helper(key, committed)?;
            &key[..(self.prefix_deep + 1) as usize]
        };
        self.starts_with(prefix, committed)
    }
}
impl<'a, S: Storage> Backward<'a, S> {
    pub fn new(root: &LTrieRootNode<'a, S>, lazy: bool) -> Self {
        Self {
            tree: root.tree,
            return_key_value_pair: !lazy,
        }
    }
    pub fn for_maximal(&self, committed: bool) -> Result<LTrieRow<'a, S>> {
        self.tree
            .iterate_backward_for_maximal(committed, !self.return_key_value_pair)
    }
    pub fn closest_prefix(
        &self,
        key: &[u8],
        committed: bool,
    ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
        self.starts_with(&key[..self.tree.prefix_steps(key, committed)?], committed)
    }
}

macro_rules! iteration {
    ($name:ident,$scan:expr) => {
        impl<'a, S: Storage> $name<'a, S> {
            fn rows(
                &self,
                mut scan: Scan,
                committed: bool,
            ) -> impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S> {
                if self.return_key_value_pair {
                    scan = scan.eager();
                }
                let root = if committed {
                    self.tree.get_trie_read_node()
                } else {
                    self.tree.draft_root()
                };
                root.iterate(scan)
            }
            pub fn iterate(
                &self,
                committed: bool,
            ) -> impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S> {
                self.rows($scan, committed)
            }
            pub fn start_from(
                &self,
                start: &[u8],
                inclusive: bool,
                committed: bool,
            ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
                Ok(self.rows($scan.start(start, inclusive)?, committed))
            }
            pub fn from_to(
                &self,
                start: &[u8],
                stop: &[u8],
                include_start: bool,
                include_stop: bool,
                committed: bool,
            ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
                Ok(self.rows(
                    $scan
                        .start(start, include_start)?
                        .stop(stop, include_stop)?,
                    committed,
                ))
            }
            pub fn skip(
                &self,
                n: u64,
                committed: bool,
            ) -> impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S> {
                self.rows(
                    $scan.skip(usize::try_from(n).unwrap_or(usize::MAX)),
                    committed,
                )
            }
            pub fn skip_from(
                &self,
                start: &[u8],
                n: u64,
                committed: bool,
            ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
                Ok(self.rows(
                    $scan
                        .start(start, false)?
                        .skip(usize::try_from(n).unwrap_or(usize::MAX)),
                    committed,
                ))
            }
            pub fn starts_with(
                &self,
                key: &[u8],
                committed: bool,
            ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
                Ok(self.rows($scan.prefix(key)?, committed))
            }
        }
    };
}
iteration!(Forward, Scan::default());
iteration!(Backward, Scan::default().backward());

/// Raw iteration arguments, including null CLR byte arrays. Use the
/// ordinary directional methods for non-null keys. A null start is
/// distinct from a missing bound and from an empty slice.
#[derive(Clone, Copy, Debug)]
pub enum Iteration<'key> {
    All,
    Skip(u64),
    SkipFrom(Option<&'key [u8]>, u64),
    StartFrom(Option<&'key [u8]>, bool),
    FromTo {
        start: Option<&'key [u8]>,
        stop: Option<&'key [u8]>,
        include_start: bool,
        include_stop: bool,
    },
    StartsWith(Option<&'key [u8]>),
    ClosestPrefix(Option<&'key [u8]>),
}

impl<'a, S: Storage> Forward<'a, S> {
    pub fn prefix_helper_net8(&mut self, key: Option<&[u8]>, committed: bool) -> Result<()> {
        self.prefix_helper(
            key.ok_or(crate::utils::FieldError::NullReference)?,
            committed,
        )
    }
    /// ClosestPrefix probes the root immediately. Other argument
    /// failures are reported by the first iterator step.
    pub fn iterate_net8(
        &mut self,
        query: Iteration<'_>,
        committed: bool,
    ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
        let root = self.tree.root(committed);
        let (rows, depth) = net8_rows(root, query, false, !self.return_key_value_pair)?;
        if let Some(depth) = depth {
            self.prefix_deep = depth
        }
        Ok(rows)
    }
}
impl<'a, S: Storage> Backward<'a, S> {
    pub fn iterate_net8(
        &self,
        query: Iteration<'_>,
        committed: bool,
    ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
        self.tree
            .root(committed)
            .iterate_net8(query, true, !self.return_key_value_pair)
    }
}
impl<'a, S: Storage> LTrieRootNode<'a, S> {
    pub fn iterate_net8(
        &self,
        query: Iteration<'_>,
        backward: bool,
        lazy: bool,
    ) -> Result<impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>> {
        let (rows, _) = net8_rows(self.tree.root(self.committed), query, backward, lazy)?;
        Ok(rows)
    }
}
impl<S: Storage> LTrie<S> {
    pub fn iterate_net8(
        &self,
        query: Iteration<'_>,
        backward: bool,
        committed: bool,
        lazy: bool,
    ) -> Result<impl Iterator<Item = Result<LTrieRow<'_, S>>> + '_> {
        self.root(committed).iterate_net8(query, backward, lazy)
    }
}

// Forward and backward scans use the same error timing. The root
// iterator visits only children on the requested side of start[0].
// A null stop is dereferenced only when such a child actually exists.
fn net8_rows<'a, S: Storage>(
    root: LTrieRootNode<'a, S>,
    query: Iteration<'_>,
    backward: bool,
    lazy: bool,
) -> Result<(
    impl Iterator<Item = Result<LTrieRow<'a, S>>> + use<'a, S>,
    Option<i32>,
)> {
    use crate::utils::FieldError::NullReference;
    let mut scan = Scan::default();
    if backward {
        scan = scan.backward()
    }
    if !lazy {
        scan = scan.eager()
    }
    let mut depth = None;
    let mut failure = None;
    let selection = match query {
        Iteration::All => Some(scan),
        Iteration::Skip(n) => Some(scan.skip(usize::try_from(n).unwrap_or(usize::MAX))),
        Iteration::SkipFrom(Some(key), n) => Some(
            scan.start(key, false)?
                .skip(usize::try_from(n).unwrap_or(usize::MAX)),
        ),
        Iteration::StartFrom(Some(key), include) => Some(scan.start(key, include)?),
        Iteration::FromTo {
            start: Some(start),
            stop: Some(stop),
            include_start,
            include_stop,
        } => Some(scan.start(start, include_start)?.stop(stop, include_stop)?),
        Iteration::FromTo {
            start: Some(start),
            stop: None,
            ..
        } => {
            let index = root.tree.index(root.committed);
            let visible = if backward {
                index
                    .first_key_value()
                    .is_some_and(|(key, _)| key.first() <= start.first())
            } else {
                index
                    .last_key_value()
                    .is_some_and(|(key, _)| key.first() >= start.first())
            };
            if visible {
                failure = Some(NullReference)
            }
            None
        }
        Iteration::StartsWith(Some(key)) => Some(scan.prefix(key)?),
        Iteration::ClosestPrefix(key) => {
            let key = key.ok_or(NullReference)?;
            let n = root.tree.prefix_steps(key, root.committed)?;
            if !key.is_empty() {
                depth = Some(n as i32 - 1)
            }
            Some(scan.prefix(&key[..n])?)
        }
        _ => {
            failure = Some(NullReference);
            None
        }
    };
    let rows = selection
        .map(|scan| root.iterate(scan))
        .into_iter()
        .flatten();
    Ok((
        failure.into_iter().map(|e| Err(e.into())).chain(rows),
        depth,
    ))
}
