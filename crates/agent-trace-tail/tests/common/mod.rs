use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use agent_trace_tail::{FileWatermarkState, TraceDeltaBatch};

pub fn apply_watermarks(
    watermarks: &mut HashMap<String, FileWatermarkState>,
    batch: &TraceDeltaBatch,
) {
    for wm in &batch.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm.clone());
    }
}

pub fn append_bytes(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(bytes).unwrap();
}
