use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
pub type Result<T> = std::result::Result<T, String>;
fn err(e: rusqlite::Error) -> String {
    e.to_string()
}
pub struct Store(pub Connection);
impl Store {
    pub fn open(mut c: Connection, seed: usize) -> Result<Self> {
        let tx = c.transaction().map_err(err)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS jobs(
    id INTEGER PRIMARY KEY, name TEXT NOT NULL, destination TEXT NOT NULL, device TEXT NOT NULL,
    status TEXT NOT NULL, ticks INTEGER NOT NULL, report INTEGER NOT NULL,
    created TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')), started INTEGER);
    CREATE INDEX IF NOT EXISTS by_status ON jobs(status,id);
    CREATE UNIQUE INDEX IF NOT EXISTS single_active ON jobs(status) WHERE status='running';
    UPDATE jobs SET status='interrupted' WHERE status='running';",
        )
        .map_err(err)?;
        // Non-breaking schema extension for real Rust+ONNX engine jobs
        let _ = tx.execute("ALTER TABLE jobs ADD COLUMN model TEXT DEFAULT 'esm2-150m'", []);
        let _ = tx.execute("ALTER TABLE jobs ADD COLUMN report_file TEXT", []);
        let _ = tx.execute("ALTER TABLE jobs ADD COLUMN error_msg TEXT", []);
        if tx
            .query_row("SELECT count(*) FROM jobs", [], |r| r.get::<_, i64>(0))
            .map_err(err)?
            == 0
        {
            for i in 1..=seed {
                tx.execute("INSERT INTO jobs(name,destination,device,status,ticks,report,started,created) VALUES(?1,?2,'cpu','completed',12,1,1767225600,'2026-01-01T00:00:00Z')",params![format!("/demo/Task {i}"),format!("/demo/Output {i}")]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)?;
        Ok(Self(c))
    }
    fn row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
        let status: String = r.get(4)?;
        let ticks: i64 = r.get(5)?;
        let report: bool = r.get(6)?;
        let model: String = r.get::<_, Option<String>>(9).ok().flatten().unwrap_or_else(|| "esm2-150m".to_string());
        let report_file: Option<String> = r.get::<_, Option<String>>(10).ok().flatten();
        let error_msg: Option<String> = r.get::<_, Option<String>>(11).ok().flatten();
        let report_path = if report && status == "completed" {
            report_file.or_else(|| Some("demo".to_string()))
        } else {
            None
        };
        let stage = if let Some(ref e) = error_msg {
            format!("Failed · {e}")
        } else if report_path.as_deref().is_some_and(|p| p != "demo") {
            format!("Completed ({model}) · {ticks}s")
        } else {
            format!("Simulation · {status} · {ticks}/12")
        };
        Ok(
            json!({"id":r.get::<_,i64>(0)?.to_string(),"input":r.get::<_,String>(1)?,"output":r.get::<_,String>(2)?,
  "device":r.get::<_,String>(3)?,"model":model,"status":status,"stage":stage,
  "elapsed_seconds":ticks,"report_path":report_path,"error":error_msg,
  "created_at":r.get::<_,String>(7)?,"started_timestamp":r.get::<_,Option<i64>>(8)?}),
        )
    }
    fn get(&self, id: i64) -> Result<Value> {
        self.0
            .query_row("SELECT * FROM jobs WHERE id=?", [id], Self::row)
            .map_err(err)
    }
    pub fn page(&self, offset: i64, search: &str) -> Result<Value> {
        let filter = " WHERE instr(lower(name),lower(?1)) OR instr(lower(destination),lower(?1))";
        let total: i64 = self
            .0
            .query_row(
                &format!("SELECT count(*) FROM jobs{filter}"),
                [search],
                |r| r.get(0),
            )
            .map_err(err)?;
        let offset = offset.max(0).min(((total - 1).max(0) / 50) * 50);
        let mut stmt=self.0.prepare(&format!("SELECT * FROM jobs{filter} ORDER BY CASE status WHEN 'running' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END, CASE WHEN status='queued' THEN id ELSE -id END LIMIT 50 OFFSET ?2")).map_err(err)?;
        let rows = stmt
            .query_map(params![search, offset], Self::row)
            .map_err(err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(err)?;
        Ok(json!({"rows":rows,"total":total,"offset":offset}))
    }
    pub fn change(&self, action: &str, id: i64, data: &Value) -> Result<Value> {
        match action {
            "create" => {
                let field = |k: &str| {
                    data[k]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && s.len() < 1024)
                        .ok_or("Invalid task label")
                };
                let model = data["model"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("esm2-150m");
                self.0.execute("INSERT INTO jobs(name,destination,device,status,ticks,report,model) VALUES(?,?,?,'queued',0,?,?)",params![field("input")?,field("output")?,field("device")?,data["report"].as_bool().unwrap_or(true),model]).map_err(err)?;
                return self.get(self.0.last_insert_rowid());
            }
            "cancel" | "resume" => {
                let sql = if action == "cancel" {
                    "UPDATE jobs SET status='cancelled' WHERE id=? AND status IN ('running','queued')"
                } else {
                    "UPDATE jobs SET status='queued' WHERE id=? AND status IN ('cancelled','interrupted')"
                };
                if self.0.execute(sql, [id]).map_err(err)? == 0 {
                    return Err("Task state changed".into());
                }
            }
            "get" => (),
            _ => return Err("Unknown command".into()),
        }
        self.get(id)
    }
    pub fn active_real_job(&self) -> Result<Option<(i64, String, String, String, String)>> {
        let row = self
            .0
            .query_row(
                "SELECT id, name, destination, device, COALESCE(model, 'esm2-150m') FROM jobs WHERE status='running' LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(err)?;
        if let Some((id, input, output, device, model)) = row {
            if std::path::Path::new(&input).exists() {
                return Ok(Some((id, input, output, device, model)));
            }
        }
        Ok(None)
    }

    pub fn complete_real_job(&self, id: i64, elapsed_s: i64, report_file: &str) -> Result<()> {
        self.0
            .execute(
                "UPDATE jobs SET status='completed', ticks=?2, report_file=?3, error_msg=NULL WHERE id=?1 AND status='running'",
                params![id, elapsed_s, report_file],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn fail_real_job(&self, id: i64, elapsed_s: i64, error_msg: &str) -> Result<()> {
        self.0
            .execute(
                "UPDATE jobs SET status='failed', ticks=?2, error_msg=?3 WHERE id=?1 AND status='running'",
                params![id, elapsed_s, error_msg],
            )
            .map_err(err)?;
        Ok(())
    }

    pub fn tick(&self) -> Result<bool> {
        let active = self
            .0
            .query_row("SELECT id FROM jobs WHERE status='running'", [], |r| {
                r.get::<_, i64>(0)
            })
            .optional()
            .map_err(err)?;
        if let Some(id) = active {
            self.0.execute("UPDATE jobs SET ticks=ticks+1,status=CASE WHEN ticks>=11 THEN 'completed' ELSE 'running' END WHERE id=?",[id]).map_err(err)?;
            Ok(true)
        } else {
            Ok(self.0.execute("UPDATE jobs SET status='running',started=unixepoch()-ticks WHERE id=(SELECT min(id) FROM jobs WHERE status='queued')",[]).map_err(err)?>0)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_persistence() {
        let path = std::env::temp_dir().join(format!(
            "vydra-lab-{}-{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let open = || Store::open(Connection::open(&path).unwrap(), 0).unwrap();
        {
            let s = open();
            add(&s);
            add(&s);
            s.tick().unwrap();
            s.tick().unwrap();
        }
        {
            let s = open();
            assert_eq!(s.get(1).unwrap()["status"], "interrupted");
            assert_eq!(s.get(1).unwrap()["elapsed_seconds"], 1);
            assert_eq!(s.get(2).unwrap()["status"], "queued");
        }
        std::fs::remove_file(path).unwrap();
    }
    fn db() -> Store {
        Store::open(Connection::open_in_memory().unwrap(), 102).unwrap()
    }
    fn add(s: &Store) {
        s.change(
            "create",
            0,
            &json!({"input":"a","output":"b","device":"auto"}),
        )
        .unwrap();
    }
    #[test]
    fn pages() {
        let s = db();
        assert_eq!(
            s.page(100, "").unwrap()["rows"].as_array().unwrap().len(),
            2
        );
        assert_eq!(s.page(0, "Task 102").unwrap()["total"], 1);
        assert_eq!(s.page(0, "' OR 1").unwrap()["total"], 0);
    }
    #[test]
    fn lifecycle() {
        let s = db();
        add(&s);
        add(&s);
        s.tick().unwrap();
        assert_eq!(s.get(103).unwrap()["status"], "running");
        s.change("cancel", 103, &Value::Null).unwrap();
        s.tick().unwrap();
        assert_eq!(s.get(104).unwrap()["status"], "running");
        s.change("resume", 103, &Value::Null).unwrap();
        for _ in 0..12 {
            s.tick().unwrap();
        }
        assert_eq!(s.get(104).unwrap()["status"], "completed");
        assert!(s.change("cancel", 104, &Value::Null).is_err());
        s.tick().unwrap();
        assert_eq!(s.get(103).unwrap()["status"], "running");
    }
    #[test]
    fn restart() {
        let s = db();
        add(&s);
        s.tick().unwrap();
        let s = Store::open(s.0, 0).unwrap();
        assert_eq!(s.get(103).unwrap()["status"], "interrupted");
    }
}
