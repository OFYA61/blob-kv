use std::collections::{HashMap, hash_map};

#[derive(Debug, Clone, Copy)]
pub struct IndexEntry {
    pub log_index: usize,
    pub pos: u64,
}

impl IndexEntry {
    pub fn new(log_index: usize, pos: u64) -> Self {
        Self { log_index, pos }
    }
}

pub struct IndexManager {
    index: HashMap<String, IndexEntry>,
}

impl IndexManager {
    pub fn new() -> Self {
        Self {
            index: HashMap::new(),
        }
    }

    pub fn add(&mut self, key: &str, entry: IndexEntry) {
        self.index.insert(key.to_string(), entry);
    }

    pub fn get(&self, key: &str) -> Option<&IndexEntry> {
        self.index.get(key)
    }

    pub fn del(&mut self, key: &str) -> Option<IndexEntry> {
        self.index.remove(key)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }

    pub fn merge(&mut self, other: IndexManager) {
        self.index.extend(other.index);
    }
}

impl<'a> IntoIterator for &'a IndexManager {
    type Item = (&'a String, &'a IndexEntry);
    type IntoIter = hash_map::Iter<'a, String, IndexEntry>;

    fn into_iter(self) -> Self::IntoIter {
        self.index.iter()
    }
}
