//! Generation-aware two-tier prefetch cache.
//! - Decodes the current image and immediate next neighbour at full resolution so forward
//!   browsing (`→`) flips instantly with 100% zoom already ready.
//! - Secondary prefetch neighbours (`next+1`, `prev`) are decoded as compact viewport-sized
//!   Lanczos3 previews when the source is large (e.g., 4K/8K), cutting 4K folder peak RAM by
//!   ~60 MB while keeping instant visual switching and seamless background upgrade to full-res.
//! - The next image is kept at full resolution only when it fits the budget together with the
//!   current one; otherwise (e.g. 24 MP photos) it is prefetched as a preview too, instead of
//!   being decoded, thrown away and decoded again.
//! - Rapid `←` / `→` presses bump an `AtomicU64` generation so queued (stale) jobs are skipped.
//! - Decoded pixels are kept under a strict byte budget (LRU), pinned entries excepted.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::decode::{decode_file, decode_file_with_limit, DecodedImage};
use crate::formats::same_path;

/// Default byte budget for decoded images in RAM (128 MB: fits current 4K + next 4K full-res
/// + compact Lanczos3 previews for next+1 and prev with generous headroom).
pub const DEFAULT_BUDGET_BYTES: usize = 128 * 1024 * 1024;
const WORKERS: usize = 2;

/// Byte-budgeted LRU keyed by path. Small (a handful of entries) so a Vec is fastest.
pub struct LruBudget<V> {
    entries: Vec<LruEntry<V>>,
    budget: usize,
    used: usize,
    tick: u64,
}

struct LruEntry<V> {
    key: PathBuf,
    value: Arc<V>,
    bytes: usize,
    last_used: u64,
}

impl<V> LruBudget<V> {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: Vec::new(),
            budget,
            used: 0,
            tick: 0,
        }
    }

    pub fn used_bytes(&self) -> usize {
        self.used
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn peek(&self, key: &Path) -> Option<&Arc<V>> {
        self.entries
            .iter()
            .find(|e| same_path(&e.key, key))
            .map(|e| &e.value)
    }

    #[cfg(test)]
    pub fn contains(&self, key: &Path) -> bool {
        self.peek(key).is_some()
    }

    pub fn get(&mut self, key: &Path) -> Option<Arc<V>> {
        self.tick += 1;
        let tick = self.tick;
        self.entries
            .iter_mut()
            .find(|e| same_path(&e.key, key))
            .map(|e| {
                e.last_used = tick;
                Arc::clone(&e.value)
            })
    }

    fn bytes_of(&self, key: &Path) -> usize {
        self.entries
            .iter()
            .find(|e| same_path(&e.key, key))
            .map_or(0, |e| e.bytes)
    }

    pub fn remove(&mut self, key: &Path) {
        if let Some(i) = self.entries.iter().position(|e| same_path(&e.key, key)) {
            let e = self.entries.swap_remove(i);
            self.used -= e.bytes;
        }
    }

    /// Insert and evict least-recently-used, non-pinned entries until within budget.
    /// Returns the evicted keys.
    pub fn insert(&mut self, key: PathBuf, value: Arc<V>, bytes: usize, pinned: &[PathBuf]) -> Vec<PathBuf> {
        self.remove(&key);
        self.tick += 1;
        self.used += bytes;
        self.entries.push(LruEntry {
            key,
            value,
            bytes,
            last_used: self.tick,
        });
        self.trim(pinned)
    }

    /// Drop every entry that is not in `keep` (strict prefetch window).
    pub fn retain_only(&mut self, keep: &[PathBuf]) {
        let mut used = self.used;
        self.entries.retain(|e| {
            let k = keep.iter().any(|p| same_path(p, &e.key));
            if !k {
                used -= e.bytes;
            }
            k
        });
        self.used = used;
    }

    pub fn trim(&mut self, pinned: &[PathBuf]) -> Vec<PathBuf> {
        let mut evicted = Vec::new();
        while self.used > self.budget {
            let victim = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| !pinned.iter().any(|p| same_path(p, &e.key)))
                .min_by_key(|(_, e)| e.last_used)
                .map(|(i, _)| i);
            let Some(i) = victim else {
                // Only pinned entries remain: drop the lowest-priority pin (later in the list),
                // but never the first one (the image being shown).
                let lowest = pinned
                    .iter()
                    .skip(1)
                    .rev()
                    .find_map(|p| self.entries.iter().position(|e| same_path(&e.key, p)));
                match lowest {
                    Some(i) => {
                        let e = self.entries.swap_remove(i);
                        self.used -= e.bytes;
                        evicted.push(e.key);
                        continue;
                    }
                    None => break,
                }
            };
            let e = self.entries.swap_remove(i);
            self.used -= e.bytes;
            evicted.push(e.key);
        }
        evicted
    }
}

/// How much of an image a job has to produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tier {
    /// Viewport-sized preview.
    Preview,
    /// Full resolution up to the given number of bytes, a preview beyond that.
    FullIfWithin(usize),
    Full,
}

impl Tier {
    /// A higher rank covers the lower ones.
    fn rank(self) -> u8 {
        match self {
            Tier::Preview => 0,
            Tier::FullIfWithin(_) => 1,
            Tier::Full => 2,
        }
    }
}

struct Job {
    path: PathBuf,
    tier: Tier,
    preview_max: (u32, u32),
    generation: u64,
}

pub enum CacheEvent {
    Ready(PathBuf, Arc<DecodedImage>),
    Failed(PathBuf, String),
}

/// Size of an image once decoded at full resolution.
fn full_bytes(img: &DecodedImage) -> usize {
    if img.is_preview {
        img.width as usize * img.height as usize * 4
    } else {
        img.byte_size()
    }
}

enum WorkerMsg {
    Done(PathBuf, Tier, Result<DecodedImage, String>),
    Skipped(PathBuf, Tier),
}

pub struct ImageCache {
    lru: LruBudget<DecodedImage>,
    generation: Arc<AtomicU64>,
    job_tx: Sender<Job>,
    msg_rx: Receiver<WorkerMsg>,
    /// In-flight paths and the best tier requested for them.
    pending: HashMap<PathBuf, Tier>,
    /// Neighbours that did not fit at full size since the last navigation: previews only.
    preview_only: HashSet<PathBuf>,
    /// Neighbours not worth another try until the next navigation (unreadable, or too large
    /// even as they are, e.g. long animations).
    given_up: HashSet<PathBuf>,
    /// [current, next, next+1, prev] in priority order.
    wanted: Vec<PathBuf>,
    /// Viewport max preview bounds for secondary prefetch slots (`wanted[2..]`).
    preview_max: (u32, u32),
}

impl ImageCache {
    pub fn new(budget: usize, waker: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (job_tx, job_rx) = unbounded::<Job>();
        let (msg_tx, msg_rx) = unbounded::<WorkerMsg>();
        let generation = Arc::new(AtomicU64::new(0));
        for i in 0..WORKERS {
            let job_rx = job_rx.clone();
            let msg_tx = msg_tx.clone();
            let gen = Arc::clone(&generation);
            let waker = Arc::clone(&waker);
            let _ = std::thread::Builder::new()
                .name(format!("rv-decode-{i}"))
                .spawn(move || {
                    while let Ok(job) = job_rx.recv() {
                        if job.generation != gen.load(Ordering::Acquire) {
                            let _ = msg_tx.send(WorkerMsg::Skipped(job.path, job.tier));
                            waker();
                            continue;
                        }
                        let res = match job.tier {
                            Tier::Full => decode_file(&job.path),
                            Tier::FullIfWithin(b) => decode_file_with_limit(&job.path, job.preview_max, b),
                            Tier::Preview => decode_file_with_limit(&job.path, job.preview_max, 0),
                        };
                        let _ = msg_tx.send(WorkerMsg::Done(job.path, job.tier, res));
                        waker();
                    }
                });
        }
        Self {
            lru: LruBudget::new(budget),
            generation,
            job_tx,
            msg_rx,
            pending: HashMap::new(),
            preview_only: HashSet::new(),
            given_up: HashSet::new(),
            wanted: Vec::new(),
            preview_max: (1920, 1200),
        }
    }

    pub fn set_preview_bounds(&mut self, w: u32, h: u32) {
        self.preview_max = (w.clamp(640, 2560), h.clamp(480, 1600));
    }

    #[cfg(test)]
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn used_bytes(&self) -> usize {
        self.lru.used_bytes()
    }

    /// Hand over an image decoded elsewhere (e.g. the startup preload thread).
    pub fn insert_ready(&mut self, img: Arc<DecodedImage>) {
        let bytes = img.byte_size();
        let key = img.path.clone();
        self.lru.insert(key, img, bytes, &self.wanted);
    }

    pub fn get(&mut self, path: &Path) -> Option<Arc<DecodedImage>> {
        self.lru.get(path)
    }

    /// Navigate: `wanted[0]` is the image to show, `wanted[1]` is immediate next (full-res),
    /// and `wanted[2..]` are secondary prefetch neighbours (compact viewport previews for large images).
    pub fn navigate(&mut self, wanted: Vec<PathBuf>) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.wanted = wanted;
        self.preview_only.clear();
        self.given_up.clear();
        // Strict window: only the current image and its prefetch neighbours stay decoded.
        self.lru.retain_only(&self.wanted);
        self.lru.trim(&self.wanted);
        self.enqueue_missing();
    }

    /// Bytes the next image may use at full resolution: what is left of the budget after the
    /// current image and the previews of the other neighbours.
    fn next_allowance(&self) -> usize {
        let (pw, ph) = self.preview_max;
        let previews = self.wanted.len().saturating_sub(2) * (pw as usize * ph as usize * 4);
        let free = self.lru.budget.saturating_sub(previews);
        match self.wanted.first().and_then(|p| self.lru.peek(p)) {
            Some(cur) => free.saturating_sub(full_bytes(cur)),
            // Not decoded yet: assume the next image is about as large as the current one.
            None => free / 2,
        }
    }

    fn enqueue_missing(&mut self) {
        let gen = self.generation.load(Ordering::Acquire);
        let allowance = self.next_allowance();
        for (idx, p) in self.wanted.clone().into_iter().enumerate() {
            if self.given_up.contains(&p) {
                continue;
            }
            let tier = match idx {
                0 => Tier::Full,
                1 if !self.preview_only.contains(&p) => Tier::FullIfWithin(allowance),
                _ => Tier::Preview,
            };
            if let Some(existing) = self.lru.peek(&p) {
                let enough = !existing.is_preview
                    || match tier {
                        Tier::Full => false,
                        Tier::FullIfWithin(b) => full_bytes(existing) > b,
                        Tier::Preview => true,
                    };
                if enough {
                    continue;
                }
            }
            if self.pending.get(&p).is_some_and(|inflight| inflight.rank() >= tier.rank()) {
                continue;
            }
            self.pending.insert(p.clone(), tier);
            let _ = self.job_tx.send(Job {
                path: p,
                tier,
                preview_max: self.preview_max,
                generation: gen,
            });
        }
    }

    /// Before storing `incoming` bytes for `path`: give up full-resolution neighbours (they are
    /// requested again as previews) rather than losing neighbours altogether.
    /// Returns whether `path` itself should be stored.
    fn make_room(&mut self, path: &Path, incoming: usize, incoming_is_preview: bool) -> bool {
        let old = self.lru.bytes_of(path);
        let fits = |lru: &LruBudget<DecodedImage>| lru.used_bytes() - old + incoming <= lru.budget;
        for p in self.wanted.clone().into_iter().skip(1).rev() {
            if fits(&self.lru) {
                return true;
            }
            if same_path(&p, path) {
                // First time: ask for a preview instead.
                if !incoming_is_preview && self.preview_only.insert(p) {
                    return false;
                }
            } else if self.lru.peek(&p).is_some_and(|e| !e.is_preview) {
                self.lru.remove(&p);
                self.preview_only.insert(p);
            }
        }
        // The current image is always kept, whatever its size.
        if fits(&self.lru) || self.wanted.first().is_some_and(|c| same_path(c, path)) {
            return true;
        }
        self.given_up.insert(path.to_path_buf());
        false
    }

    /// Forget a path (deleted / changed on disk).
    pub fn invalidate(&mut self, path: &Path) {
        self.lru.remove(path);
    }

    /// Drain worker results. Returns events for paths that are still wanted.
    pub fn poll(&mut self) -> Vec<CacheEvent> {
        let mut events = Vec::new();
        let mut requeue = false;
        while let Ok(msg) = self.msg_rx.try_recv() {
            let (p, tier, res) = match msg {
                WorkerMsg::Skipped(p, tier) => (p, tier, None),
                WorkerMsg::Done(p, tier, res) => (p, tier, Some(res)),
            };
            // A better job for the same path may have been queued since.
            if self.pending.get(&p) == Some(&tier) {
                self.pending.remove(&p);
            }
            if !self.wanted.iter().any(|w| same_path(w, &p)) {
                continue;
            }
            match res {
                None => requeue = true,
                Some(Ok(img)) => {
                    // Never downgrade an already full-res entry with a stale preview.
                    if img.is_preview && self.lru.peek(&p).is_some_and(|ex| !ex.is_preview) {
                        continue;
                    }
                    let bytes = img.byte_size();
                    if self.make_room(&p, bytes, img.is_preview) {
                        let img = Arc::new(img);
                        let evicted = self.lru.insert(p.clone(), Arc::clone(&img), bytes, &self.wanted);
                        self.given_up.extend(evicted);
                        events.push(CacheEvent::Ready(p, img));
                    }
                    // Demoted neighbours, or a preview of what is now the current image.
                    requeue = true;
                }
                Some(Err(e)) => {
                    if self.lru.peek(&p).is_none() {
                        self.given_up.insert(p.clone());
                        events.push(CacheEvent::Failed(p, e));
                    }
                }
            }
        }
        if requeue {
            self.enqueue_missing();
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn lru_respects_budget_and_pins() {
        let mut lru: LruBudget<u32> = LruBudget::new(100);
        assert!(lru.insert(p("a"), Arc::new(1), 40, &[]).is_empty());
        assert!(lru.insert(p("b"), Arc::new(2), 40, &[]).is_empty());
        assert!(lru.get(&p("a")).is_some());
        let ev = lru.insert(p("c"), Arc::new(3), 40, &[p("c")]);
        assert_eq!(ev, vec![p("b")]);
        assert_eq!(lru.used_bytes(), 80);
        assert!(lru.contains(&p("a")) && lru.contains(&p("c")));

        let ev = lru.insert(p("huge"), Arc::new(9), 500, &[p("huge")]);
        assert!(ev.contains(&p("a")) && ev.contains(&p("c")));
        assert!(lru.contains(&p("huge")));
        assert_eq!(lru.len(), 1);
        assert_eq!(lru.used_bytes(), 500);

        let mut lru2: LruBudget<u32> = LruBudget::new(100);
        let pins = vec![p("cur"), p("next"), p("prev")];
        lru2.insert(p("cur"), Arc::new(0), 60, &pins);
        lru2.insert(p("next"), Arc::new(0), 30, &pins);
        let ev = lru2.insert(p("prev"), Arc::new(0), 30, &pins);
        assert_eq!(ev, vec![p("prev")]);
        assert!(lru2.contains(&p("cur")) && lru2.contains(&p("next")));
        assert!(lru2.used_bytes() <= 100);
    }

    #[test]
    fn retain_only_keeps_the_window_and_fixes_accounting() {
        let mut lru: LruBudget<u32> = LruBudget::new(1000);
        for (k, b) in [("a", 10), ("b", 20), ("c", 30)] {
            lru.insert(p(k), Arc::new(0), b, &[]);
        }
        lru.retain_only(&[p("c"), p("a")]);
        assert!(lru.contains(&p("a")) && lru.contains(&p("c")) && !lru.contains(&p("b")));
        assert_eq!(lru.used_bytes(), 40);
    }

    #[test]
    fn cache_decodes_and_skips_stale_generations() {
        let dir = std::env::temp_dir().join(format!("rv_cache_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut paths = Vec::new();
        for i in 0..4 {
            let path = dir.join(format!("img_{i}.png"));
            image::RgbaImage::from_pixel(8, 8, image::Rgba([i as u8, 0, 0, 255]))
                .save(&path)
                .unwrap();
            paths.push(path);
        }
        let mut cache = ImageCache::new(1024 * 1024, Arc::new(|| {}));
        cache.navigate(vec![paths[0].clone()]);
        cache.navigate(vec![paths[1].clone()]);
        cache.navigate(vec![paths[3].clone(), paths[2].clone()]);
        assert_eq!(cache.generation(), 3);

        let start = std::time::Instant::now();
        let mut ready = Vec::new();
        while start.elapsed() < std::time::Duration::from_secs(5) {
            for ev in cache.poll() {
                if let CacheEvent::Ready(p, img) = ev {
                    assert_eq!(img.width, 8);
                    ready.push(p);
                }
            }
            if ready.len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(ready.contains(&paths[3]) && ready.contains(&paths[2]));
        assert!(!ready.contains(&paths[0]) && !ready.contains(&paths[1]));
        assert!(cache.get(&paths[3]).is_some());
        assert!(cache.get(&paths[0]).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Poll until `done` or 8 s; returns how often each file was delivered.
    fn settle(cache: &mut ImageCache, done: impl Fn(&ImageCache) -> bool) -> HashMap<PathBuf, usize> {
        let mut ready = HashMap::new();
        let start = std::time::Instant::now();
        while start.elapsed().as_secs() < 8 {
            for ev in cache.poll() {
                if let CacheEvent::Ready(p, _) = ev {
                    *ready.entry(p).or_insert(0) += 1;
                }
            }
            if done(cache) && cache.pending.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        ready
    }

    #[test]
    fn neighbours_that_do_not_fit_become_previews_instead_of_being_dropped() {
        let dir = std::env::temp_dir().join(format!("rv_fit_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<PathBuf> = (0..5u8)
            .map(|i| {
                let path = dir.join(format!("p{i}.png"));
                image::RgbaImage::from_pixel(2400, 1600, image::Rgba([i * 40, 80, 160, 255]))
                    .save(&path)
                    .unwrap();
                path
            })
            .collect();
        // One full image is 14.6 MB; two do not fit into 24 MB (like 24 MP photos in 128 MB).
        let mut cache = ImageCache::new(24 * 1024 * 1024, Arc::new(|| {}));
        cache.set_preview_bounds(640, 480);
        let window = |i: usize| vec![paths[i].clone(), paths[i + 1].clone(), paths[i + 2].clone(), paths[i - 1].clone()];
        for i in [1usize, 2] {
            cache.navigate(window(i));
            // The next image is on screen immediately from the second step on.
            if i == 2 {
                assert!(cache.get(&paths[2]).is_some());
            }
            let ready = settle(&mut cache, |c| {
                c.lru.peek(&paths[i]).is_some_and(|e| !e.is_preview)
                    && [i - 1, i + 1, i + 2].iter().all(|&k| c.lru.peek(&paths[k]).is_some())
            });
            assert!(!cache.get(&paths[i]).unwrap().is_preview);
            for k in [i - 1, i + 1, i + 2] {
                assert!(cache.get(&paths[k]).expect("neighbour kept").is_preview);
            }
            assert!(cache.used_bytes() <= 24 * 1024 * 1024);
            assert!(ready.values().all(|&n| n <= 2), "decoded too often: {ready:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn secondary_prefetch_downscales_large_images_and_upgrades_on_navigate() {
        let dir = std::env::temp_dir().join(format!("rv_tier_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut paths = Vec::new();
        for i in 0..3 {
            let path = dir.join(format!("big_{i}.png"));
            image::RgbaImage::from_pixel(1600, 1200, image::Rgba([i as u8 * 40, 80, 160, 255]))
                .save(&path)
                .unwrap();
            paths.push(path);
        }
        let mut cache = ImageCache::new(DEFAULT_BUDGET_BYTES, Arc::new(|| {}));
        cache.set_preview_bounds(640, 480);
        // slot 0 & 1 = full, slot 2 = preview
        cache.navigate(vec![paths[0].clone(), paths[1].clone(), paths[2].clone()]);

        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_secs(8) {
            let _ = cache.poll();
            if cache.lru.peek(&paths[2]).is_some()
                && cache.lru.peek(&paths[0]).is_some()
                && cache.lru.peek(&paths[1]).is_some()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let p0 = cache.get(&paths[0]).expect("slot 0 decoded");
        let p2 = cache.get(&paths[2]).expect("slot 2 preview decoded");
        assert!(!p0.is_preview);
        assert!(p2.is_preview);
        assert_eq!((p2.width, p2.height), (1600, 1200));
        assert!(p2.raster_w <= 640 && p2.raster_h <= 480);
        assert!(p2.byte_size() < p0.byte_size() / 4);

        // Navigating to slot 2 returns the preview instantly and upgrades it to full-res!
        cache.navigate(vec![paths[2].clone()]);
        assert!(cache.get(&paths[2]).unwrap().is_preview);
        let start2 = std::time::Instant::now();
        while start2.elapsed() < std::time::Duration::from_secs(8) {
            let _ = cache.poll();
            if cache.lru.peek(&paths[2]).is_some_and(|i| !i.is_preview) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let upgraded = cache.get(&paths[2]).unwrap();
        assert!(!upgraded.is_preview);
        assert_eq!((upgraded.raster_w, upgraded.raster_h), (1600, 1200));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
