//! The store itself: where documents live on disk, the `ATELIER_HOME` policy,
//! and the per-document journal (`doc.recipe`) that makes every document a
//! replayable recipe.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use atelier_core::document::{AnalysisDocument, DocMeta, Document};

use super::journal::ParsedJournal;
use super::{
    DocumentId, JOURNAL_FILE, JournalEntry, MAX_CANVAS, MAX_JOURNAL_BYTES, MAX_JOURNAL_ENTRIES,
    REVISION_FILE, Studio, ToolName, parse_journal, validate_journal,
};

/// Twenty decimal digits for `u64::MAX`, plus one trailing newline.
const MAX_REVISION_BYTES: u64 = 21;

pub(crate) use atelier_core::document::set_nofollow;

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| {
            if cfg!(windows) {
                std::env::var_os("USERPROFILE")
            } else {
                None
            }
        })
        .map(PathBuf::from)
}

pub(crate) fn read_bounded_utf8(
    path: &std::path::Path,
    label: &str,
    max_bytes: u64,
) -> Result<String, String> {
    let path_metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !path_metadata.file_type().is_file() {
        return Err(format!(
            "{label} must be a regular file (symlinks are refused)"
        ));
    }
    let mut options = fs::File::options();
    options.read(true);
    set_nofollow(&mut options);
    let file = options.open(path).map_err(|error| error.to_string())?;
    let file_metadata = file.metadata().map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if path_metadata.dev() != file_metadata.dev() || path_metadata.ino() != file_metadata.ino()
        {
            return Err(format!("{label} changed while it was being opened"));
        }
    }
    let length = file_metadata.len();
    if length > max_bytes {
        return Err(format!(
            "{label} is {length} bytes, over the {max_bytes}-byte verification limit"
        ));
    }
    let capacity = usize::try_from(length.min(max_bytes)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!(
            "{label} grew beyond the {max_bytes}-byte verification limit while it was read"
        ));
    }
    String::from_utf8(bytes).map_err(|error| format!("{label} is not UTF-8: {error}"))
}

pub(crate) fn read_revision(path: &Path) -> Result<u64, String> {
    let source = read_bounded_utf8(path, REVISION_FILE, MAX_REVISION_BYTES)?;
    let digits = source.strip_suffix('\n').unwrap_or(&source);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "revision '{}' must contain one unsigned decimal integer",
            path.display()
        ));
    }
    digits.parse::<u64>().map_err(|error| {
        format!(
            "revision '{}' is outside the u64 range: {error}",
            path.display()
        )
    })
}

pub(crate) fn parse_journal_file(
    id: &str,
    path: &std::path::Path,
) -> Result<ParsedJournal, String> {
    let body = read_bounded_utf8(path, JOURNAL_FILE, MAX_JOURNAL_BYTES)?;
    let journal = parse_journal(&body)?;
    let entries = &journal.entries;
    if let Some(recorded_id) = entries
        .first()
        .and_then(|entry| entry.args.get("doc_id"))
        .and_then(Value::as_str)
        && recorded_id != id
    {
        return Err(format!(
            "journal: doc_new stamp '{recorded_id}' does not match document '{id}'"
        ));
    }
    Ok(journal)
}

/// An advisory cross-process lock for one document store.
pub struct StoreLock {
    file: fs::File,
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = fs4::FileExt::unlock(&self.file);
    }
}

/// Fewest characters accepted as a short document id.
pub const MIN_ID_PREFIX: usize = 8;

impl Studio {
    /// The store resolution policy, pure so it is testable without touching
    /// process env or cwd:
    ///
    /// 1. `ATELIER_HOME` wins — scripts, tests and sandboxes name their store.
    /// 2. A `./.atelier` in the working directory marks a local store. Recipes
    ///    and documents can then be committed beside the project. Opt in with
    ///    `atelier init` — an absent `.atelier` is never created implicitly.
    /// 3. Otherwise use the global home store.
    pub fn resolve_home(
        env: Option<&std::ffi::OsStr>,
        cwd: &std::path::Path,
        global_home: Option<PathBuf>,
    ) -> PathBuf {
        if let Some(dir) = env {
            return PathBuf::from(dir);
        }
        let local = cwd.join(".atelier");
        if local.is_dir() {
            return local;
        }
        global_home.unwrap_or_else(|| std::env::temp_dir().join("atelier"))
    }

    /// The default atelier home: the policy resolved at the process's env and
    /// cwd (see [`Self::resolve_home`]). The one implementation of the policy — the
    /// binary's service manager delegates here instead of keeping a parallel
    /// copy that could drift.
    pub fn default_home() -> PathBuf {
        Self::resolve_home(
            std::env::var_os("ATELIER_HOME").as_deref(),
            &std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            user_home_dir().map(|home| home.join(".atelier")),
        )
    }

    /// The global tier only: `ATELIER_HOME`, else `~/.atelier`. The background
    /// daemon pins THIS at install time — a shared server has no stable current
    /// directory. A user who wants a different daemon store says so with
    /// `--home`.
    pub fn global_home() -> PathBuf {
        std::env::var("ATELIER_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                // No resolvable home = a deliberate, visible choice of the temp
                // dir — not a silent relative "./.atelier" wherever the process
                // happens to run.
                user_home_dir()
                    .map(|home| home.join(".atelier"))
                    .unwrap_or_else(|| std::env::temp_dir().join("atelier"))
            })
    }

    #[allow(clippy::new_without_default)]
    pub fn new() -> Studio {
        let docs_dir = Self::default_home().join("documents");
        let _ = fs::create_dir_all(&docs_dir);
        Studio { docs_dir }
    }

    /// Build a studio rooted at an explicit Atelier home, using the same
    /// `<home>/documents` layout as [`Self::new`] and `ATELIER_HOME`.
    ///
    /// CLI `--home` flags should use this constructor. Embedders and tests
    /// that already have the documents directory itself can use
    /// [`Self::with_docs_dir`].
    pub fn with_home(home: PathBuf) -> Studio {
        Self::with_docs_dir(home.join("documents"))
    }

    /// Build a studio rooted at an explicit documents directory, bypassing the
    /// process-global `ATELIER_HOME` env var. Lets an embedder (or a test) point
    /// a studio at an arbitrary location without mutating process state.
    pub fn with_docs_dir(docs_dir: PathBuf) -> Studio {
        let _ = fs::create_dir_all(&docs_dir);
        Studio { docs_dir }
    }

    /// The directory this studio keeps documents in, `<home>/documents`,
    /// whichever way the home was chosen.
    pub fn documents_dir(&self) -> &Path {
        &self.docs_dir
    }

    fn lock_store(&self, exclusive: bool) -> Result<StoreLock, String> {
        let path = self.docs_dir.join(".store.lock");
        #[cfg_attr(not(unix), allow(clippy::never_loop))]
        loop {
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .map_err(|error| format!("cannot open store lock {}: {error}", path.display()))?;
            if exclusive {
                fs4::FileExt::lock(&file)
            } else {
                fs4::FileExt::lock_shared(&file)
            }
            .map_err(|error| format!("cannot lock document store: {error}"))?;
            // Uninstall can unlink an empty store's lock while a waiter has
            // the old inode open. Reopen it before entering the new store.
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let held = file.metadata().map_err(|error| error.to_string())?;
                let named = match fs::symlink_metadata(&path) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    result => result.map_err(|error| error.to_string())?,
                };
                if !named.file_type().is_file() {
                    return Err(format!(
                        "store lock {} must be a regular file",
                        path.display()
                    ));
                }
                if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
                    continue;
                }
            }
            if exclusive {
                let _ = self.recover_interrupted_swaps();
            }
            return Ok(StoreLock { file });
        }
    }

    /// Hold a shared store lock until the returned guard is dropped.
    pub fn lock_store_shared(&self) -> Result<StoreLock, String> {
        self.lock_store(false)
    }

    /// Hold an exclusive store lock until the returned guard is dropped.
    pub fn lock_store_exclusive(&self) -> Result<StoreLock, String> {
        self.lock_store(true)
    }

    pub(crate) fn doc_dir(&self, id: &str) -> PathBuf {
        self.docs_dir.join(id)
    }

    /// Only canonical UUIDv4 document ids reach the filesystem. IDs arrive
    /// untrusted over MCP, and a value like `../x` would otherwise escape the
    /// store.
    pub(crate) fn valid_id(id: &str) -> bool {
        DocumentId::is_valid(id)
    }

    pub(crate) fn exists(&self, id: &str) -> bool {
        if !Self::valid_id(id) {
            return false;
        }
        let dir = self.doc_dir(id);
        fs::symlink_metadata(&dir).is_ok_and(|metadata| metadata.file_type().is_dir())
            && fs::symlink_metadata(dir.join("doc.json"))
                .is_ok_and(|metadata| metadata.file_type().is_file())
    }

    /// Sorted document IDs matching a prefix. A full UUID can only match itself.
    fn doc_ids(&self, prefix: &str) -> Vec<String> {
        if Self::valid_id(prefix) {
            return self
                .exists(prefix)
                .then(|| prefix.to_owned())
                .into_iter()
                .collect();
        }
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.docs_dir) {
            for e in rd.flatten() {
                let id = e.file_name().to_string_lossy().to_string();
                if id.starts_with(prefix)
                    && Self::valid_id(&id)
                    && e.file_type().is_ok_and(|kind| kind.is_dir())
                    && fs::symlink_metadata(e.path().join("doc.json"))
                        .is_ok_and(|metadata| metadata.file_type().is_file())
                {
                    out.push(id);
                }
            }
        }
        out.sort();
        out
    }

    /// Expand a short document id to the one stored id it begins. A full id
    /// and anything that is not a plausible prefix return `None`, leaving the
    /// usual validation to report them. A prefix that matches no document, or
    /// more than one, is an error: a short id is never guessed.
    pub fn expand_id_prefix(&self, given: &str) -> Result<Option<String>, String> {
        let plausible = (MIN_ID_PREFIX..36).contains(&given.len())
            && given
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f' | b'-'));
        if !plausible {
            return Ok(None);
        }
        let mut matches = self.doc_ids(given).into_iter();
        match (matches.next(), matches.next()) {
            (Some(id), None) => Ok(Some(id)),
            (None, _) => Err(format!("no document id starts with '{given}'")),
            (Some(_), Some(_)) => Err(format!(
                "document id prefix '{given}' matches {} documents; pass more characters",
                2 + matches.count()
            )),
        }
    }

    pub(crate) fn existing_doc_dir(&self, id: &str) -> Result<PathBuf, String> {
        if !Self::valid_id(id) {
            return Err(format!("invalid document id '{}'", id));
        }
        let dir = self.doc_dir(id);
        if !self.exists(id) {
            let existing = self.doc_ids("").join(", ");
            return Err(format!(
                "no document '{}'. existing: {}",
                id,
                if existing.is_empty() {
                    "(none)".into()
                } else {
                    existing
                }
            ));
        }
        Ok(dir)
    }

    pub(crate) fn open(&self, id: &str) -> Result<(PathBuf, Document), String> {
        let dir = self.existing_doc_dir(id)?;
        let document = Document::load(&dir)?;
        Ok((dir, document))
    }

    /// Load a read-only snapshot for the requested frame/layer analysis.
    /// Every cel is still header-probed for integrity and the document-wide
    /// memory budget, but only matching PNG payloads are decoded.
    pub(crate) fn open_analysis(
        &self,
        id: &str,
        frames: &[usize],
        layer: Option<usize>,
    ) -> Result<(PathBuf, AnalysisDocument), String> {
        let dir = self.existing_doc_dir(id)?;
        let document = AnalysisDocument::load(&dir, frames, layer)?;
        Ok((dir, document))
    }

    /// Current optimistic-concurrency generation for one document.
    ///
    /// Every current document has a strict, bounded revision sidecar.
    pub fn document_revision(&self, id: &str) -> Result<u64, String> {
        if !Self::valid_id(id) {
            return Err(format!("invalid document id '{id}'"));
        }
        if !self.exists(id) {
            return Err(format!("no document '{id}'"));
        }
        let path = self.doc_dir(id).join(REVISION_FILE);
        read_revision(&path)
            .map_err(|error| format!("invalid revision for document '{id}': {error}"))
    }

    /// Replace a staged document's revision without following caller-controlled
    /// links. Dispatch calls this only inside a private store transaction; the
    /// complete tree, including this file, is published at the existing atomic
    /// directory-swap commit point.
    pub fn set_document_revision(&self, id: &str, revision: u64) -> Result<(), String> {
        if !Self::valid_id(id) {
            return Err(format!("invalid document id '{id}'"));
        }
        if !self.exists(id) {
            return Err(format!("no document '{id}'"));
        }
        let dir = self.doc_dir(id);
        let path = dir.join(REVISION_FILE);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "cannot inspect revision for document '{id}': {error}"
                ));
            }
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(format!(
                    "revision for document '{id}' must be a regular file (symlinks are refused)"
                ));
            }
            Ok(_) => {}
        }

        let tmp = dir.join(format!(".{REVISION_FILE}-{}.tmp", uuid::Uuid::new_v4()));
        let write = (|| -> Result<(), String> {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            set_nofollow(&mut options);
            let mut file = options
                .open(&tmp)
                .map_err(|error| format!("cannot create staged revision for '{id}': {error}"))?;
            writeln!(file, "{revision}")
                .map_err(|error| format!("cannot write staged revision for '{id}': {error}"))?;
            file.sync_data()
                .map_err(|error| format!("cannot sync staged revision for '{id}': {error}"))?;
            drop(file);
            fs::rename(&tmp, &path)
                .map_err(|error| format!("cannot publish staged revision for '{id}': {error}"))
        })();
        if write.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        write
    }

    // -- library ------------------------------------------------------------

    /// Create and publish a self-consistent document with an initialized
    /// `doc.recipe` journal and `revision = 1`, ready for `verify_store`,
    /// `checkpoint`, and `pack_document`.
    ///
    /// Rust embedders using [`Studio`] directly without `atelier-mcp` should
    /// call this method rather than [`Self::doc_new`], which is the un-journaled
    /// handler invoked inside dispatch transactions.
    pub fn create_document(&self, name: &str, w: u32, h: u32) -> Result<Value, String> {
        let _lock = self.lock_store_exclusive()?;
        let tx = self.begin_transaction(None)?;
        let mut created = tx.studio().doc_new(name, w, h)?;
        let id = created["doc_id"]
            .as_str()
            .ok_or("doc_new returned no doc_id")?
            .to_owned();
        tx.studio().journal_append(
            &id,
            ToolName::DocNew,
            &json!({
                "doc_id": id,
                "name": name,
                "width": w,
                "height": h,
            }),
        )?;
        tx.studio().set_document_revision(&id, 1)?;
        tx.commit(&id)?;
        created["revision"] = json!(1);
        Ok(created)
    }

    pub fn doc_new(&self, name: &str, w: u32, h: u32) -> Result<Value, String> {
        if w == 0 || h == 0 || w > MAX_CANVAS || h > MAX_CANVAS {
            return Err(format!(
                "canvas {w}x{h} out of range — width/height must be 1..={MAX_CANVAS}"
            ));
        }
        // Directory creation is the atomic uniqueness claim. The dispatch
        // layer already serializes normal callers, but Studio is also a public
        // embedding API and two independent processes must not share an id
        // even if they race between generation and creation.
        let (id, dir) = {
            let mut created = None;
            for _ in 0..32 {
                let id = DocumentId::new_v4();
                let dir = self.doc_dir(id.as_str());
                match fs::create_dir(&dir) {
                    Ok(()) => {
                        created = Some((id, dir));
                        break;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => return Err(error.to_string()),
                }
            }
            created.ok_or("could not generate a unique document id after 32 attempts")?
        };
        let mut doc = Document::new(name, w, h);
        if let Err(error) = doc
            .save(&dir)
            .and_then(|()| self.set_document_revision(id.as_str(), 0))
        {
            let _ = fs::remove_dir_all(&dir);
            return Err(error);
        }
        let mut out = doc.structure();
        out["doc_id"] = json!(id);
        Ok(out)
    }

    pub fn doc_info(&self, id: &str) -> Result<Value, String> {
        let dir = self.existing_doc_dir(id)?;
        let doc = AnalysisDocument::load_structure(&dir)?;
        let mut out = doc.structure();
        out["doc_id"] = json!(id);
        Ok(out)
    }

    pub fn list_docs(&self) -> Value {
        self.list_docs_inner(None, None, None, usize::MAX, Document::load_metadata)
    }

    /// `prefix` keeps opaque ids starting with it; `contains` searches either
    /// the id or the display name. Both are case-sensitive; combined = AND.
    /// Pages contain up to 100 documents in UUID order, after `cursor`.
    pub fn list_docs_page(
        &self,
        prefix: Option<&str>,
        contains: Option<&str>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Value, String> {
        const MAX_PAGE: usize = 100;
        if !(1..=MAX_PAGE).contains(&limit) {
            return Err(format!("list limit must be 1..={MAX_PAGE}, got {limit}"));
        }
        if let Some(cursor) = cursor
            && !Self::valid_id(cursor)
        {
            return Err(format!("invalid list cursor '{cursor}'"));
        }
        Ok(self.list_docs_inner(prefix, contains, cursor, limit, Document::load_metadata))
    }

    fn list_docs_inner(
        &self,
        prefix: Option<&str>,
        contains: Option<&str>,
        cursor: Option<&str>,
        limit: usize,
        mut load_metadata: impl FnMut(&Path) -> Result<DocMeta, String>,
    ) -> Value {
        let mut items = Vec::new();
        let mut total = 0usize;
        let mut has_more = false;
        for id in self.doc_ids(prefix.unwrap_or_default()) {
            // Only a name search needs metadata outside the requested page.
            // Reuse that read when a matching document also appears on the page.
            let meta = std::cell::LazyCell::new(|| load_metadata(&self.doc_dir(&id)));
            if let Some(c) = contains
                && !id.contains(c)
                && !meta
                    .as_ref()
                    .is_ok_and(|document| document.name.contains(c))
            {
                continue;
            }
            total += 1;
            if cursor.is_some_and(|cursor| id.as_str() <= cursor) {
                continue;
            }
            if items.len() == limit {
                has_more = true;
                continue;
            }
            let item = match &*meta {
                Ok(meta) => match self.document_revision(&id) {
                    Ok(revision) => json!({
                        "doc_id": id,
                        "name": meta.name,
                        "w": meta.w,
                        "h": meta.h,
                        "frames": meta.frames.len(),
                        "layers": meta.layers.len(),
                        "revision": revision,
                    }),
                    Err(error) => json!({
                        "doc_id": id,
                        "error": error,
                    }),
                },
                Err(error) => json!({
                    "doc_id": id,
                    "error": format!("invalid doc.json: {error}"),
                }),
            };
            items.push(item);
        }
        let next_cursor = if has_more {
            items.last().map(|item| &item["doc_id"])
        } else {
            None
        };
        json!({
            "count": items.len(),
            "total": total,
            "truncated": has_more,
            "next_cursor": next_cursor,
            "documents": items,
        })
    }

    pub fn delete_doc(&self, id: &str) -> Result<Value, String> {
        if !Self::valid_id(id) {
            return Err(format!("invalid document id '{}'", id));
        }
        if !self.exists(id) {
            return Err(format!("no document '{}'", id));
        }
        fs::remove_dir_all(self.doc_dir(id)).map_err(|e| e.to_string())?;
        Ok(json!({"deleted": id}))
    }

    // -- the document journal ----------------------------------------------

    /// Path of a document's journal: the ordered calls that built it.
    fn journal_path(&self, id: &str) -> PathBuf {
        self.docs_dir.join(id).join(JOURNAL_FILE)
    }

    /// Append one call to `id`'s journal.
    ///
    /// The journal is what makes "every document is a replayable recipe" true
    /// rather than aspirational: it lives beside the art it produced, so a
    /// document carries its own provenance and nothing has to be turned on
    /// beforehand to get it.
    ///
    /// JSON Lines, appended: one call per line. Failure is explicit;
    /// the dispatch transaction must not publish pixels whose recipe could not
    /// be persisted.
    pub fn journal_append(&self, id: &str, tool: ToolName, args: &Value) -> Result<(), String> {
        let args = args
            .as_object()
            .ok_or_else(|| format!("refusing to journal non-object args for {tool}"))?;
        self.journal_append_entries(id, vec![JournalEntry::new(tool, args.clone())])
    }

    /// Append a pass of concrete edits to a staged document, validating its complete history once.
    pub fn journal_append_entries(
        &self,
        id: &str,
        entries: Vec<JournalEntry>,
    ) -> Result<(), String> {
        // Defence in depth: `id` is joined onto the store path, so validate it
        // here too rather than trust every caller forever — a bad id must never
        // write doc.recipe outside the store (the repo has had a traversal bug
        // before). `.is_dir()` alone would follow `../` through a real dir.
        if !Self::valid_id(id) {
            return Err(format!("invalid document id '{id}'"));
        }
        if !self.exists(id) {
            return Err(format!("no document '{id}' to journal"));
        }
        let first = entries
            .first()
            .ok_or("cannot append an empty journal pass")?
            .tool;
        let path = self.journal_path(id);
        let (mut existing_entries, existing_bytes) = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Vec::new(), 0),
            Err(error) => return Err(format!("cannot inspect journal for '{id}': {error}")),
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(format!(
                    "journal for '{id}' must be a regular file (symlinks are refused)"
                ));
            }
            Ok(metadata) => {
                let parsed = parse_journal_file(id, &path)?;
                if first != ToolName::DocNew || parsed.torn_tail {
                    parsed.require_editable()?;
                }
                (parsed.entries, metadata.len())
            }
        };
        if existing_entries.len().saturating_add(entries.len()) > MAX_JOURNAL_ENTRIES {
            return Err(format!(
                "journal for '{id}' reached the {MAX_JOURNAL_ENTRIES}-entry safety limit"
            ));
        }
        let mut lines = String::new();
        for entry in &entries {
            let line = entry.encode(id)?;
            let bytes = (lines.len() as u64).saturating_add(line.len() as u64);
            if existing_bytes.saturating_add(bytes) > MAX_JOURNAL_BYTES {
                return Err(format!(
                    "journal for '{id}' would exceed the {MAX_JOURNAL_BYTES}-byte safety limit"
                ));
            }
            lines.push_str(&line);
        }
        existing_entries.extend(entries);
        validate_journal(&existing_entries)
            .map_err(|error| format!("refusing journal append: {error}"))?;
        if existing_entries
            .first()
            .and_then(|first| first.args.get("doc_id"))
            .and_then(Value::as_str)
            != Some(id)
        {
            return Err(format!(
                "refusing journal append: doc_new stamp does not match document '{id}'"
            ));
        }

        let mut options = fs::OpenOptions::new();
        options.create(true).append(true);
        set_nofollow(&mut options);
        let mut file = options
            .open(&path)
            .map_err(|e| format!("could not open journal for '{id}': {e}"))?;
        std::io::Write::write_all(&mut file, lines.as_bytes())
            .map_err(|e| format!("could not append to journal for '{id}': {e}"))?;
        file.sync_data()
            .map_err(|e| format!("could not sync journal for '{id}': {e}"))
    }

    /// Read a document's journal back as its ordered calls.
    ///
    /// Same parser as external replay files: a torn
    /// FINAL line is a crash mid-append and is dropped, but a malformed line
    /// with content after it is real corruption and errors — silently skipping
    /// it would report "N steps / replayable" for a journal that `atelier
    /// replay` then refuses.
    pub fn journal(&self, id: &str) -> Result<Vec<JournalEntry>, String> {
        if !self.exists(id) {
            return Err(format!("no document '{id}'"));
        }
        let path = self.journal_path(id);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("cannot inspect journal for '{id}': {error}")),
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(format!(
                    "journal for '{id}' must be a regular file (symlinks are refused)"
                ));
            }
            Ok(_) => {}
        }
        parse_journal_file(id, &path).map(|journal| journal.entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_support::studio;

    #[test]
    fn current_revision_round_trips_through_the_sidecar() {
        let s = studio("revision");
        let created = s.doc_new("d", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap().to_string();
        assert_eq!(s.document_revision(&id).unwrap(), 0);
        assert_eq!(
            fs::read_to_string(s.doc_dir(&id).join(REVISION_FILE)).unwrap(),
            "0\n"
        );

        s.set_document_revision(&id, u64::MAX).unwrap();
        assert_eq!(s.document_revision(&id).unwrap(), u64::MAX);
        assert_eq!(
            fs::read_to_string(s.doc_dir(&id).join(REVISION_FILE)).unwrap(),
            format!("{}\n", u64::MAX)
        );
        assert_eq!(s.list_docs()["documents"][0]["revision"], u64::MAX);
    }

    #[test]
    fn malformed_or_missing_revision_is_rejected() {
        let s = studio("revision-corrupt");
        let created = s.doc_new("d", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap().to_string();
        let path = s.doc_dir(&id).join(REVISION_FILE);
        fs::remove_file(&path).unwrap();
        assert!(s.document_revision(&id).is_err());

        for malformed in ["", " 1\n", "1\n\n", "18446744073709551616\n"] {
            fs::write(&path, malformed).unwrap();
            assert!(s.document_revision(&id).is_err(), "accepted {malformed:?}");
        }
        fs::write(&path, "1234567890123456789012").unwrap();
        let error = s.document_revision(&id).unwrap_err();
        assert!(error.contains("21-byte"), "got: {error}");
    }

    #[cfg(unix)]
    #[test]
    fn revision_io_refuses_links_without_touching_their_target() {
        use std::os::unix::fs::symlink;

        let s = studio("revision-link");
        let created = s.doc_new("d", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap().to_string();
        let outside = s.docs_dir.join("outside-revision");
        fs::write(&outside, "41\n").unwrap();
        fs::remove_file(s.doc_dir(&id).join(REVISION_FILE)).unwrap();
        symlink(&outside, s.doc_dir(&id).join(REVISION_FILE)).unwrap();

        assert!(s.document_revision(&id).is_err());
        assert!(s.set_document_revision(&id, 42).is_err());
        assert_eq!(fs::read_to_string(outside).unwrap(), "41\n");
    }

    #[test]
    fn a_document_journals_the_calls_that_built_it() {
        let s = studio("journal");
        let created = s.doc_new("d", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        assert!(s.journal(id).unwrap().is_empty(), "nothing recorded yet");
        assert!(
            s.journal_append(id, ToolName::DocDraw, &json!({"doc_id": id, "op": "rect"}))
                .is_err(),
            "a recipe cannot begin with an edit"
        );

        s.journal_append(id, ToolName::DocNew, &json!({"name": "d", "doc_id": id}))
            .unwrap();
        s.journal_append(id, ToolName::DocDraw, &json!({"doc_id": id, "op": "rect"}))
            .unwrap();
        let steps = s.journal(id).unwrap();
        assert_eq!(steps.len(), 2, "appends accumulate in order");
        assert_eq!(steps[0].tool, ToolName::DocNew);
        assert_eq!(steps[1].args["op"], "rect");

        // Journaling an unknown document is a no-op, never a panic or a stray
        // directory: a failed create must not leave a journal behind.
        assert!(
            s.journal_append("nope", ToolName::DocDraw, &json!({}))
                .is_err()
        );
        assert!(s.journal("nope").is_err(), "no document, no journal");
    }

    #[test]
    fn journal_read_policy_matches_the_replay_parser() {
        // Torn FINAL line = crash mid-append, tolerated. Mid-file corruption =
        // error — silently skipping it would list steps that replay refuses.
        let s = studio("journal-policy");
        let created = s.doc_new("d", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        s.journal_append(id, ToolName::DocNew, &json!({"name": "d", "doc_id": id}))
            .unwrap();
        s.journal_append(id, ToolName::DocDraw, &json!({"doc_id": id, "op": "rect"}))
            .unwrap();
        let path = s.journal_path(id);

        let clean = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{clean}draw op=re")).unwrap();
        assert_eq!(s.journal(id).unwrap().len(), 2, "torn final line dropped");
        assert!(
            s.journal_append(id, ToolName::DocDraw, &json!({"doc_id": id, "op": "rect"}))
                .is_err(),
            "new writes must not cement a torn tail into the journal"
        );

        fs::write(
            &path,
            format!("{clean}{{\"name\":\"doc_draw\",\"arguments\":\n"),
        )
        .unwrap();
        let err = s.journal(id).unwrap_err();
        assert!(
            err.contains("line 3"),
            "a newline-terminated incomplete call is corruption: {err}"
        );

        fs::write(&path, format!("not a recipe\n{clean}")).unwrap();
        let err = s.journal(id).unwrap_err();
        assert!(err.contains("line 1"), "mid-file corruption errors: {err}");

        fs::write(&path, format!("{clean}not a call\n")).unwrap();
        let err = s.journal(id).unwrap_err();
        assert!(
            err.contains("line 3"),
            "complete final corruption errors: {err}"
        );

        fs::write(&path, "atelier 4 not-an-id 0.1.0\nnew name=d\n").unwrap();
        let err = s.journal(id).unwrap_err();
        assert!(
            err.contains("line 1"),
            "an earlier recipe format is not read: {err}"
        );

        fs::write(
            &path,
            "{\"name\":\"doc_new\",\"arguments\":{\"doc_id\":\"123e4567-e89b-42d3-a456-426614174000\",\"name\":\"d\"}}\n",
        )
        .unwrap();
        let err = s.journal(id).unwrap_err();
        assert!(err.contains("does not match document"), "got: {err}");
    }

    #[test]
    fn journal_contract_rejects_context_and_cross_document_steps() {
        let id = "550e8400-e29b-41d4-a716-446655440000";
        let other = "123e4567-e89b-42d3-a456-426614174000";
        let create = JournalEntry::new(
            ToolName::DocNew,
            serde_json::from_value(json!({"name": "d", "doc_id": id})).unwrap(),
        );
        for entry in [
            JournalEntry::new(
                ToolName::DocCheckpoint,
                serde_json::from_value(json!({"doc_id": id, "action": "save"})).unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocDraw,
                serde_json::from_value(json!({"doc_id": other, "op": "clear_cel"})).unwrap(),
            ),
            JournalEntry::new(
                ToolName::DocDraw,
                serde_json::from_value(json!({"op": "clear_cel"})).unwrap(),
            ),
        ] {
            assert!(validate_journal(&[create.clone(), entry]).is_err());
        }
        let palette = JournalEntry::new(
            ToolName::DocPalette,
            serde_json::from_value(json!({
                "op": "generate",
                "base": [1, 2, 3],
                "set_doc": id
            }))
            .unwrap(),
        );
        validate_journal(&[create, palette]).unwrap();
    }

    #[test]
    fn id_prefixes_expand_only_when_unique() {
        let s = studio("id-prefix");
        let created = s.doc_new("d", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        assert_eq!(s.expand_id_prefix(&id[..8]).unwrap().as_deref(), Some(id));
        assert_eq!(s.expand_id_prefix(&id[..20]).unwrap().as_deref(), Some(id));
        // Full ids, too-short prefixes, and non-id text are left for validation.
        assert_eq!(s.expand_id_prefix(id).unwrap(), None);
        assert_eq!(s.expand_id_prefix(&id[..7]).unwrap(), None);
        assert_eq!(s.expand_id_prefix("not-an-id").unwrap(), None);
        let error = s.expand_id_prefix("00000000").unwrap_err();
        assert!(error.contains("no document id starts with"), "got: {error}");

        // A second document sharing the first 35 characters makes it ambiguous.
        let last = if id.ends_with('0') { '1' } else { '0' };
        let twin = format!("{}{last}", &id[..35]);
        fs::create_dir(s.doc_dir(&twin)).unwrap();
        fs::copy(
            s.doc_dir(id).join("doc.json"),
            s.doc_dir(&twin).join("doc.json"),
        )
        .unwrap();
        let error = s.expand_id_prefix(&id[..8]).unwrap_err();
        assert!(error.contains("matches 2 documents"), "got: {error}");
        assert_eq!(s.expand_id_prefix(id).unwrap(), None);
    }

    #[test]
    fn journals_are_the_calls_as_dispatched() {
        let s = studio("journal-lines");
        let created = s.doc_new("d", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        s.journal_append(id, ToolName::DocNew, &json!({"name": "d", "doc_id": id}))
            .unwrap();
        s.journal_append(id, ToolName::DocDraw, &json!({"doc_id": id, "op": "rect"}))
            .unwrap();
        let written = fs::read_to_string(s.journal_path(id)).unwrap();
        assert_eq!(
            written,
            format!(
                "{{\"name\":\"doc_new\",\"arguments\":{{\"doc_id\":\"{id}\",\"name\":\"d\"}}}}\n\
                 {{\"name\":\"doc_draw\",\"arguments\":{{\"doc_id\":\"{id}\",\"op\":\"rect\"}}}}\n"
            ),
            "one MCP call per line, nothing else"
        );
        assert_eq!(s.journal(id).unwrap()[1].args["doc_id"], id);
    }

    #[test]
    fn store_locks_coordinate_independent_studios() {
        let first = studio("store-lock");
        let second = Studio::with_docs_dir(first.docs_dir.clone());
        let guard = first.lock_store_exclusive().unwrap();
        let contender = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(second.docs_dir.join(".store.lock"))
            .unwrap();
        assert!(matches!(
            fs4::FileExt::try_lock_shared(&contender),
            Err(fs4::TryLockError::WouldBlock)
        ));
        drop(guard);
        fs4::FileExt::try_lock_shared(&contender).unwrap();
        fs4::FileExt::unlock(&contender).unwrap();
    }

    #[test]
    fn list_docs_filters_by_prefix_and_substring() {
        let s = studio("filters");
        let mut ids = Vec::new();
        for name in ["hero-idle", "hero-run", "tile-grass"] {
            ids.push(
                s.doc_new(name, 4, 4).unwrap()["doc_id"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            );
        }
        assert_eq!(s.list_docs_page(None, None, None, 100).unwrap()["count"], 3);
        assert_eq!(
            s.list_docs_page(Some(&ids[0]), None, None, 100).unwrap()["count"],
            1
        );
        assert_eq!(
            s.list_docs_page(None, Some("hero"), None, 100).unwrap()["count"],
            2,
            "contains also searches display names"
        );
        assert_eq!(
            s.list_docs_page(None, Some(&ids[1][ids[1].len() - 6..]), None, 100)
                .unwrap()["count"],
            1
        );
        assert_eq!(
            s.list_docs_page(Some(&ids[2]), Some(&ids[2][3..]), None, 100)
                .unwrap()["count"],
            1
        );
    }

    #[test]
    fn document_pages_are_bounded_and_cursor_stable() {
        let s = studio("pages");
        for name in ["one", "two", "three"] {
            s.doc_new(name, 4, 4).unwrap();
        }

        let first = s.list_docs_page(None, None, None, 1).unwrap();
        assert_eq!(first["count"], 1);
        assert_eq!(first["total"], 3);
        assert_eq!(first["truncated"], true);
        let first_id = first["documents"][0]["doc_id"].as_str().unwrap();
        assert_eq!(first["next_cursor"], first_id);

        let second = s
            .list_docs_page(None, None, first["next_cursor"].as_str(), 1)
            .unwrap();
        let second_id = second["documents"][0]["doc_id"].as_str().unwrap();
        assert!(second_id > first_id);
        assert_eq!(second["total"], 3);
        assert_eq!(second["truncated"], true);

        let final_page = s.list_docs_page(None, None, Some(second_id), 1).unwrap();
        assert_eq!(final_page["count"], 1);
        assert_eq!(final_page["truncated"], false);
        assert!(final_page["next_cursor"].is_null());

        assert!(s.list_docs_page(None, None, None, 0).is_err());
        assert!(s.list_docs_page(None, None, Some("not-a-uuid"), 1).is_err());
    }

    #[test]
    fn listing_only_reads_the_page_unless_a_name_search_needs_more() {
        let s = studio("listing-reads");
        for name in ["hero", "hero", "hero", "tile"] {
            s.doc_new(name, 4, 4).unwrap();
        }
        let ids = s.doc_ids("");
        let list = |prefix, contains, cursor| {
            let mut reads = Vec::new();
            let page = s.list_docs_inner(prefix, contains, cursor, 1, |dir| {
                reads.push(dir.to_owned());
                Document::load_metadata(dir)
            });
            (page, reads)
        };

        let (page, reads) = list(None, None, Some(&ids[0]));
        assert_eq!(page["total"], 4);
        assert_eq!(page["next_cursor"], ids[1]);
        assert_eq!(reads, [s.doc_dir(&ids[1])]);

        let (page, reads) = list(Some(&ids[0][..4]), None, None);
        assert_eq!(page["documents"][0]["doc_id"], ids[0]);
        assert_eq!(reads, [s.doc_dir(&ids[0])]);

        let (page, reads) = list(None, Some("hero"), None);
        assert_eq!(page["total"], 3);
        assert_eq!(page["count"], 1);
        assert_eq!(
            reads,
            ids.iter().map(|id| s.doc_dir(id)).collect::<Vec<_>>()
        );

        fs::write(s.doc_dir(&ids[2]).join("doc.json"), b"{").unwrap();
        let (page, reads) = list(Some(&ids[2]), Some(&ids[2]), None);
        assert_eq!(page["total"], 1);
        assert!(
            page["documents"][0]["error"]
                .as_str()
                .unwrap()
                .contains("invalid doc.json")
        );
        assert_eq!(reads, [s.doc_dir(&ids[2])]);
        assert_eq!(list(Some(&ids[2]), Some("hero"), None).0["total"], 0);

        let (page, reads) = list(Some(&ids[2]), None, Some(&ids[2]));
        assert_eq!(page["total"], 1);
        assert_eq!(page["count"], 0);
        assert!(reads.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn normal_store_access_refuses_symlinked_documents_and_files() {
        use std::os::unix::fs::symlink;

        let s = studio("store-symlink-safety");
        let created = s.doc_new("safe", 4, 4).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        let document = s.doc_dir(id);
        let held = s.docs_dir.join("held-document");

        fs::rename(&document, &held).unwrap();
        symlink(&held, &document).unwrap();
        assert!(!s.exists(id));
        assert!(s.doc_ids(id).is_empty());
        assert!(!s.doc_ids("").iter().any(|candidate| candidate == id));
        assert!(s.open(id).is_err());
        assert!(s.delete_doc(id).is_err());

        fs::remove_file(&document).unwrap();
        fs::rename(&held, &document).unwrap();
        let metadata = document.join("doc.json");
        let held_metadata = document.join("held-doc.json");
        fs::rename(&metadata, &held_metadata).unwrap();
        symlink(&held_metadata, &metadata).unwrap();
        assert!(!s.exists(id));
        assert!(s.doc_ids(id).is_empty());
        assert!(s.open(id).is_err());

        fs::remove_file(&metadata).unwrap();
        fs::rename(&held_metadata, &metadata).unwrap();
        s.journal_append(id, ToolName::DocNew, &json!({"name": "safe", "doc_id": id}))
            .unwrap();
        let journal = s.journal_path(id);
        let held_journal = document.join("held-doc.recipe");
        fs::rename(&journal, &held_journal).unwrap();
        symlink(&held_journal, &journal).unwrap();
        assert!(
            s.journal_append(id, ToolName::DocDraw, &json!({"doc_id": id, "op": "rect"}))
                .is_err()
        );
        let error = s.journal(id).unwrap_err();
        assert!(error.contains("regular file"), "got: {error}");

        let _ = fs::remove_dir_all(&s.docs_dir);
    }

    #[test]
    fn document_ids_are_opaque_and_names_may_repeat() {
        let s = studio("opaque-ids");
        let first = s.doc_new("same name", 4, 4).unwrap();
        let second = s.doc_new("same name", 4, 4).unwrap();
        let first_id = first["doc_id"].as_str().unwrap();
        let second_id = second["doc_id"].as_str().unwrap();

        assert!(Studio::valid_id(first_id), "unexpected id: {first_id}");
        assert!(Studio::valid_id(second_id), "unexpected id: {second_id}");
        assert_ne!(first_id, second_id);
        assert_eq!(
            s.list_docs_page(None, Some("same name"), None, 100)
                .unwrap()["count"],
            2
        );
        assert!(s.doc_info("same-name").is_err(), "names are never ids");
    }

    /// A scratch cwd with (or without) a `.atelier` for the resolver tests.
    fn scratch_cwd(tag: &str, with_local: bool) -> tempfile::TempDir {
        let dir = tempfile::Builder::new().prefix(tag).tempdir().unwrap();
        if with_local {
            fs::create_dir(dir.path().join(".atelier")).unwrap();
        }
        dir
    }

    #[test]
    fn env_wins_over_a_local_store_and_the_global() {
        let cwd = scratch_cwd("env", true);
        let path = Studio::resolve_home(
            Some(std::ffi::OsStr::new("/custom")),
            cwd.path(),
            Some(PathBuf::from("/home/u/.atelier")),
        );
        assert_eq!(path, PathBuf::from("/custom"));
    }

    #[test]
    fn a_present_dot_atelier_marks_a_local_store() {
        let cwd = scratch_cwd("project", true);
        let path = Studio::resolve_home(None, cwd.path(), Some(PathBuf::from("/home/u/.atelier")));
        assert_eq!(path, cwd.path().join(".atelier"));
    }

    #[test]
    fn an_absent_dot_atelier_falls_back_to_global_and_creates_nothing() {
        let cwd = scratch_cwd("global", false);
        let path = Studio::resolve_home(None, cwd.path(), Some(PathBuf::from("/home/u/.atelier")));
        assert_eq!(path, PathBuf::from("/home/u/.atelier"));
        assert!(
            !cwd.path().join(".atelier").exists(),
            "resolution must never stamp a local store implicitly"
        );
    }

    #[test]
    fn create_document_produces_a_verifiable_checkpointable_packable_document() {
        let dir = tempfile::Builder::new()
            .prefix("studio-embedder")
            .tempdir()
            .unwrap();
        let studio = Studio::with_home(dir.path().join("home"));
        let created = studio.create_document("embedded", 8, 8).unwrap();
        let id = created["doc_id"].as_str().unwrap();
        assert_eq!(created["revision"], 1);
        assert_eq!(studio.document_revision(id).unwrap(), 1);
        assert_eq!(studio.journal(id).unwrap().len(), 1);

        let verified = studio.verify_store().unwrap();
        assert!(verified.ok, "unexpected findings: {:?}", verified.issues);
        studio
            .checkpoint(id, crate::CheckpointAction::Save, Some("init"), None)
            .unwrap();
        let pack_path = dir.path().join("embedded.atelierpack");
        studio.pack_document(id, &pack_path).unwrap();
        assert!(pack_path.is_file());
    }
}
