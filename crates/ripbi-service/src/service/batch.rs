//! One workspace review can revisit the same workspace listings, reports,
//! or downstream models many times. Keep only successful results in memory
//! during that review. The next invocation must see fresh service state.
use std::cell::RefCell;
use std::collections::HashMap;

use super::{Audience, Definition, DefinitionRequest, Service};

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

#[derive(Default)]
pub(super) struct Cache {
    pub(super) pages: HashMap<(Audience, String), Vec<u8>>,
    pub(super) definitions: HashMap<DefinitionRequest, Definition>,
    bytes: usize,
}

impl Cache {
    fn reserve(&mut self, size: usize) -> bool {
        if self.pages.len() + self.definitions.len() >= MAX_ENTRIES || size > MAX_BYTES - self.bytes
        {
            return false;
        }
        self.bytes += size;
        true
    }

    pub(super) fn page(&mut self, audience: Audience, url: &str, body: Vec<u8>) {
        if self.reserve(body.len() + url.len()) {
            self.pages.insert((audience, url.to_owned()), body);
        }
    }

    pub(super) fn save(&mut self, request: &DefinitionRequest, definition: &Definition) {
        let key = request.cache_key();
        if self.definitions.contains_key(&key) {
            return;
        }
        let size = definition
            .parts
            .iter()
            .map(|p| {
                std::mem::size_of_val(p) + p.payload.len() + p.path.len() + p.payload_type.len()
            })
            .sum();
        if self.reserve(size) {
            self.definitions.insert(key, definition.clone());
        }
    }
}

impl DefinitionRequest {
    pub(super) fn cache_key(&self) -> Self {
        Self {
            workspace_id: self.workspace_id.to_ascii_lowercase(),
            item_id: self.item_id.to_ascii_lowercase(),
            ..self.clone()
        }
    }
}

impl Service {
    /// Share a bounded snapshot of successful listings and exports while
    /// running a batch of related fetches. Polls and errors always stay live.
    /// Drop all cached payloads on return, including early exits.
    pub fn batch<T>(&self, run: impl FnOnce() -> T) -> T {
        struct Reset<'a>(&'a RefCell<Option<Cache>>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().take();
            }
        }
        if self.batch_cache.borrow().is_some() {
            return run();
        }
        self.batch_cache.replace(Some(Cache::default()));
        let _reset = Reset(&self.batch_cache);
        run()
    }
}
