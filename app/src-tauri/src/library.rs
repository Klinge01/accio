//! A small list the user edits in Settings (snippets, quicklinks), kept in memory for the
//! launcher and saved as one JSON setting.

use accio_core::store::Store;
use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::sync::Mutex;

pub trait Record: Clone + Serialize + DeserializeOwned {
    fn id(&self) -> u64;
    fn set_id(&mut self, id: u64);
}

pub struct Library<T> {
    key: &'static str,
    items: Mutex<Vec<T>>,
    /// Serializes writers, so readers never wait on the database behind `items`.
    writing: Mutex<()>,
}

impl<T: Record> Library<T> {
    /// Reads the saved list, or starts with `initial` when nothing was ever saved.
    pub fn load(store: &Store, key: &'static str, initial: fn() -> Vec<T>) -> Result<Self> {
        let items = match store.setting(key)? {
            Some(json) => serde_json::from_str(&json).with_context(|| format!("reading saved {key}"))?,
            None => initial(),
        };
        Ok(Self::with(key, items))
    }

    pub fn with(key: &'static str, items: Vec<T>) -> Self {
        Self {
            key,
            items: Mutex::new(items),
            writing: Mutex::new(()),
        }
    }

    pub fn all(&self) -> Vec<T> {
        self.items.lock().unwrap().clone()
    }

    pub fn get(&self, id: u64) -> Option<T> {
        self.items
            .lock()
            .unwrap()
            .iter()
            .find(|item| item.id() == id)
            .cloned()
    }

    /// Adds `item`, or replaces the one with its id. `check` sees the other items.
    pub fn put(
        &self,
        store: &Store,
        id: Option<u64>,
        mut item: T,
        check: impl FnOnce(&[T], &T) -> Result<()>,
    ) -> Result<u64> {
        let _writer = self.writing.lock().unwrap();
        let mut items = self.all();
        let id = match id {
            Some(id) => {
                let at = items
                    .iter()
                    .position(|existing| existing.id() == id)
                    .context("That item no longer exists")?;
                items.remove(at);
                id
            }
            None => items.iter().map(Record::id).max().unwrap_or(0) + 1,
        };
        item.set_id(id);
        check(&items, &item)?;
        items.push(item);
        items.sort_by_key(Record::id);
        self.replace(store, items)?;
        Ok(id)
    }

    /// Adds `item` as the newest and drops the oldest beyond `limit`.
    pub fn push(&self, store: &Store, mut item: T, limit: usize) -> Result<u64> {
        let _writer = self.writing.lock().unwrap();
        let mut items = self.all();
        let id = items.iter().map(Record::id).max().unwrap_or(0) + 1;
        item.set_id(id);
        items.push(item);
        let excess = items.len().saturating_sub(limit);
        items.drain(..excess);
        self.replace(store, items)?;
        Ok(id)
    }

    pub fn clear(&self, store: &Store) -> Result<()> {
        let _writer = self.writing.lock().unwrap();
        self.replace(store, Vec::new())
    }

    pub fn remove(&self, store: &Store, id: u64) -> Result<()> {
        let _writer = self.writing.lock().unwrap();
        let mut items = self.all();
        items.retain(|item| item.id() != id);
        self.replace(store, items)
    }

    fn replace(&self, store: &Store, items: Vec<T>) -> Result<()> {
        store.set_setting(self.key, &serde_json::to_string(&items)?)?;
        *self.items.lock().unwrap() = items;
        Ok(())
    }
}
