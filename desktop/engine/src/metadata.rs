use flate2::{Decompress, FlushDecompress};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value};
use std::path::Path;

pub struct MetadataStore {
    conn: Connection,
    zdict: Vec<u8>,
}

impl MetadataStore {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        let conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("Failed to open metadata SQLite {:?}: {}", db_path, e))?;
        let _ = conn.execute_batch("PRAGMA query_only = ON;");

        let zdict: Vec<u8> = conn
            .query_row(
                "SELECT value FROM meta_info WHERE key = 'zdict'",
                [],
                |row| row.get(0),
            )
            .unwrap_or_default();

        Ok(Self { conn, zdict })
    }

    fn unpack(&self, blob: &[u8]) -> Result<Map<String, Value>, String> {
        let mut decomp = Decompress::new(true);
        let mut dict_set = false;
        let mut out = Vec::with_capacity(blob.len() * 4 + 256);
        let mut in_pos = 0;
        let mut buf = [0u8; 8192];
        loop {
            let before_in = decomp.total_in();
            let before_out = decomp.total_out();
            match decomp.decompress(&blob[in_pos..], &mut buf, FlushDecompress::Finish) {
                Ok(status) => {
                    let consumed = (decomp.total_in() - before_in) as usize;
                    let produced = (decomp.total_out() - before_out) as usize;
                    in_pos += consumed;
                    out.extend_from_slice(&buf[..produced]);
                    if matches!(status, flate2::Status::StreamEnd) || (consumed == 0 && produced == 0) {
                        break;
                    }
                }
                Err(e) => {
                    let consumed = (decomp.total_in() - before_in) as usize;
                    let produced = (decomp.total_out() - before_out) as usize;
                    in_pos += consumed;
                    out.extend_from_slice(&buf[..produced]);
                    if !dict_set && !self.zdict.is_empty() && e.needs_dictionary().is_some() {
                        decomp
                            .set_dictionary(&self.zdict)
                            .map_err(|de| format!("zlib set_dictionary failed: {}", de))?;
                        dict_set = true;
                        continue;
                    }
                    return Err(format!("zlib decompress failed: {}", e));
                }
            }
        }
        serde_json::from_slice(&out).map_err(|e| format!("JSON decode failed: {}", e))
    }

    pub fn get_cluster_annotation(
        &self,
        dataset_type: &str,
        class_name: &str,
        cluster_id: i32,
    ) -> Result<Option<Map<String, Value>>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT payload FROM cluster_taxonomy WHERE dataset_type = ?1 AND class_name = ?2 AND cluster_id = ?3",
            )
            .map_err(|e| e.to_string())?;
        let blob: Option<Vec<u8>> = stmt
            .query_row((dataset_type, class_name, cluster_id), |row| row.get(0))
            .ok();
        match blob {
            Some(b) => Ok(Some(self.unpack(&b)?)),
            None => Ok(None),
        }
    }

    pub fn get_prototype_metadata(
        &self,
        dataset_type: &str,
        class_name: &str,
        seq_id: &str,
    ) -> Result<Option<Map<String, Value>>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT payload FROM prototype_metadata WHERE dataset_type = ?1 AND class_name = ?2 AND seq_id = ?3",
            )
            .map_err(|e| e.to_string())?;
        let blob: Option<Vec<u8>> = stmt
            .query_row((dataset_type, class_name, seq_id), |row| row.get(0))
            .ok();
        match blob {
            Some(b) => Ok(Some(self.unpack(&b)?)),
            None => Ok(None),
        }
    }

    pub fn get_viral_euk_class_metadata(
        &self,
        class_number: &str,
    ) -> Result<Option<Map<String, Value>>, String> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT payload FROM viral_euk_class_metadata WHERE class_number = ?1")
            .map_err(|e| e.to_string())?;
        let blob: Option<Vec<u8>> = stmt.query_row([class_number], |row| row.get(0)).ok();
        match blob {
            Some(b) => {
                let mut map = self.unpack(&b)?;
                // Merge optional reconstructed taxonomy summary when present in SQLite
                if let Ok(Some(tax)) = self.get_viral_euk_taxonomy_summary(class_number) {
                    for (k, v) in tax {
                        map.entry(k).or_insert(v);
                    }
                }
                Ok(Some(map))
            }
            None => Ok(None),
        }
    }

    pub fn get_viral_euk_taxonomy_summary(
        &self,
        fine_class: &str,
    ) -> Result<Option<Map<String, Value>>, String> {
        let mut stmt = match self.conn.prepare_cached(
            "SELECT payload FROM viral_euk_taxonomy_summary WHERE fine_class = ?1",
        ) {
            Ok(s) => s,
            Err(_) => return Ok(None),
        };
        let blob: Option<Vec<u8>> = stmt.query_row([fine_class], |row| row.get(0)).ok();
        match blob {
            Some(b) => Ok(Some(self.unpack(&b)?)),
            None => Ok(None),
        }
    }
}
