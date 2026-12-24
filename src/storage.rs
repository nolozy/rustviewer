//! Settings and per-image memos (`workspace.json`).
//!
//! The file is shared by every RustViewer window, so a window never writes its whole copy back.
//! It writes only what changed since it last read the file ([`Delta`]), applied on top of the
//! current contents under a cross-process lock. A damaged file is kept under another name and
//! whatever is still readable is restored.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const CURRENT_CONFIG_VERSION: u32 = 1;
const NOTES: &str = "notes_by_path";
const RECENTS: &str = "recent_files";
const MAX_RECENTS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppLanguage {
    Ja,
    En,
}

/// What the mouse wheel does over the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WheelMode {
    #[default]
    Zoom,
    Navigate,
}

/// Magnification filter used when zoomed in past 100%.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Interpolation {
    #[default]
    Smooth,
    Nearest,
}

fn default_language() -> AppLanguage {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        // Primary language ID 0x11 = LANG_JAPANESE
        if (lang_id & 0x03FF) == 0x11 {
            return AppLanguage::Ja;
        }
    }
    AppLanguage::En
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceData {
    #[serde(default)]
    pub config_version: u32,
    #[serde(default = "default_true")]
    pub single_instance: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default = "default_language")]
    pub language: AppLanguage,
    #[serde(default)]
    pub wheel_mode: WheelMode,
    #[serde(default)]
    pub interpolation: Interpolation,
    #[serde(default)]
    pub checkerboard: bool,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    #[serde(default)]
    pub recent_files: Vec<String>,
    /// Memo / prompt text per image path.
    #[serde(default)]
    pub notes_by_path: HashMap<String, String>,

    /// Contents of the file as this window last knew them (to work out what changed here).
    #[serde(skip)]
    base_notes: HashMap<String, String>,
    #[serde(skip)]
    base_fields: Map<String, Value>,
    #[serde(skip)]
    store: Option<Arc<Store>>,
    /// Set when a damaged settings file was found at startup: where the original was kept.
    #[serde(skip)]
    pub recovered_from: Option<PathBuf>,
}

fn default_true() -> bool {
    true
}

fn default_sidebar_width() -> f32 {
    340.0
}

impl Default for WorkspaceData {
    fn default() -> Self {
        Self {
            config_version: CURRENT_CONFIG_VERSION,
            single_instance: true,
            auto_check_updates: true,
            language: default_language(),
            wheel_mode: WheelMode::Zoom,
            interpolation: Interpolation::Smooth,
            checkerboard: false,
            sidebar_width: 340.0,
            recent_files: Vec::new(),
            notes_by_path: HashMap::new(),
            base_notes: HashMap::new(),
            base_fields: Map::new(),
            store: None,
            recovered_from: None,
        }
    }
}

/// What this window changed: whole settings by name, memos by image path (`None` = removed).
#[derive(Default)]
struct Delta {
    fields: Map<String, Value>,
    notes: HashMap<String, Option<String>>,
}

impl Delta {
    fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.notes.is_empty()
    }

    /// Add `newer` on top of `self`.
    fn merge(&mut self, newer: Delta) {
        self.fields.extend(newer.fields);
        self.notes.extend(newer.notes);
    }

    fn apply_to(&self, doc: &mut Map<String, Value>) {
        for (k, v) in &self.fields {
            let mut v = v.clone();
            // Images opened in other windows stay in the recent list (unless it was cleared here).
            if let (RECENTS, Some(mine), Some(theirs)) =
                (k.as_str(), v.as_array_mut(), doc.get(RECENTS).and_then(Value::as_array))
            {
                if !mine.is_empty() {
                    for t in theirs.iter().filter_map(Value::as_str) {
                        let known = mine
                            .iter()
                            .filter_map(Value::as_str)
                            .any(|m| m.eq_ignore_ascii_case(t));
                        if !known {
                            mine.push(t.into());
                        }
                    }
                    mine.truncate(MAX_RECENTS);
                }
            }
            doc.insert(k.clone(), v);
        }
        doc.insert("config_version".into(), CURRENT_CONFIG_VERSION.into());
        let notes = doc.entry(NOTES).or_insert_with(|| Value::Object(Map::new()));
        if !notes.is_object() {
            *notes = Value::Object(Map::new());
        }
        if let Some(notes) = notes.as_object_mut() {
            for (k, v) in &self.notes {
                notes.retain(|other, _| !same_key(other, k));
                if let Some(text) = v {
                    notes.insert(k.clone(), text.clone().into());
                }
            }
        }
    }
}

fn same_key(a: &str, b: &str) -> bool {
    if cfg!(target_os = "windows") {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Blank memos count as "no memo".
fn non_blank(text: Option<&String>) -> Option<&String> {
    text.filter(|t| !t.trim().is_empty())
}

enum Doc {
    Missing,
    /// Exists but could not be read (e.g. locked by a backup tool): never overwrite it.
    Unreadable,
    Good(Map<String, Value>),
    /// Damaged JSON, with whatever could be salvaged from it.
    Damaged(Map<String, Value>),
}

fn read_doc(path: &Path) -> Doc {
    let mut tries = 0;
    let bytes = loop {
        match fs::read(path) {
            Ok(b) => break b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Doc::Missing,
            Err(_) if tries < 4 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => return Doc::Unreadable,
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    // Tolerate a UTF-8 BOM (e.g. the file was re-saved from Notepad).
    let text = text.trim_start_matches('\u{feff}');
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Doc::Good(m),
        Ok(_) => Doc::Damaged(Map::new()),
        Err(e) => Doc::Damaged(salvage_json(text, e.line(), e.column())),
    }
}

/// Recover the readable beginning of a damaged JSON object: cut at the last complete value
/// before the damage and close the brackets that are still open.
fn salvage_json(text: &str, err_line: usize, err_col: usize) -> Map<String, Value> {
    let line_start: usize = text
        .split_inclusive('\n')
        .take(err_line.saturating_sub(1))
        .map(str::len)
        .sum();
    let limit = (line_start + err_col).min(text.len());
    let mut open: Vec<u8> = Vec::new();
    let (mut in_string, mut escaped) = (false, false);
    let mut cuts: Vec<(usize, Vec<u8>)> = Vec::new();
    for (i, &b) in text.as_bytes()[..limit].iter().enumerate() {
        if in_string {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => open.push(b'}'),
            b'[' => open.push(b']'),
            b'}' | b']' => {
                open.pop();
                cuts.push((i + 1, open.clone()));
            }
            b',' => cuts.push((i, open.clone())),
            _ => {}
        }
        // Only the most recent cut points matter.
        if cuts.len() > 64 {
            cuts.drain(..32);
        }
    }
    for (end, open) in cuts.into_iter().rev() {
        let mut candidate = text[..end].to_string();
        candidate.extend(open.iter().rev().map(|&b| b as char));
        if let Ok(Value::Object(m)) = serde_json::from_str(&candidate) {
            return m;
        }
    }
    Map::new()
}

/// Keep a damaged settings file under a new name. Returns where it went.
fn keep_damaged_copy(path: &Path) -> Option<PathBuf> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let copy = path.with_file_name(format!("workspace.broken-{secs}.json"));
    fs::copy(path, &copy).ok().map(|_| copy)
}

fn write_doc(path: &Path, doc: &Map<String, Value>) -> bool {
    let Ok(text) = serde_json::to_string_pretty(doc) else {
        return false;
    };
    let tmp = path.with_extension("json.tmp");
    let written = fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        // On disk before the rename, so a power cut cannot leave an empty file behind.
        f.sync_all()
    });
    written.is_ok() && fs::rename(&tmp, path).is_ok()
}

/// The settings file plus the changes of this window that are not on disk yet.
#[derive(Debug)]
struct Store {
    path: PathBuf,
    pending: Mutex<Delta>,
    /// Held while this process touches the file.
    io: Mutex<()>,
}

impl std::fmt::Debug for Delta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Delta({} settings, {} memos)", self.fields.len(), self.notes.len())
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Store {
    /// Lock shared by all RustViewer windows; released when dropped (or if a window crashes).
    fn lock_across_windows(&self) -> Option<fs::File> {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let f = fs::File::create(self.path.with_extension("lock")).ok()?;
        f.lock().ok()?;
        Some(f)
    }

    /// Write everything pending on top of the current file contents.
    fn flush(&self) -> bool {
        let _io = lock(&self.io);
        let delta = std::mem::take(&mut *lock(&self.pending));
        if delta.is_empty() {
            return true;
        }
        let _guard = self.lock_across_windows();
        let doc = match read_doc(&self.path) {
            Doc::Missing => Some(Map::new()),
            Doc::Good(m) => Some(m),
            Doc::Damaged(m) => keep_damaged_copy(&self.path).map(|_| m),
            Doc::Unreadable => None,
        };
        let ok = doc.is_some_and(|mut doc| {
            delta.apply_to(&mut doc);
            write_doc(&self.path, &doc)
        });
        if !ok {
            // Keep the changes for the next attempt; anything queued meanwhile is newer.
            let mut pending = lock(&self.pending);
            let newer = std::mem::replace(&mut *pending, delta);
            pending.merge(newer);
        }
        ok
    }
}

impl WorkspaceData {
    pub fn storage_path() -> Option<PathBuf> {
        let proj = directories::ProjectDirs::from("dev", "rustviewer", "RustViewer")?;
        Some(proj.data_local_dir().join("workspace.json"))
    }

    pub fn load() -> Self {
        match Self::storage_path() {
            Some(path) => Self::load_from(path),
            None => Self::default(),
        }
    }

    fn load_from(path: PathBuf) -> Self {
        let store = Arc::new(Store {
            path,
            pending: Mutex::default(),
            io: Mutex::default(),
        });
        let mut recovered_from = None;
        let doc = match read_doc(&store.path) {
            Doc::Good(m) => Some(m),
            Doc::Missing | Doc::Unreadable => None,
            Doc::Damaged(_) => {
                let _guard = store.lock_across_windows();
                // Look again under the lock: another window may have repaired it already.
                match read_doc(&store.path) {
                    Doc::Damaged(m) => {
                        recovered_from = keep_damaged_copy(&store.path);
                        if recovered_from.is_some() {
                            write_doc(&store.path, &m);
                        }
                        Some(m)
                    }
                    Doc::Good(m) => Some(m),
                    Doc::Missing | Doc::Unreadable => None,
                }
            }
        };
        let had_file = doc.is_some();
        let mut data = Self::from_doc(doc.unwrap_or_default());
        data.config_version = CURRENT_CONFIG_VERSION;
        // Drop empty notes left over from earlier sessions.
        data.notes_by_path.retain(|_, v| !v.trim().is_empty());
        data.base_notes = data.notes_by_path.clone();
        if had_file {
            data.base_fields = data.fields();
        }
        data.store = Some(store);
        data.recovered_from = recovered_from;
        data
    }

    /// Read each setting on its own, so one unknown value (e.g. written by a newer version)
    /// falls back to its default without taking the memos down with it.
    fn from_doc(mut doc: Map<String, Value>) -> Self {
        let notes = doc.remove(NOTES);
        doc.retain(|k, v| {
            let one = Map::from_iter([(k.clone(), v.clone())]);
            serde_json::from_value::<Self>(Value::Object(one)).is_ok()
        });
        let mut data: Self = serde_json::from_value(Value::Object(doc)).unwrap_or_default();
        data.notes_by_path = notes_of(notes.as_ref());
        data
    }

    /// Every setting except the memos.
    fn fields(&self) -> Map<String, Value> {
        let bare = Self {
            recent_files: self.recent_files.clone(),
            notes_by_path: HashMap::new(),
            base_notes: HashMap::new(),
            base_fields: Map::new(),
            store: None,
            recovered_from: None,
            ..*self
        };
        match serde_json::to_value(bare) {
            Ok(Value::Object(mut m)) => {
                m.remove(NOTES);
                m
            }
            _ => Map::new(),
        }
    }

    /// Hand the changes made since the last call over to the store.
    fn queue_changes(&mut self) -> Option<Arc<Store>> {
        let store = self.store.clone()?;
        let mut delta = Delta::default();
        let fields = self.fields();
        for (k, v) in &fields {
            if self.base_fields.get(k) != Some(v) {
                delta.fields.insert(k.clone(), v.clone());
            }
        }
        self.base_fields = fields;
        for key in self.notes_by_path.keys().chain(self.base_notes.keys()) {
            let mine = non_blank(self.notes_by_path.get(key));
            if mine != non_blank(self.base_notes.get(key)) {
                delta.notes.insert(key.clone(), mine.cloned());
            }
        }
        for (k, v) in &delta.notes {
            match v {
                Some(text) => self.base_notes.insert(k.clone(), text.clone()),
                None => self.base_notes.remove(k),
            };
        }
        lock(&store.pending).merge(delta);
        Some(store)
    }

    pub fn save_async(&mut self) {
        if let Some(store) = self.queue_changes() {
            std::thread::spawn(move || store.flush());
        }
    }

    /// Save now. Also waits for (and completes) any save still running in the background.
    pub fn save_sync(&mut self) {
        if let Some(store) = self.queue_changes() {
            store.flush();
        }
    }

    /// Pick up memos written by other windows. Memos edited here and not saved yet are kept.
    pub fn refresh_notes(&mut self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let _io = lock(&store.io);
        let Doc::Good(mut doc) = read_doc(&store.path) else {
            return;
        };
        // Changes on their way to disk count as already written.
        let queued = Delta {
            fields: Map::new(),
            notes: lock(&store.pending).notes.clone(),
        };
        queued.apply_to(&mut doc);
        let mut disk = notes_of(doc.get(NOTES));
        disk.retain(|_, v| !v.trim().is_empty());
        let edited_here = |key: &str| {
            non_blank(self.notes_by_path.get(key)) != non_blank(self.base_notes.get(key))
        };
        let mut notes = disk.clone();
        for (k, v) in &self.notes_by_path {
            if edited_here(k) {
                notes.insert(k.clone(), v.clone());
            }
        }
        self.notes_by_path = notes;
        self.base_notes = disk;
    }

    pub fn record_recent(&mut self, path: &Path) {
        let key = path.to_string_lossy().to_string();
        self.recent_files.retain(|p| !p.eq_ignore_ascii_case(&key));
        self.recent_files.insert(0, key);
        self.recent_files.truncate(MAX_RECENTS);
    }

    fn key_for(path: Option<&Path>) -> String {
        path.map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "__scratchpad__".to_string())
    }

    /// Find the stored key for `path`, ignoring ASCII case on Windows.
    fn existing_key(&self, path: Option<&Path>) -> Option<String> {
        let key = Self::key_for(path);
        if self.notes_by_path.contains_key(&key) {
            return Some(key);
        }
        #[cfg(target_os = "windows")]
        if path.is_some() {
            return self
                .notes_by_path
                .keys()
                .find(|k| k.eq_ignore_ascii_case(&key))
                .cloned();
        }
        None
    }

    pub fn note_mut(&mut self, path: Option<&Path>) -> &mut String {
        let key = self
            .existing_key(path)
            .unwrap_or_else(|| Self::key_for(path));
        self.notes_by_path.entry(key).or_default()
    }

    pub fn note(&self, path: Option<&Path>) -> Option<&str> {
        let key = self.existing_key(path)?;
        self.notes_by_path.get(&key).map(|s| s.as_str())
    }

    /// Non-empty memo saved for a specific image path (case-insensitive on Windows).
    pub fn non_empty_note_for(&self, path: &Path) -> Option<&str> {
        self.note(Some(path)).filter(|t| !t.trim().is_empty())
    }
}

fn notes_of(v: Option<&Value>) -> HashMap<String, String> {
    v.and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("rv_ws_{name}_{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn file(&self) -> PathBuf {
            self.0.join("workspace.json")
        }
        fn broken_copies(&self) -> usize {
            fs::read_dir(&self.0)
                .unwrap()
                .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("broken"))
                .count()
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn a() -> &'static Path {
        Path::new(r"D:\img\a.png")
    }
    fn b() -> &'static Path {
        Path::new(r"D:\img\b.png")
    }

    #[test]
    fn damaged_file_is_kept_and_readable_memos_are_restored() {
        let dir = TempDir::new("damaged");
        let mut ws = WorkspaceData::load_from(dir.file());
        ws.interpolation = Interpolation::Nearest;
        *ws.note_mut(Some(a())) = "大事なメモ, \"quoted\" [1,2]".into();
        *ws.note_mut(Some(b())) = "二つ目".into();
        ws.save_sync();
        let good = fs::read_to_string(dir.file()).unwrap();

        // Cut the file at every possible position: never panics, never loses the original.
        for cut in (1..good.len()).filter(|&i| good.is_char_boundary(i)) {
            let _ = salvage_json(&good[..cut], usize::MAX, 0);
        }
        fs::write(dir.file(), &good[..good.trim_end().len() - 3]).unwrap();
        let mut ws = WorkspaceData::load_from(dir.file());
        assert!(ws.recovered_from.as_ref().is_some_and(|p| p.is_file()));
        assert_eq!(ws.interpolation, Interpolation::Nearest);
        assert_eq!(ws.non_empty_note_for(a()), Some("大事なメモ, \"quoted\" [1,2]"));
        assert_eq!(ws.non_empty_note_for(b()), Some("二つ目"));
        ws.record_recent(a());
        ws.save_sync();
        assert_eq!(dir.broken_copies(), 1);

        // The repaired file loads normally from now on.
        assert!(WorkspaceData::load_from(dir.file()).recovered_from.is_none());

        // Completely unreadable contents: nothing to restore, but the original is still kept.
        fs::write(dir.file(), [0u8; 300]).unwrap();
        let ws = WorkspaceData::load_from(dir.file());
        let kept = fs::read(ws.recovered_from.unwrap()).unwrap();
        assert_eq!(kept.len(), 300);
    }

    #[test]
    fn unknown_setting_from_a_newer_version_does_not_touch_the_rest() {
        let dir = TempDir::new("newer");
        fs::write(
            dir.file(),
            r#"{"wheel_mode":"orbit","interpolation":"nearest","future":{"x":1},"notes_by_path":{"D:\\img\\a.png":"memo","bad":5}}"#,
        )
        .unwrap();
        let mut ws = WorkspaceData::load_from(dir.file());
        assert_eq!(ws.wheel_mode, WheelMode::Zoom);
        assert_eq!(ws.interpolation, Interpolation::Nearest);
        assert_eq!(ws.non_empty_note_for(a()), Some("memo"));
        assert!(ws.recovered_from.is_none());
        ws.checkerboard = true;
        ws.save_sync();
        let v: Value = serde_json::from_str(&fs::read_to_string(dir.file()).unwrap()).unwrap();
        assert_eq!(v["wheel_mode"], "orbit"); // not ours to change
        assert_eq!(v["future"]["x"], 1);
        assert_eq!(v["checkerboard"], true);
    }

    #[test]
    fn two_windows_keep_each_others_memos_and_settings() {
        let dir = TempDir::new("two");
        let mut w1 = WorkspaceData::load_from(dir.file());
        w1.save_sync();
        let mut w2 = WorkspaceData::load_from(dir.file());
        *w1.note_mut(Some(a())) = "窓1".into();
        w1.wheel_mode = WheelMode::Navigate;
        w1.record_recent(a());
        w1.save_sync();
        *w2.note_mut(Some(b())) = "窓2".into();
        w2.record_recent(b());
        w2.save_sync();

        let ws = WorkspaceData::load_from(dir.file());
        assert_eq!(ws.non_empty_note_for(a()), Some("窓1"));
        assert_eq!(ws.non_empty_note_for(b()), Some("窓2"));
        assert_eq!(ws.wheel_mode, WheelMode::Navigate);
        assert_eq!(ws.recent_files.len(), 2);

        // Focusing a window shows the other one's memo, without losing unsaved typing.
        w1.note_mut(Some(a())).push_str(" 続き");
        w1.refresh_notes();
        assert_eq!(w1.non_empty_note_for(b()), Some("窓2"));
        assert_eq!(w1.non_empty_note_for(a()), Some("窓1 続き"));
        w1.save_sync();

        // Deleting a memo in one window is not undone by the other.
        w2.refresh_notes();
        w2.note_mut(Some(a())).clear();
        w2.save_sync();
        w1.checkerboard = true;
        w1.save_sync();
        assert_eq!(WorkspaceData::load_from(dir.file()).non_empty_note_for(a()), None);
    }

    #[test]
    fn background_saves_from_many_windows_all_arrive() {
        let dir = TempDir::new("many");
        let file = dir.file();
        std::thread::scope(|s| {
            for w in 0..4 {
                let file = file.clone();
                s.spawn(move || {
                    let mut ws = WorkspaceData::load_from(file);
                    for i in 0..10 {
                        *ws.note_mut(Some(Path::new(&format!("w{w}_{i}.png")))) = format!("{w}/{i}");
                        ws.save_async();
                    }
                    ws.save_sync();
                });
            }
        });
        assert_eq!(WorkspaceData::load_from(dir.file()).notes_by_path.len(), 40);
        assert_eq!(dir.broken_copies(), 0);
    }

    #[test]
    fn note_lookup_is_case_insensitive_and_skips_blank() {
        let mut ws = WorkspaceData::default();
        let a = PathBuf::from(r"D:\Images\img_a.png");
        let b = PathBuf::from(r"D:\Images\img_b.png");
        *ws.note_mut(Some(&a)) = "夕焼け, 4k, masterpiece".to_string();
        *ws.note_mut(Some(&b)) = "   \n ".to_string();

        assert_eq!(ws.non_empty_note_for(&a), Some("夕焼け, 4k, masterpiece"));
        assert_eq!(ws.non_empty_note_for(&b), None);

        #[cfg(target_os = "windows")]
        {
            let a_lower = PathBuf::from(r"d:\images\IMG_A.png");
            assert_eq!(ws.non_empty_note_for(&a_lower), Some("夕焼け, 4k, masterpiece"));
            // Editing via a differently-cased path updates the same entry.
            ws.note_mut(Some(&a_lower)).push_str(" ++");
            assert_eq!(ws.notes_by_path.len(), 2);
            assert_eq!(ws.non_empty_note_for(&a), Some("夕焼け, 4k, masterpiece ++"));
        }
    }

    #[test]
    fn legacy_json_gets_sane_defaults() {
        let ws: WorkspaceData = serde_json::from_str(r#"{"single_instance":false}"#).unwrap();
        assert!(!ws.single_instance);
        assert!(ws.auto_check_updates);
        assert_eq!(ws.wheel_mode, WheelMode::Zoom);
        assert_eq!(ws.interpolation, Interpolation::Smooth);

        let ws2: WorkspaceData = serde_json::from_str(
            r#"{"auto_check_updates":false,"language":"en","wheel_mode":"navigate","interpolation":"nearest"}"#,
        )
        .unwrap();
        assert!(!ws2.auto_check_updates);
        assert_eq!(ws2.language, AppLanguage::En);
        assert_eq!(ws2.wheel_mode, WheelMode::Navigate);
        assert_eq!(ws2.interpolation, Interpolation::Nearest);
    }
}
