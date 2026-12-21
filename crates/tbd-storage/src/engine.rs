use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fjall::{Database, Keyspace, KeyspaceCreateOptions, PersistMode};
use tbd_core::ir::{ConstraintDef, RelvarDef};
use tbd_core::typecheck::Catalog;
use tbd_core::{Heading, ScalarType, Tuple, Value};

use crate::StorageError;
use crate::encoding::{decode_tuple, encode_value, encode_values};

type Result<T> = std::result::Result<T, StorageError>;

/// System relvar holding relvar definitions, keyed by name.
const SYS_RELVARS: u64 = 0;
/// System relvar holding constraint definitions, keyed by name.
const SYS_CONSTRAINTS: u64 = 1;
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
            writes: BTreeMap::new(),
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
        for (key, payload) in &view.writes {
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

    /// Reads the visible version of every key under `prefix` as of `ts`.
    fn scan_committed(&self, prefix: &[u8], ts: u64) -> Result<BTreeMap<Vec<u8>, Vec<u8>>> {
        let mut out = BTreeMap::new();
        let mut current: Option<Vec<u8>> = None;
        for guard in self.data.prefix(prefix) {
            let (k, v) = guard.into_inner()?;
            let user_key = &k[..k.len() - 8];
            if current.as_deref() == Some(user_key) {
                continue; // already resolved this key
            }
            if version_of(&k)? > ts {
                continue; // too new for this snapshot; an older version may follow
            }
            current = Some(user_key.to_vec());
            if v.first() == Some(&LIVE) {
                out.insert(user_key.to_vec(), v[1..].to_vec());
            }
        }
        Ok(out)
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
    writes: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
}

impl Transaction {
    pub fn read_ts(&self) -> u64 {
        self.read_ts
    }

    pub fn has_writes(&self) -> bool {
        !self.writes.is_empty()
    }

    /// All live entries under `prefix`, as seen by this transaction.
    fn scan_raw(&self, prefix: &[u8]) -> Result<BTreeMap<Vec<u8>, Vec<u8>>> {
        let mut out = self.engine.scan_committed(prefix, self.read_ts)?;
        let own = self
            .writes
            .range(prefix.to_vec()..)
            .take_while(|(k, _)| k.starts_with(prefix));
        for (k, v) in own {
            match v {
                Some(v) => out.insert(k.clone(), v.clone()),
                None => out.remove(k),
            };
        }
        Ok(out)
    }

    fn get_raw(&self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        if let Some(w) = self.writes.get(key) {
            return Ok(w.clone());
        }
        // A prefix scan on a full key yields exactly that key's versions,
        // because the key encoding is prefix-free.
        Ok(self.engine.scan_committed(key, self.read_ts)?.remove(key))
    }

    // ---- catalog -------------------------------------------------------

    pub fn relvar(&self, name: &str) -> Result<Option<RelvarDef>> {
        self.get_raw(&name_key(SYS_RELVARS, name))?
            .map(|bytes| serde_json::from_slice(&bytes).map_err(corrupt))
            .transpose()
    }

    pub fn relvars(&self) -> Result<Vec<RelvarDef>> {
        self.scan_raw(&relvar_prefix(SYS_RELVARS))?
            .values()
            .map(|bytes| serde_json::from_slice(bytes).map_err(corrupt))
            .collect()
    }

    pub fn constraints(&self) -> Result<Vec<ConstraintDef>> {
        self.scan_raw(&relvar_prefix(SYS_CONSTRAINTS))?
            .values()
            .map(|bytes| serde_json::from_slice(bytes).map_err(corrupt))
            .collect()
    }

    pub fn create_relvar(
        &mut self,
        name: &str,
        heading: Heading,
        key: Vec<String>,
    ) -> Result<RelvarDef> {
        if self.relvar(name)?.is_some() {
            return Err(StorageError::RelvarExists(name.to_string()));
        }
        let def = RelvarDef {
            name: name.to_string(),
            id: self.engine.next_relvar_id.fetch_add(1, Ordering::AcqRel),
            heading,
            key,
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

    // ---- tuples --------------------------------------------------------

    /// Every tuple of `def`, in key order.
    pub fn scan(&self, def: &RelvarDef) -> Result<Vec<Tuple>> {
        let types: Vec<ScalarType> = def.heading.iter().map(|(_, t)| t).collect();
        self.scan_raw(&relvar_prefix(def.id))?
            .values()
            .map(|bytes| decode_tuple(types.iter().copied(), bytes))
            .collect()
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
        self.writes.insert(key, payload);
        Ok(())
    }

    /// Deletes the tuple with the same key as `tuple`, if present.
    pub fn delete(&mut self, def: &RelvarDef, tuple: &Tuple) -> Result<()> {
        let key = self.key_of(def, tuple);
        if self.get_raw(&key)?.is_some() {
            self.writes.insert(key, None);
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

fn corrupt(e: serde_json::Error) -> StorageError {
    StorageError::Corrupt(format!("catalog entry: {e}"))
}

/// A transaction is the catalog that type checking runs against, so DDL
/// earlier in the same transaction is visible to later statements.
impl Catalog for Transaction {
    fn relvar(&self, name: &str) -> Option<RelvarDef> {
        Transaction::relvar(self, name).ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
