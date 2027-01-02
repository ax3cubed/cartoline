//! The code viewer's git side (SRV-08): one repository handle per repo, a blob cache keyed by
//! content id with a line index, and a cap on the git reads running at once. `/source` and
//! `/diff` read blobs only through here, and only blobs the index named.
//!
//! Cost: a cache miss reads the blob once (its size checked from the header first) and scans it
//! for newlines once, O(S) for S bytes, at most [`SOURCE_MAX_BLOB`]; every page after that is
//! O(page). The cache holds at most [`CACHE_ENTRIES`] blobs and [`CACHE_BYTES`] bytes, and at most
//! [`GIT_SLOTS`] reads run at once, so a burst of cold pages holds at most 4 × 8 MB in flight. A
//! blob id names its content, so an entry never goes stale.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use cartoline_git::{GitError, ObjectId, Repo};

/// The biggest blob `/source` pages through.
pub(crate) const SOURCE_MAX_BLOB: u64 = 8 << 20;
pub(crate) const CACHE_ENTRIES: usize = 64;
pub(crate) const CACHE_BYTES: usize = 64 << 20;
pub(crate) const GIT_SLOTS: usize = 4;
/// The diff ranges cache's budget: 16 bytes a hunk, so about a million hunks across its entries.
pub(crate) const RANGES_BYTES: usize = 16 << 20;

/// The most one `/source` answer holds.
pub(crate) const MAX_LINES: usize = 400;
pub(crate) const MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    Binary,
    Lfs,
}

/// A blob read for the viewer: its bytes and where each line starts. Binary and LFS entries keep
/// only their kind.
#[derive(Debug)]
pub(crate) struct TextBlob {
    pub kind: Kind,
    pub bytes: Arc<[u8]>,
    /// The offset of each line's first byte, then the length: line `i` (1-based) is
    /// `starts[i - 1]..starts[i]`, so there are `starts.len() - 1` lines.
    starts: Box<[u32]>,
}

impl TextBlob {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        let kind = if bytes.starts_with(b"version https://git-lfs.github.com/spec/") {
            Kind::Lfs
        } else if cartoline_index::hunks::is_binary(&bytes) {
            Kind::Binary
        } else {
            Kind::Text
        };
        if kind != Kind::Text {
            return Self {
                kind,
                bytes: Arc::from(&[][..]),
                starts: Box::new([0]),
            };
        }
        let mut starts = Vec::with_capacity(bytes.len() / 32 + 2);
        starts.push(0u32);
        starts.extend(
            bytes
                .iter()
                .enumerate()
                .filter(|(_, b)| **b == b'\n')
                .map(|(i, _)| i as u32 + 1),
        );
        if bytes.last().is_some_and(|b| *b != b'\n') {
            starts.push(bytes.len() as u32);
        }
        Self {
            kind,
            bytes: Arc::from(bytes),
            starts: starts.into_boxed_slice(),
        }
    }

    /// Lines: the newlines, plus one for a last line without one; 0 for an empty file.
    pub(crate) fn total(&self) -> usize {
        self.starts.len() - 1
    }

    /// Line `i` (1-based) with its newline, if any.
    pub(crate) fn line(&self, i: usize) -> &[u8] {
        &self.bytes[self.starts[i - 1] as usize..self.starts[i] as usize]
    }

    fn cost(&self) -> usize {
        self.bytes.len() + self.starts.len() * 4 + 64
    }

    /// Lines `a..=b` (1-based), cut to [`MAX_LINES`] and [`MAX_BYTES`]. O(page).
    pub(crate) fn page(&self, a: usize, b: usize) -> SourcePage {
        let total = self.total();
        if a > total {
            return SourcePage {
                text: String::new(),
                window: None,
                total,
                truncated: None,
            };
        }
        let want = b.min(total);
        let mut last = want.min(a.saturating_add(MAX_LINES - 1));
        let mut truncated = (last < want).then_some(Truncated::Lines);
        let start = self.starts[a - 1] as usize;
        if self.starts[last] as usize - start > MAX_BYTES {
            // The last line that still fits: a binary search over the offsets.
            let limit = (start + MAX_BYTES) as u32;
            let fit = self.starts[a..=last].partition_point(|&e| e <= limit);
            if fit == 0 {
                // One line over the cap on its own: cut it at a character boundary, so the next
                // page starts on the next line instead of stalling on this one.
                let line = self.line(a);
                let mut cut = MAX_BYTES;
                while cut > 0 && (line[cut] & 0xC0) == 0x80 {
                    cut -= 1;
                }
                return SourcePage {
                    text: lossy_capped(&line[..cut], MAX_BYTES).0,
                    window: Some((a, a)),
                    total,
                    truncated: Some(Truncated::Line),
                };
            }
            last = a + fit - 1;
            truncated = Some(Truncated::Bytes);
        }
        let end = self.starts[last] as usize;
        if let Ok(text) = std::str::from_utf8(&self.bytes[start..end]) {
            return SourcePage {
                text: text.to_owned(),
                window: Some((a, last)),
                total,
                truncated,
            };
        }
        // Not UTF-8 (Latin-1, Shift-JIS): each bad byte becomes U+FFFD, 3 bytes, so the cap is
        // checked again on the text as sent, a line at a time. O(page).
        let mut text = String::new();
        for i in a..=last {
            let line = String::from_utf8_lossy(self.line(i));
            if text.len() + line.len() > MAX_BYTES {
                if i == a {
                    return SourcePage {
                        text: lossy_capped(self.line(a), MAX_BYTES).0,
                        window: Some((a, a)),
                        total,
                        truncated: Some(Truncated::Line),
                    };
                }
                return SourcePage {
                    text,
                    window: Some((a, i - 1)),
                    total,
                    truncated: Some(Truncated::Bytes),
                };
            }
            text.push_str(&line);
        }
        SourcePage {
            text,
            window: Some((a, last)),
            total,
            truncated,
        }
    }
}

/// `bytes` as text, invalid sequences replaced, cut to at most `cap` bytes at a character
/// boundary: a replacement character is 3 bytes, so the text of `cap` bytes can be longer. Says
/// whether it cut.
pub(crate) fn lossy_capped(bytes: &[u8], cap: usize) -> (String, bool) {
    let mut s = String::from_utf8_lossy(bytes).into_owned();
    if s.len() <= cap {
        return (s, false);
    }
    let mut c = cap;
    while !s.is_char_boundary(c) {
        c -= 1;
    }
    s.truncate(c);
    (s, true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Truncated {
    /// More lines were asked for than one answer holds.
    Lines,
    /// The lines were cut at the byte cap.
    Bytes,
    /// One line over the byte cap was cut.
    Line,
}

impl Truncated {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Bytes => "bytes",
            Self::Line => "line",
        }
    }
}

/// One `/source` answer: the text, the lines it holds (`None` past the end), the file's line count
/// and why it stopped short.
#[derive(Debug)]
pub(crate) struct SourcePage {
    pub text: String,
    pub window: Option<(usize, usize)>,
    pub total: usize,
    pub truncated: Option<Truncated>,
}

/// A least-recently-used map bounded by entries and by a cost. A vector scan: with 64 entries a
/// lookup is a few hundred nanoseconds, and no second index has to stay in step.
pub(crate) struct Lru<K, V> {
    entries: Vec<(K, V, usize)>,
    cost: usize,
    max_entries: usize,
    max_cost: usize,
}

impl<K: Eq + Clone, V: Clone> Lru<K, V> {
    pub(crate) fn new(max_entries: usize, max_cost: usize) -> Self {
        Self {
            entries: Vec::new(),
            cost: 0,
            max_entries,
            max_cost,
        }
    }

    pub(crate) fn get(&mut self, k: &K) -> Option<V> {
        let i = self.entries.iter().position(|e| &e.0 == k)?;
        let e = self.entries.remove(i);
        let v = e.1.clone();
        self.entries.push(e);
        Some(v)
    }

    pub(crate) fn put(&mut self, k: K, v: V, cost: usize) {
        if let Some(i) = self.entries.iter().position(|e| e.0 == k) {
            let e = self.entries.remove(i);
            self.cost -= e.2;
        }
        if cost > self.max_cost {
            return;
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries || self.cost + cost > self.max_cost)
        {
            let e = self.entries.remove(0);
            self.cost -= e.2;
        }
        self.cost += cost;
        self.entries.push((k, v, cost));
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn cost(&self) -> usize {
        self.cost
    }
}

/// A counting semaphore for the blocking pool, where a tokio permit can't be awaited.
struct Slots {
    free: Mutex<usize>,
    freed: Condvar,
}

struct Slot<'a>(&'a Slots);

impl Slots {
    fn take(&self) -> Slot<'_> {
        let mut n = self.free.lock().unwrap_or_else(|p| p.into_inner());
        while *n == 0 {
            n = self.freed.wait(n).unwrap_or_else(|p| p.into_inner());
        }
        *n -= 1;
        Slot(self)
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(|p| p.into_inner()) += 1;
        self.0.freed.notify_one();
    }
}

/// Why a blob couldn't be read.
#[derive(Debug)]
pub(crate) enum BlobError {
    /// Over the cap asked for, from its header.
    TooLarge,
    /// The repository or the object can't be read.
    Git(GitError),
}

/// A diff's uncapped hunks by (old blob, new blob); 16 bytes a hunk.
pub(crate) type Ranges = Lru<(ObjectId, ObjectId), Arc<[cartoline_index::hunks::Hunk]>>;

/// The blob and repo caches and the git read slots, one per server.
pub(crate) struct Code {
    repos: Mutex<HashMap<PathBuf, Arc<Repo>>>,
    blobs: Mutex<Lru<ObjectId, Arc<TextBlob>>>,
    /// Diff ranges by (old blob, new blob).
    pub(crate) ranges: Mutex<Ranges>,
    slots: Slots,
    /// Blob reads that went to git (for tests: a cache hit or an exact move reads none).
    pub(crate) reads: std::sync::atomic::AtomicU64,
}

impl Default for Code {
    fn default() -> Self {
        Self {
            repos: Mutex::new(HashMap::new()),
            blobs: Mutex::new(Lru::new(CACHE_ENTRIES, CACHE_BYTES)),
            ranges: Mutex::new(Lru::new(CACHE_ENTRIES, RANGES_BYTES)),
            slots: Slots {
                free: Mutex::new(GIT_SLOTS),
                freed: Condvar::new(),
            },
            reads: std::sync::atomic::AtomicU64::new(0),
        }
    }
}

impl Code {
    fn repo(&self, path: &Path) -> Result<Arc<Repo>, GitError> {
        let mut repos = self.repos.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(r) = repos.get(path) {
            return Ok(r.clone());
        }
        let r = Arc::new(Repo::open(path)?);
        repos.insert(path.to_owned(), r.clone());
        Ok(r)
    }

    fn forget(&self, path: &Path) {
        self.repos
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(path);
    }

    /// The blob `oid` of the repo at `path`, from the cache or read once (at most `max` bytes).
    /// A cached handle that fails (a repack removed its pack) is dropped and opened again once.
    pub(crate) fn blob(
        &self,
        path: &Path,
        oid: ObjectId,
        max: u64,
    ) -> Result<Arc<TextBlob>, BlobError> {
        if let Some(b) = self
            .blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&oid)
        {
            if b.bytes.len() as u64 > max {
                return Err(BlobError::TooLarge);
            }
            return Ok(b);
        }
        let _slot = self.slots.take();
        // Another request may have read it while this one waited for a slot.
        if let Some(b) = self
            .blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&oid)
        {
            return if b.bytes.len() as u64 > max {
                Err(BlobError::TooLarge)
            } else {
                Ok(b)
            };
        }
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let read = |repo: Arc<Repo>| match cartoline_git::read_blob(&repo.local(), oid, max) {
            Err(GitError::TooLarge { .. }) => Err(BlobError::TooLarge),
            r => r.map_err(BlobError::Git),
        };
        let bytes = match read(self.repo(path).map_err(BlobError::Git)?) {
            Err(BlobError::Git(_)) => {
                self.forget(path);
                read(self.repo(path).map_err(BlobError::Git)?)?
            }
            r => r?,
        };
        let blob = Arc::new(TextBlob::new(bytes));
        let cost = blob.cost();
        self.blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .put(oid, blob.clone(), cost);
        Ok(blob)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(s: &str) -> TextBlob {
        TextBlob::new(s.as_bytes().to_vec())
    }

    #[test]
    fn line_index_counts_like_an_editor() {
        assert_eq!(blob("").total(), 0);
        assert_eq!(blob("a").total(), 1);
        assert_eq!(blob("a\n").total(), 1);
        assert_eq!(blob("a\nb").total(), 2);
        assert_eq!(blob("\n\n\n").total(), 3);
        let crlf = blob("a\r\nb\r\n");
        assert_eq!(crlf.total(), 2);
        assert_eq!(crlf.line(2), b"b\r\n");
        assert_eq!(blob("a\0b").kind, Kind::Binary);
        assert_eq!(
            blob("version https://git-lfs.github.com/spec/v1\noid sha256:x\n").kind,
            Kind::Lfs
        );
    }

    #[test]
    fn windows_clamp_and_say_where_they_are() {
        let b = blob("1\n2\n3\n4\n5");
        let p = b.page(2, 3);
        assert_eq!(
            (p.text.as_str(), p.window, p.total),
            ("2\n3\n", Some((2, 3)), 5)
        );
        assert_eq!(p.truncated, None);
        let p = b.page(4, 99);
        assert_eq!((p.text.as_str(), p.window), ("4\n5", Some((4, 5))));
        let p = b.page(6, 9);
        assert_eq!((p.text.as_str(), p.window, p.total), ("", None, 5));
        let empty = blob("").page(1, 400);
        assert_eq!((empty.window, empty.total), (None, 0));
    }

    #[test]
    fn the_line_cap_holds() {
        let text: String = (1..=1000).map(|i| format!("{i}\n")).collect();
        let p = blob(&text).page(1, 1000);
        assert_eq!(p.window, Some((1, MAX_LINES)));
        assert_eq!(p.truncated, Some(Truncated::Lines));
        assert_eq!(p.total, 1000);
    }

    #[test]
    fn the_byte_cap_holds() {
        let line = "x".repeat(999) + "\n";
        let text = line.repeat(200);
        let p = blob(&text).page(1, 200);
        assert_eq!(p.truncated, Some(Truncated::Bytes));
        let (a, b) = p.window.unwrap();
        assert_eq!(a, 1);
        assert_eq!(b, MAX_BYTES / 1000);
        assert!(p.text.len() <= MAX_BYTES);
        assert_eq!(p.text.len(), b * 1000);
    }

    #[test]
    fn a_long_line_is_cut_at_a_character_and_the_next_page_moves_on() {
        // 'é' is two bytes, so the cap falls inside one.
        let long = "é".repeat(MAX_BYTES);
        let text = format!("short\n{long}\nafter\n");
        let b = blob(&text);
        let p = b.page(2, 3);
        assert_eq!(p.window, Some((2, 2)));
        assert_eq!(p.truncated, Some(Truncated::Line));
        assert!(p.text.len() <= MAX_BYTES);
        assert!(p.text.chars().all(|c| c == 'é'), "cut on a boundary");
        let next = b.page(3, 3);
        assert_eq!(next.text, "after\n");
    }

    #[test]
    fn text_that_isnt_utf8_keeps_to_the_byte_cap() {
        // Latin-1 'é' (0xE9) is one byte on disk and a 3-byte U+FFFD on the wire.
        let mut line = vec![0xE9u8; 999];
        line.push(b'\n');
        let b = TextBlob::new(line.repeat(300));
        assert_eq!(b.kind, Kind::Text);
        let mut a = 1;
        let mut seen = 0;
        while a <= b.total() {
            let p = b.page(a, a + MAX_LINES - 1);
            assert!(p.text.len() <= MAX_BYTES, "{} bytes", p.text.len());
            let (x, y) = p.window.unwrap();
            assert_eq!(x, a);
            if y < b.total() {
                assert_eq!(p.truncated, Some(Truncated::Bytes));
            }
            seen += y - x + 1;
            a = y + 1;
        }
        assert_eq!(seen, 300);
        // one line over the cap once converted
        let long = vec![0xE9u8; MAX_BYTES - 10];
        let p = TextBlob::new(long).page(1, 1);
        assert_eq!(p.truncated, Some(Truncated::Line));
        assert!(p.text.len() <= MAX_BYTES);
    }

    #[test]
    fn the_lru_keeps_to_its_entries_and_its_bytes() {
        let mut l: Lru<u32, u32> = Lru::new(3, 100);
        for i in 0..5 {
            l.put(i, i, 10);
        }
        assert_eq!(l.len(), 3);
        assert_eq!(l.get(&0), None);
        assert_eq!(l.get(&2), Some(2));
        l.put(9, 9, 85);
        assert!(l.cost() <= 100, "{}", l.cost());
        assert_eq!(l.get(&9), Some(9));
        l.put(10, 10, 101);
        assert_eq!(l.get(&10), None, "bigger than the cap is never kept");
    }
}
