//! Alignment JSON (MFA / CTC / Whisper-style) input and output.
//!
//! The input file is read once and never written. Saving writes a new file in
//! the same schema, with every time and `text` field rebuilt from the [`Doc`].
//! Fields we don't model (e.g. `probability`) round-trip untouched.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::model::{Doc, join_tokens};

#[derive(Debug, thiserror::Error)]
pub enum JsonError {
    #[error("cannot read {path}: {source}")]
    Read { path: PathBuf, source: std::io::Error },
    #[error("cannot write {path}: {source}")]
    Write { path: PathBuf, source: std::io::Error },
    #[error("invalid alignment JSON in {path}: {source}")]
    Parse { path: PathBuf, source: serde_json::Error },
    #[error("refusing to overwrite the input file {0}")]
    WouldOverwriteInput(PathBuf),
    #[error("document shape changed: {0}")]
    ShapeMismatch(&'static str),
}

/// Mirror of the input JSON. Only what we need is typed; everything else is kept in `extra`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputDoc {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    pub segments: Vec<InputSegment>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputSegment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub words: Vec<InputWord>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputWord {
    pub word: String,
    pub start: f64,
    pub end: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A loaded alignment: the normalized [`Doc`] plus the untouched original for saving.
#[derive(Debug, Clone)]
pub struct Alignment {
    pub path: PathBuf,
    pub doc: Doc,
    original: InputDoc,
}

impl Alignment {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, JsonError> {
        let path = path.as_ref().to_path_buf();
        let bytes = fs::read(&path).map_err(|source| JsonError::Read { path: path.clone(), source })?;
        let original: InputDoc =
            serde_json::from_slice(&bytes).map_err(|source| JsonError::Parse { path: path.clone(), source })?;
        let doc = normalize(&original);
        tracing::info!(
            path = %path.display(),
            segments = doc.segments().len(),
            tokens = doc.tokens().len(),
            "alignment loaded"
        );
        Ok(Self { path, doc, original })
    }

    pub fn from_str(path: impl Into<PathBuf>, s: &str) -> Result<Self, JsonError> {
        let path = path.into();
        let original: InputDoc =
            serde_json::from_str(s).map_err(|source| JsonError::Parse { path: path.clone(), source })?;
        let doc = normalize(&original);
        Ok(Self { path, doc, original })
    }

    /// Default output path: `<dir>/<stem>.reviewed.json`.
    pub fn default_output_path(&self) -> PathBuf {
        let stem = self.path.file_stem().and_then(|s| s.to_str()).unwrap_or("alignment");
        let stem = stem.strip_suffix(".reviewed").unwrap_or(stem);
        self.path.with_file_name(format!("{stem}.reviewed.json"))
    }

    /// Rebuild the output document from `doc` (which may have been edited).
    pub fn to_output(&self, doc: &Doc) -> Result<InputDoc, JsonError> {
        let mut out = self.original.clone();
        if out.segments.len() != doc.segments().len() {
            return Err(JsonError::ShapeMismatch("segment count"));
        }
        for (si, seg) in out.segments.iter_mut().enumerate() {
            let toks = doc.segment_tokens(si);
            if toks.len() != seg.words.len() {
                return Err(JsonError::ShapeMismatch("word count"));
            }
            for (w, t) in seg.words.iter_mut().zip(toks) {
                // Keep the original spelling (incl. whitespace); only times change.
                w.start = t.start;
                w.end = t.end;
            }
            seg.text = join_tokens(toks);
            if let (Some(a), Some(b)) = (doc.segment_start(si), doc.segment_end(si)) {
                seg.start = Some(a);
                seg.end = Some(b);
            }
        }
        out.text = doc.text();
        if let (Some(a), Some(b)) = (doc.start(), doc.end()) {
            out.start = Some(a);
            // Keep a larger original end (e.g. file duration) if present.
            out.end = Some(out.end.map_or(b, |e| e.max(b)));
        }
        Ok(out)
    }

    /// Write `doc` to `path` in the input schema. Never overwrites the input file.
    pub fn save_as(&self, doc: &Doc, path: impl AsRef<Path>) -> Result<(), JsonError> {
        let path = path.as_ref();
        if same_file(path, &self.path) {
            return Err(JsonError::WouldOverwriteInput(path.to_path_buf()));
        }
        let out = self.to_output(doc)?;
        let mut bytes = serde_json::to_vec_pretty(&out).expect("serializing plain data cannot fail");
        bytes.push(b'\n');
        // Write atomically: tmp file then rename.
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, &bytes).map_err(|source| JsonError::Write { path: tmp.clone(), source })?;
        fs::rename(&tmp, path).map_err(|source| JsonError::Write { path: path.to_path_buf(), source })?;
        tracing::info!(path = %path.display(), "alignment saved");
        Ok(())
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Trim every word and build the [`Doc`]. `text` fields are ignored on purpose.
fn normalize(input: &InputDoc) -> Doc {
    Doc::from_segments(input.segments.iter().enumerate().map(|(si, seg)| {
        seg.words.iter().enumerate().map(move |(wi, w)| {
            let text = w.word.trim();
            if text.is_empty() {
                tracing::warn!(segment = si, word = wi, "empty word after trimming");
            }
            let (start, end) = if w.end < w.start {
                tracing::warn!(segment = si, word = wi, w.start, w.end, "word end before start; swapped");
                (w.end, w.start)
            } else {
                (w.start, w.end)
            };
            (text, start, end)
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../tests/fixtures/sample.json");

    #[test]
    fn load_trims_and_ignores_text() {
        let a = Alignment::from_str("sample.json", SAMPLE).unwrap();
        let d = &a.doc;
        assert_eq!(d.segments().len(), 2);
        assert_eq!(&*d.token(0).text, "E");
        assert_eq!(&*d.token(1).text, "hoje"); // fixture has " hoje "
        assert_eq!(d.segment_text(0).split(' ').next(), Some("E"));
        assert!(d.segment_text(1).starts_with("Então,"));
    }

    #[test]
    fn save_round_trip_keeps_unknown_fields_and_never_touches_input() {
        let dir = std::env::temp_dir().join(format!("praat-reborn-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("asr.json");
        fs::write(&input, SAMPLE).unwrap();

        let a = Alignment::load(&input).unwrap();
        assert!(matches!(a.save_as(&a.doc, &input), Err(JsonError::WouldOverwriteInput(_))));

        let out_path = a.default_output_path();
        assert_eq!(out_path.file_name().unwrap(), "asr.reviewed.json");
        a.save_as(&a.doc, &out_path).unwrap();
        assert_eq!(fs::read_to_string(&input).unwrap(), SAMPLE);

        let v: Value = serde_json::from_str(&fs::read_to_string(&out_path).unwrap()).unwrap();
        let w0 = &v["segments"][0]["words"][0];
        assert!(w0.get("probability").is_some_and(Value::is_null));
        assert_eq!(w0["start"].as_f64(), Some(0.09119275639546805));
        assert_eq!(v["segments"][0]["text"].as_str(), Some(a.doc.segment_text(0).as_str()));
        fs::remove_dir_all(&dir).ok();
    }
}
