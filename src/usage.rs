use super::{get_config_dir, profile_io::atomic_write, DailyUsage};
use std::{fs, sync::Mutex};

static USAGE_LOCK: Mutex<()> = Mutex::new(());

fn add(records: &mut Vec<DailyUsage>, delta: &DailyUsage) {
    if let Some(record) = records.iter_mut().find(|r| r.date == delta.date) {
        record.uploaded = record.uploaded.saturating_add(delta.uploaded);
        record.downloaded = record.downloaded.saturating_add(delta.downloaded);
    } else {
        records.push(delta.clone());
    }
}

#[derive(Default)]
pub struct PendingUsage(Vec<DailyUsage>);

impl PendingUsage {
    pub fn is_pending(&self) -> bool {
        !self.0.is_empty()
    }

    pub fn record(&mut self, uploaded: u64, downloaded: u64) -> Result<Vec<DailyUsage>, String> {
        if uploaded != 0 || downloaded != 0 {
            let date = chrono::Local::now().format("%Y-%m-%d").to_string();
            add(
                &mut self.0,
                &DailyUsage {
                    date,
                    uploaded,
                    downloaded,
                },
            );
        }
        let _guard = USAGE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = get_config_dir().join("usage.json");
        let mut records: Vec<DailyUsage> = match fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| format!("Invalid usage.json: {e}"))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("Cannot read usage.json: {e}")),
        };
        if self.is_pending() {
            for delta in &self.0 {
                add(&mut records, delta);
            }
            records.sort_by(|a, b| b.date.cmp(&a.date));
            atomic_write(
                &path,
                &serde_json::to_vec(&records).map_err(|e| e.to_string())?,
            )?;
            self.0.clear();
        }
        Ok(records)
    }
}

pub fn load_usage() -> Vec<DailyUsage> {
    record_usage(0, 0)
}

pub fn record_usage(uploaded: u64, downloaded: u64) -> Vec<DailyUsage> {
    PendingUsage::default()
        .record(uploaded, downloaded)
        .unwrap_or_else(|e| {
            eprintln!("{e}");
            Vec::new()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retries_unsaved_bytes_once_without_overwriting_invalid_history() {
        let path = get_config_dir().join("usage.json");
        fs::write(&path, b"broken").unwrap();
        let mut pending = PendingUsage::default();
        assert!(pending.record(4, 10).is_err());
        assert!(pending.record(1, 3).is_err());
        assert!(pending.is_pending());
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        fs::write(&path, b"[]").unwrap();
        let saved = pending.record(0, 0).unwrap();
        assert_eq!((saved[0].uploaded, saved[0].downloaded), (5, 13));
        assert!(!pending.is_pending());
        assert_eq!(pending.record(0, 0).unwrap(), saved);
    }
}
