use std::collections::BTreeMap;
use std::ops::Bound;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fjall::{Database, Keyspace, KeyspaceCreateOptions, PersistMode};
use tbd_core::ir::{ConstraintDef, OperatorDef, RelvarDef, TypeDef, View};
use tbd_core::typecheck::Catalog;
use tbd_core::{Heading, ScalarType, Tuple, Value};

use crate::StorageError;
use crate::encoding::{decode_tuple, encode_value, encode_values};

type Result<T> = std::result::Result<T, StorageError>;

/// System relvar holding relvar definitions, keyed by name.
const SYS_RELVARS: u64 = 0;
/// System relvar holding constraint definitions, keyed by name.
const SYS_CONSTRAINTS: u64 = 1;
/// System relvar holding user-defined operator definitions, keyed by name.
const SYS_OPERATORS: u64 = 2;
/// System relvar holding user-defined type definitions, keyed by name.
const SYS_TYPES: u64 = 3;
/// System relvar claiming the names of user-defined operators and types,
/// which share a namespace (a type's selector is an operator named after
/// it). Declaring either writes the claim, so two transactions that
/// declare the same name conflict at commit even if one declares a type
/// and the other an operator.
const SYS_OPERATOR_NAMES: u64 = 4;
/// Ids below this are reserved for system relvars.
const FIRST_USER_RELVAR: u64 = 16;

const META_LAST_TS: &[u8] = b"last_committed_ts";
const META_NEXT_RELVAR: &[u8] = b"next_relvar_id";

/// fjall's maximum key length, in bytes.
const MAX_FJALL_KEY: usize = u16::MAX as usize;

const TOMBSTONE: u8 = 0;
const LIVE: u8 = 1;

/// The storage engine. Shared between sessions via `Arc`.
pub struct Engine {
    db: Database,
    data: Keyspace,
    meta: Keyspace,
    /// Serialises commits. A tokio mutex because constraint validation,
    /// which runs while it is held, is async.
    commit_lock: tokio::sync::Mutex<()>,
    last_committed: AtomicU64,
    next_relvar_id: AtomicU64,
}

impl Engine {
    pub fn open(path: impl AsRef<Path>) -> Result<Arc<Engine>> {
        let db = Database::builder(path).open()?;
        let data = db.keyspace("data", KeyspaceCreateOptions::default)?;
        let meta = db.keyspace("meta", KeyspaceCreateOptions::default)?;
        let read_u64 = |k: &[u8], default: u64| -> Result<u64> {
            Ok(match meta.get(k)? {
                Some(v) => u64::from_be_bytes(
                    v.as_ref()
                        .try_into()
                        .map_err(|_| StorageError::Corrupt("bad meta value".into()))?,
                ),
                None => default,
            })
        };
        let last = read_u64(META_LAST_TS, 0)?;
        let next = read_u64(META_NEXT_RELVAR, FIRST_USER_RELVAR)?;
        Ok(Arc::new(Engine {
            db,
            data,
            meta,
            commit_lock: tokio::sync::Mutex::new(()),
            last_committed: AtomicU64::new(last),
            next_relvar_id: AtomicU64::new(next),
        }))
    }

    /// The timestamp of the most recent commit.
    pub fn last_committed(&self) -> u64 {
        self.last_committed.load(Ordering::Acquire)
    }

    /// Starts a transaction reading from the latest committed snapshot.
    pub fn begin(self: &Arc<Self>) -> Transaction {
        Transaction {
            engine: self.clone(),
            read_ts: self.last_committed(),
            writes: Arc::new(BTreeMap::new()),
        }
    }

    /// Commits `txn`, returning its commit timestamp.
    ///
    /// `validate` is called while the commit lock is held, with a view of the
    /// latest committed state plus `txn`'s writes. Because commits are
    /// serialised, if every commit validates against that view then the
    /// database never reaches a state that fails validation, even though
    /// transactions run concurrently under snapshot isolation.
    pub async fn commit<E>(
        self: &Arc<Self>,
        txn: Transaction,
        validate: impl AsyncFnOnce(&Transaction) -> std::result::Result<(), E>,
    ) -> std::result::Result<u64, E>
    where
        E: From<StorageError>,
    {
        if txn.writes.is_empty() {
            return Ok(txn.read_ts);
        }
        let _guard = self.commit_lock.lock().await;

        // First committer wins: any key we wrote must not have been changed
        // by a transaction that committed after our snapshot.
        for key in txn.writes.keys() {
            if let Some(ts) = self.latest_version_ts(key)?
                && ts > txn.read_ts
            {
                return Err(StorageError::Conflict.into());
            }
        }

        let view = Transaction {
            engine: self.clone(),
            read_ts: self.last_committed(),
            writes: txn.writes,
        };
        validate(&view).await?;

        let commit_ts = self.last_committed() + 1;
        let mut batch = self.db.batch().durability(Some(PersistMode::SyncAll));
        for (key, payload) in view.writes.iter() {
            let mut k = Vec::with_capacity(key.len() + 8);
            k.extend_from_slice(key);
            k.extend_from_slice(&(!commit_ts).to_be_bytes());
            let v = match payload {
                None => vec![TOMBSTONE],
                Some(bytes) => {
                    let mut v = Vec::with_capacity(bytes.len() + 1);
                    v.push(LIVE);
                    v.extend_from_slice(bytes);
                    v
                }
            };
            batch.insert(&self.data, k, v);
        }
        batch.insert(&self.meta, META_LAST_TS, commit_ts.to_be_bytes());
        batch.insert(
            &self.meta,
            META_NEXT_RELVAR,
            self.next_relvar_id.load(Ordering::Acquire).to_be_bytes(),
        );
        batch.commit().map_err(StorageError::from)?;
        // Publish only after the batch is applied, so a reader that sees
        // this timestamp sees all of the commit's writes.
        self.last_committed.store(commit_ts, Ordering::Release);
        Ok(commit_ts)
    }

    /// Commit timestamp of the newest version of `key`, if any.
    fn latest_version_ts(&self, key: &[u8]) -> Result<Option<u64>> {
        let mut lo = key.to_vec();
        lo.extend_from_slice(&[0; 8]);
        let mut hi = key.to_vec();
        hi.extend_from_slice(&[0xFF; 8]);
        match self.data.range(lo..=hi).next() {
            None => Ok(None),
            Some(guard) => {
                let k = guard.key()?;
                Ok(Some(version_of(&k)?))
            }
        }
    }

    /// The visible version of every key under `prefix` as of `ts`, in key
    /// order, read lazily.
    fn scan_committed(&self, prefix: &[u8], ts: u64) -> CommittedIter {
        CommittedIter {
            inner: self.data.prefix(prefix),
            ts,
            current: None,
            failed: false,
        }
    }
}

/// Committed entries visible at a timestamp, streamed from fjall.
///
/// Versions of a key are stored newest first (the version suffix is the
/// inverted commit timestamp), so the first version at or below `ts` is the
/// visible one and the rest of that key's versions are skipped.
struct CommittedIter {
    inner: fjall::Iter,
    ts: u64,
    /// The user key most recently resolved, whose older versions to skip.
    current: Option<Vec<u8>>,
    /// Set once an error is returned. The iteration ends there: the failed
    /// entry's key was never resolved, so going on could yield one of its
    /// older versions as if it were the visible one.
    failed: bool,
}

impl Iterator for CommittedIter {
    /// `(user key, tuple bytes)` for each live key.
    type Item = Result<(Vec<u8>, Vec<u8>)>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        for guard in self.inner.by_ref() {
            let step = (|| {
                let (k, v) = guard.into_inner()?;
                let user_key = &k[..k.len().saturating_sub(8)];
                if self.current.as_deref() == Some(user_key) {
                    return Ok(None); // already resolved this key
                }
                if version_of(&k)? > self.ts {
                    return Ok(None); // too new; an older version may follow
                }
                self.current = Some(user_key.to_vec());
                Ok(match v.first() {
                    Some(&LIVE) => Some((user_key.to_vec(), v[1..].to_vec())),
                    _ => None, // tombstone: the key is absent at `ts`
                })
            })();
            match step {
                Ok(None) => continue,
                Ok(Some(entry)) => return Some(Ok(entry)),
                Err(e) => {
                    self.failed = true;
                    return Some(Err(e));
                }
            }
        }
        None
    }
}

type Writes = BTreeMap<Vec<u8>, Option<Vec<u8>>>;

/// Live entries under a prefix as a transaction sees them: committed data
/// merged, in key order, with the transaction's own writes. A write
/// (insert or delete) wins over the committed entry with the same key.
///
/// Owns everything it reads from, so it can outlive the transaction that
/// created it and move to another thread.
pub(crate) struct RawScan {
    committed: std::iter::Peekable<CommittedIter>,
    writes: Arc<Writes>,
    prefix: Vec<u8>,
    /// The next own write under the prefix, not yet merged.
    next_write: Option<(Vec<u8>, Option<Vec<u8>>)>,
}

impl RawScan {
    fn new(engine: &Engine, read_ts: u64, writes: Arc<Writes>, prefix: &[u8]) -> Self {
        let mut scan = RawScan {
            committed: engine.scan_committed(prefix, read_ts).peekable(),
            writes,
            prefix: prefix.to_vec(),
            next_write: None,
        };
        scan.next_write = scan.write_from(Bound::Included(prefix.to_vec()));
        scan
    }

    /// The first own write under the prefix starting at `from`. Looked up
    /// afresh each time rather than holding an iterator into `writes`, which
    /// would borrow from this struct.
    fn write_from(&self, from: Bound<Vec<u8>>) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        self.writes
            .range((from, Bound::Unbounded))
            .next()
            .filter(|(k, _)| k.starts_with(&self.prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
    }

    fn take_write(&mut self) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        let w = self.next_write.take()?;
        self.next_write = self.write_from(Bound::Excluded(w.0.clone()));
        Some(w)
    }
}

impl Iterator for RawScan {
    type Item = Result<(Vec<u8>, Vec<u8>)>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let committed_key = match self.committed.peek() {
                Some(Ok((k, _))) => Some(k.as_slice()),
                Some(Err(_)) => return self.committed.next(),
                None => None,
            };
            let write_key = self.next_write.as_ref().map(|(k, _)| k.as_slice());
            let (from_write, skip_committed) = match (committed_key, write_key) {
                (None, None) => return None,
                (Some(_), None) => (false, false),
                (None, Some(_)) => (true, false),
                (Some(c), Some(w)) => match c.cmp(w) {
                    std::cmp::Ordering::Less => (false, false),
                    std::cmp::Ordering::Greater => (true, false),
                    std::cmp::Ordering::Equal => (true, true),
                },
            };
            if !from_write {
                return self.committed.next();
            }
            if skip_committed {
                self.committed.next();
            }
            let (k, v) = self.take_write().expect("peeked");
            if let Some(v) = v {
                return Some(Ok((k, v)));
            }
            // An own delete: nothing to yield for this key.
        }
    }
}

/// Tuples of one relvar, decoded as they are read.
pub struct TupleScan {
    raw: RawScan,
    types: Vec<ScalarType>,
}

impl Iterator for TupleScan {
    type Item = Result<Tuple>;

    fn next(&mut self) -> Option<Self::Item> {
        let (_, bytes) = match self.raw.next()? {
            Ok(entry) => entry,
            Err(e) => return Some(Err(e)),
        };
        Some(decode_tuple(&self.types, &bytes))
    }
}

/// A transaction's view of the database frozen at one moment: its snapshot
/// timestamp plus its writes so far. Cheap to take, and unaffected by the
/// transaction's later writes (which copy the write buffer if a snapshot
/// still shares it), so a statement can read the state it started from while
/// it writes.
#[derive(Clone)]
pub struct Snapshot {
    engine: Arc<Engine>,
    read_ts: u64,
    writes: Arc<Writes>,
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("read_ts", &self.read_ts)
            .field("own_writes", &self.writes.len())
            .finish()
    }
}

impl Snapshot {
    /// Every tuple of `def`, in key order, read lazily.
    pub fn scan(&self, def: &RelvarDef) -> TupleScan {
        TupleScan {
            raw: RawScan::new(
                &self.engine,
                self.read_ts,
                self.writes.clone(),
                &relvar_prefix(def.id),
            ),
            types: def.heading.iter().map(|(_, t)| t.clone()).collect(),
        }
    }
}

fn version_of(k: &[u8]) -> Result<u64> {
    let tail: [u8; 8] = k
        .get(k.len().saturating_sub(8)..)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| StorageError::Corrupt("short data key".into()))?;
    Ok(!u64::from_be_bytes(tail))
}

fn relvar_prefix(id: u64) -> [u8; 8] {
    id.to_be_bytes()
}

fn storage_key(id: u64, key_vals: &[&Value]) -> Vec<u8> {
    let mut k = relvar_prefix(id).to_vec();
    encode_values(key_vals.iter().copied(), &mut k);
    k
}

fn name_key(sys: u64, name: &str) -> Vec<u8> {
    let mut k = relvar_prefix(sys).to_vec();
    encode_value(&Value::Char(name.to_string()), &mut k);
    k
}

/// A transaction: a snapshot timestamp plus buffered writes.
///
/// Reads see the snapshot overlaid with the transaction's own writes.
#[derive(Clone)]
pub struct Transaction {
    engine: Arc<Engine>,
    read_ts: u64,
    /// Storage key (without version) to encoded tuple, or `None` to delete.
    /// Shared with any [`Snapshot`] taken of the transaction; a write after
    /// a snapshot copies it first (`Arc::make_mut`), so snapshots stay frozen.
    writes: Arc<Writes>,
}

impl Transaction {
    pub fn read_ts(&self) -> u64 {
        self.read_ts
    }

    pub fn has_writes(&self) -> bool {
        !self.writes.is_empty()
    }

    /// The transaction's current view, frozen. Later writes to the
    /// transaction do not show through it.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            engine: self.engine.clone(),
            read_ts: self.read_ts,
            writes: self.writes.clone(),
        }
    }

    /// All live entries under `prefix`, as seen by this transaction.
    fn scan_raw(&self, prefix: &[u8]) -> RawScan {
        RawScan::new(&self.engine, self.read_ts, self.writes.clone(), prefix)
    }

    fn get_raw(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        if let Some(w) = self.writes.get(key) {
            return Ok(w.clone());
        }
        // A prefix scan on a full key yields exactly that key's versions,
        // because the key encoding is prefix-free.
        match self.engine.scan_committed(key, self.read_ts).next() {
            Some(Ok((k, v))) if k == key => Ok(Some(v)),
            Some(Err(e)) => Err(e),
            _ => Ok(None),
        }
    }

    // ---- catalog -------------------------------------------------------

    pub fn relvar(&self, name: &str) -> Result<Option<RelvarDef>> {
        self.get_raw(&name_key(SYS_RELVARS, name))?
            .map(|bytes| decode(&bytes))
            .transpose()
    }

    pub fn relvars(&self) -> Result<Vec<RelvarDef>> {
        self.scan_raw(&relvar_prefix(SYS_RELVARS))
            .map(|entry| decode(&entry?.1))
            .collect()
    }

    pub fn constraints(&self) -> Result<Vec<ConstraintDef>> {
        self.scan_raw(&relvar_prefix(SYS_CONSTRAINTS))
            .map(|entry| decode(&entry?.1))
            .collect()
    }

    pub fn create_relvar(
        &mut self,
        name: &str,
        heading: Heading,
        key: Vec<String>,
    ) -> Result<RelvarDef> {
        self.create(name, heading, key, None)
    }

    /// A view: a relvar whose tuples are its expression's. Its key is its
    /// whole heading (see `tbd_core::typecheck::resolve_view`).
    pub fn create_view(&mut self, name: &str, heading: Heading, view: View) -> Result<RelvarDef> {
        let key = heading.names().map(String::from).collect();
        self.create(name, heading, key, Some(view))
    }

    fn create(
        &mut self,
        name: &str,
        heading: Heading,
        key: Vec<String>,
        view: Option<View>,
    ) -> Result<RelvarDef> {
        if self.relvar(name)?.is_some() {
            return Err(StorageError::RelvarExists(name.to_string()));
        }
        let def = RelvarDef {
            name: name.to_string(),
            id: self.engine.next_relvar_id.fetch_add(1, Ordering::AcqRel),
            heading,
            key,
            view,
        };
        let bytes = serde_json::to_vec(&def).map_err(corrupt)?;
        self.write(name_key(SYS_RELVARS, name), Some(bytes))?;
        Ok(def)
    }

    pub fn create_constraint(&mut self, def: ConstraintDef) -> Result<()> {
        let key = name_key(SYS_CONSTRAINTS, &def.name);
        if self.get_raw(&key)?.is_some() {
            return Err(StorageError::ConstraintExists(def.name));
        }
        let bytes = serde_json::to_vec(&def).map_err(corrupt)?;
        self.write(key, Some(bytes))
    }

    pub fn operator(&self, name: &str) -> Result<Option<OperatorDef>> {
        self.get_raw(&name_key(SYS_OPERATORS, name))?
            .map(|bytes| decode(&bytes))
            .transpose()
    }

    pub fn create_operator(&mut self, def: OperatorDef) -> Result<()> {
        let key = name_key(SYS_OPERATORS, &def.name);
        if self.get_raw(&key)?.is_some() {
            return Err(StorageError::OperatorExists(def.name));
        }
        if self.type_def(&def.name)?.is_some() {
            return Err(StorageError::TypeExists(def.name));
        }
        self.claim_operator_name(&def.name)?;
        let bytes = serde_json::to_vec(&def).map_err(corrupt)?;
        self.write(key, Some(bytes))
    }

    pub fn type_def(&self, name: &str) -> Result<Option<TypeDef>> {
        self.get_raw(&name_key(SYS_TYPES, name))?
            .map(|bytes| decode(&bytes))
            .transpose()
    }

    pub fn create_type(&mut self, def: TypeDef) -> Result<()> {
        let name = &def.ty.name;
        let key = name_key(SYS_TYPES, name);
        if self.get_raw(&key)?.is_some() {
            return Err(StorageError::TypeExists(name.clone()));
        }
        if self.operator(name)?.is_some() {
            return Err(StorageError::OperatorExists(name.clone()));
        }
        self.claim_operator_name(name)?;
        let bytes = serde_json::to_vec(&def).map_err(corrupt)?;
        self.write(key, Some(bytes))
    }

    /// See [`SYS_OPERATOR_NAMES`].
    fn claim_operator_name(&mut self, name: &str) -> Result<()> {
        self.write(name_key(SYS_OPERATOR_NAMES, name), Some(Vec::new()))
    }

    // ---- tuples --------------------------------------------------------

    /// Every tuple of `def`, in key order.
    ///
    /// Collects [`Snapshot::scan`]; prefer that where the tuples can be
    /// consumed as they are read.
    pub fn scan(&self, def: &RelvarDef) -> Result<Vec<Tuple>> {
        self.snapshot().scan(def).collect()
    }

    /// Inserts `tuple`, returning whether it was new. Re-inserting an
    /// identical tuple is a no-op (relations are sets); a different tuple
    /// with the same key is a key violation.
    pub fn insert(&mut self, def: &RelvarDef, tuple: &Tuple) -> Result<bool> {
        let key = self.key_of(def, tuple);
        let mut bytes = Vec::new();
        encode_values(&tuple.0, &mut bytes);
        match self.get_raw(&key)? {
            Some(existing) if existing == bytes => Ok(false),
            Some(_) => Err(StorageError::KeyViolation {
                relvar: def.name.clone(),
                key: describe_key(def, tuple),
            }),
            None => {
                self.write(key, Some(bytes))?;
                Ok(true)
            }
        }
    }

    /// Buffers a write, rejecting keys too long for fjall once the version
    /// suffix is added (fjall panics on them rather than returning an error).
    fn write(&mut self, key: Vec<u8>, payload: Option<Vec<u8>>) -> Result<()> {
        if key.len() + 8 > MAX_FJALL_KEY {
            return Err(StorageError::KeyTooLong {
                len: key.len() + 8,
                max: MAX_FJALL_KEY,
            });
        }
        Arc::make_mut(&mut self.writes).insert(key, payload);
        Ok(())
    }

    /// Deletes the tuple with the same key as `tuple`, if present.
    pub fn delete(&mut self, def: &RelvarDef, tuple: &Tuple) -> Result<()> {
        let key = self.key_of(def, tuple);
        if self.get_raw(&key)?.is_some() {
            Arc::make_mut(&mut self.writes).insert(key, None);
        }
        Ok(())
    }

    fn key_of(&self, def: &RelvarDef, tuple: &Tuple) -> Vec<u8> {
        let vals: Vec<&Value> = def
            .key
            .iter()
            .map(|k| &tuple.0[def.heading.index_of(k).expect("key attr in heading")])
            .collect();
        storage_key(def.id, &vals)
    }
}

fn describe_key(def: &RelvarDef, tuple: &Tuple) -> String {
    let parts: Vec<String> = def
        .key
        .iter()
        .map(|k| format!("{k} {}", tuple.0[def.heading.index_of(k).unwrap()]))
        .collect();
    format!("{{ {} }}", parts.join(", "))
}

/// Decodes a catalog entry.
///
/// serde_json refuses input nested more than 128 levels, and each level of
/// an expression tree takes about three, so a stored constraint or operator
/// body that the parser accepted could not be read back. Expressions are
/// already bounded by the parser's depth limit (and inlined ones are never
/// stored), so the recursion here is bounded too.
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    de.disable_recursion_limit();
    let value = T::deserialize(&mut de).map_err(corrupt)?;
    de.end().map_err(corrupt)?;
    Ok(value)
}

fn corrupt(e: serde_json::Error) -> StorageError {
    StorageError::Corrupt(format!("catalog entry: {e}"))
}

/// A transaction is the catalog that type checking runs against, so DDL
/// earlier in the same transaction is visible to later statements.
impl Catalog for Transaction {
    fn relvar(&self, name: &str) -> Option<RelvarDef> {
        Transaction::relvar(self, name).ok().flatten()
    }

    fn operator(&self, name: &str) -> Option<OperatorDef> {
        Transaction::operator(self, name).ok().flatten()
    }

    fn type_def(&self, name: &str) -> Option<TypeDef> {
        Transaction::type_def(self, name).ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tbd_core::ir::OperatorBody;

    fn users_heading() -> Heading {
        [
            ("id".to_string(), ScalarType::Integer),
            ("name".to_string(), ScalarType::Char),
        ]
        .into_iter()
        .collect()
    }

    fn user(id: i64, name: &str) -> Tuple {
        // canonical order: id, name
        Tuple(vec![Value::Integer(id), Value::Char(name.into())])
    }

    async fn commit(e: &Arc<Engine>, t: Transaction) -> Result<u64> {
        e.commit(t, async |_: &Transaction| Ok::<(), StorageError>(()))
            .await
    }

    async fn setup() -> (tempfile::TempDir, Arc<Engine>, RelvarDef) {
        let dir = tempfile::tempdir().unwrap();
        let e = Engine::open(dir.path()).unwrap();
        let mut t = e.begin();
        let def = t
            .create_relvar("Users", users_heading(), vec!["id".into()])
            .unwrap();
        commit(&e, t).await.unwrap();
        (dir, e, def)
    }

    #[tokio::test]
    async fn snapshot_reads_ignore_later_commits() {
        let (_d, e, def) = setup().await;
        let reader = e.begin();

        let mut w = e.begin();
        w.insert(&def, &user(1, "alice")).unwrap();
        commit(&e, w).await.unwrap();

        assert!(reader.scan(&def).unwrap().is_empty());
        assert_eq!(e.begin().scan(&def).unwrap(), vec![user(1, "alice")]);
    }

    #[tokio::test]
    async fn reads_see_own_writes_and_deletes() {
        let (_d, e, def) = setup().await;
        let mut t = e.begin();
        t.insert(&def, &user(2, "bob")).unwrap();
        t.insert(&def, &user(1, "alice")).unwrap();
        assert_eq!(
            t.scan(&def).unwrap(),
            vec![user(1, "alice"), user(2, "bob")]
        );
        t.delete(&def, &user(1, "alice")).unwrap();
        assert_eq!(t.scan(&def).unwrap(), vec![user(2, "bob")]);
        commit(&e, t).await.unwrap();

        let mut t = e.begin();
        t.delete(&def, &user(2, "bob")).unwrap();
        commit(&e, t).await.unwrap();
        assert!(e.begin().scan(&def).unwrap().is_empty());
    }

    #[tokio::test]
    async fn first_committer_wins() {
        let (_d, e, def) = setup().await;
        let mut a = e.begin();
        let mut b = e.begin();
        a.insert(&def, &user(1, "alice")).unwrap();
        b.insert(&def, &user(1, "alicia")).unwrap();
        commit(&e, a).await.unwrap();
        assert!(matches!(commit(&e, b).await, Err(StorageError::Conflict)));
        assert_eq!(e.begin().scan(&def).unwrap(), vec![user(1, "alice")]);
    }

    #[tokio::test]
    async fn a_type_and_an_operator_cannot_both_take_a_name() {
        use tbd_core::Span;
        use tbd_core::ir::{ScalarExpr, ScalarExprKind};

        let (_d, e, _) = setup().await;
        let point = || TypeDef {
            ty: tbd_core::types::UserType {
                name: "P".into(),
                components: vec![("X".into(), ScalarType::Integer)],
            },
            constraint: None,
        };
        let op = || OperatorDef {
            name: "P".into(),
            params: vec![],
            returns: ScalarType::Integer,
            body: OperatorBody::Expr(ScalarExpr {
                kind: ScalarExprKind::Literal(Value::Integer(1)),
                span: Span { start: 0, end: 0 },
            }),
        };

        // Concurrently: the second to commit conflicts.
        let mut a = e.begin();
        let mut b = e.begin();
        a.create_type(point()).unwrap();
        b.create_operator(op()).unwrap();
        commit(&e, a).await.unwrap();
        assert!(matches!(commit(&e, b).await, Err(StorageError::Conflict)));
        assert!(e.begin().operator("P").unwrap().is_none());

        // In turn: the second is refused outright.
        let mut t = e.begin();
        assert!(matches!(
            t.create_operator(op()),
            Err(StorageError::TypeExists(_))
        ));
    }

    #[test]
    fn operators_stored_before_wasm_bodies_still_load() {
        // As an expression-bodied operator was stored before WASM bodies.
        let old = br#"{"name":"ONE","params":[],"returns":"Integer",
            "body":{"kind":{"Literal":{"Integer":1}},"span":{"start":0,"end":0}}}"#;
        let def: OperatorDef = serde_json::from_slice(old).unwrap();
        assert!(matches!(def.body, OperatorBody::Expr(_)));
        // And each kind of body round-trips.
        let wasm = OperatorDef {
            body: OperatorBody::Wasm("(module)".into()),
            ..def.clone()
        };
        for d in [def, wasm] {
            let back: OperatorDef =
                serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap();
            assert_eq!(back, d);
        }
        let neither = br#"{"name":"ONE","params":[],"returns":"Integer"}"#;
        assert!(serde_json::from_slice::<OperatorDef>(neither).is_err());
    }

    #[tokio::test]
    async fn disjoint_writers_both_commit() {
        let (_d, e, def) = setup().await;
        let mut a = e.begin();
        let mut b = e.begin();
        a.insert(&def, &user(1, "alice")).unwrap();
        b.insert(&def, &user(2, "bob")).unwrap();
        commit(&e, a).await.unwrap();
        commit(&e, b).await.unwrap();
        assert_eq!(e.begin().scan(&def).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn key_violation() {
        let (_d, e, def) = setup().await;
        let mut t = e.begin();
        assert!(t.insert(&def, &user(1, "alice")).unwrap());
        assert!(!t.insert(&def, &user(1, "alice")).unwrap()); // identical: no-op
        assert!(matches!(
            t.insert(&def, &user(1, "bob")),
            Err(StorageError::KeyViolation { .. })
        ));
    }

    #[tokio::test]
    async fn overlong_keys_are_rejected_not_panicked_on() {
        let (_d, e, _) = setup().await;
        let mut t = e.begin();
        let heading: Heading = [("k".to_string(), ScalarType::Char)].into_iter().collect();
        let def = t.create_relvar("Big", heading, vec!["k".into()]).unwrap();
        // 8-byte relvar prefix + string + 2-byte terminator + 8-byte version.
        let fits = "x".repeat(MAX_FJALL_KEY - 18);
        let too_long = "x".repeat(MAX_FJALL_KEY - 17);
        t.insert(&def, &Tuple(vec![Value::Char(fits)])).unwrap();
        assert!(matches!(
            t.insert(&def, &Tuple(vec![Value::Char(too_long)])),
            Err(StorageError::KeyTooLong { .. })
        ));
        commit(&e, t).await.unwrap();
    }

    #[tokio::test]
    async fn ddl_is_transactional() {
        let (_d, e, _) = setup().await;
        let mut t = e.begin();
        t.create_relvar("Orders", users_heading(), vec!["id".into()])
            .unwrap();
        assert!(t.relvar("Orders").unwrap().is_some());
        assert!(e.begin().relvar("Orders").unwrap().is_none());
        drop(t); // rollback
        assert!(e.begin().relvar("Orders").unwrap().is_none());
    }

    #[tokio::test]
    async fn failed_validation_aborts_commit() {
        let (_d, e, def) = setup().await;
        let mut t = e.begin();
        t.insert(&def, &user(1, "alice")).unwrap();
        let res = e
            .commit(t, async |view: &Transaction| {
                // The validator sees the pending write.
                assert_eq!(view.scan(&def).unwrap().len(), 1);
                Err(StorageError::Corrupt("nope".into()))
            })
            .await;
        assert!(res.is_err());
        assert!(e.begin().scan(&def).unwrap().is_empty());
    }

    #[tokio::test]
    async fn survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        {
            let e = Engine::open(dir.path()).unwrap();
            let mut t = e.begin();
            let def = t
                .create_relvar("Users", users_heading(), vec!["id".into()])
                .unwrap();
            t.insert(&def, &user(1, "alice")).unwrap();
            commit(&e, t).await.unwrap();
        }
        let e = Engine::open(dir.path()).unwrap();
        let t = e.begin();
        let def = t.relvar("Users").unwrap().unwrap();
        assert_eq!(t.scan(&def).unwrap(), vec![user(1, "alice")]);
        // New relvars must not reuse ids.
        let mut t = e.begin();
        let def2 = t
            .create_relvar("Orders", users_heading(), vec!["id".into()])
            .unwrap();
        assert!(def2.id > def.id);
    }

    #[tokio::test]
    async fn snapshot_is_frozen_against_later_writes() {
        let (_d, e, def) = setup().await;
        let mut t = e.begin();
        t.insert(&def, &user(1, "alice")).unwrap();
        let snap = t.snapshot();

        t.insert(&def, &user(2, "bob")).unwrap();
        t.delete(&def, &user(1, "alice")).unwrap();

        let frozen: Vec<Tuple> = snap.scan(&def).collect::<Result<_>>().unwrap();
        assert_eq!(frozen, vec![user(1, "alice")]);
        assert_eq!(t.scan(&def).unwrap(), vec![user(2, "bob")]);
    }

    #[tokio::test]
    async fn scans_outlive_the_transaction_and_cross_threads() {
        fn assert_send_static<T: Send + 'static>(_: &T) {}

        let (_d, e, def) = setup().await;
        let mut t = e.begin();
        t.insert(&def, &user(1, "alice")).unwrap();
        let scan = t.snapshot().scan(&def);
        assert_send_static(&scan);
        drop(t);

        let tuples = tokio::task::spawn_blocking(move || scan.collect::<Result<Vec<_>>>())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(tuples, vec![user(1, "alice")]);
    }

    #[tokio::test]
    async fn scans_are_lazy() {
        let (_d, e, def) = setup().await;
        let mut t = e.begin();
        for id in 0..1000 {
            t.insert(&def, &user(id, "x")).unwrap();
        }
        commit(&e, t).await.unwrap();

        let mut scan = e.begin().snapshot().scan(&def);
        let first: Vec<Tuple> = scan.by_ref().take(3).collect::<Result<_>>().unwrap();
        assert_eq!(first, vec![user(0, "x"), user(1, "x"), user(2, "x")]);
        assert_eq!(scan.next().unwrap().unwrap(), user(3, "x"));
    }

    /// Random inserts, updates and deletes over several commits, checking
    /// every scan (current transaction, older snapshots) against a model.
    #[tokio::test]
    async fn scans_match_a_model_across_versions_and_own_writes() {
        let (_d, e, def) = setup().await;
        // A small deterministic generator; no need for a dependency.
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut rand = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let to_tuples = |m: &BTreeMap<i64, String>| -> Vec<Tuple> {
            m.iter().map(|(id, name)| user(*id, name)).collect()
        };

        let mut committed: BTreeMap<i64, String> = BTreeMap::new();
        // Older readers, each with the state they must keep seeing.
        let mut readers: Vec<(Transaction, Vec<Tuple>)> = Vec::new();

        for round in 0..40 {
            let mut t = e.begin();
            let mut model = committed.clone();
            for _ in 0..rand(12) {
                let id = rand(24) as i64;
                match (model.get(&id).cloned(), rand(3)) {
                    (Some(old), 0) => {
                        t.delete(&def, &user(id, &old)).unwrap();
                        model.remove(&id);
                    }
                    (Some(old), _) => {
                        // An update: delete then insert under the same key.
                        let new = format!("v{round}-{}", rand(100));
                        t.delete(&def, &user(id, &old)).unwrap();
                        t.insert(&def, &user(id, &new)).unwrap();
                        model.insert(id, new);
                    }
                    (None, _) => {
                        let new = format!("v{round}");
                        assert!(t.insert(&def, &user(id, &new)).unwrap());
                        model.insert(id, new);
                    }
                }
                assert_eq!(t.scan(&def).unwrap(), to_tuples(&model), "round {round}");
            }
            if rand(4) == 0 {
                readers.push((e.begin(), to_tuples(&committed)));
            }
            if rand(5) == 0 {
                drop(t); // rolled back
            } else {
                commit(&e, t).await.unwrap();
                committed = model;
            }
            for (reader, expected) in &readers {
                assert_eq!(&reader.scan(&def).unwrap(), expected, "round {round}");
            }
        }
        assert_eq!(e.begin().scan(&def).unwrap(), to_tuples(&committed));
    }
}
