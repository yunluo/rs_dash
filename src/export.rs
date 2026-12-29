//! 消息导出：JSON / CSV。
//!
//! 导出 `AppState.entries` 中的全部消息（最多 5000 条，payload 已按 64KB 截断）。
//! 字段沿用原版 mqtt_dash 的 `id/time/topic/payload`，并以 `direction` 标明收发
//! 方向（原版无方向字段；本项目发布/订阅固定 QoS 0，不再输出恒为 0 的 `qos`）。

use crate::state::MsgEntry;
use serde::Serialize;
use std::collections::VecDeque;
use std::io::Write as _;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Json,
    Csv,
}

impl ExportFormat {
    /// 对话框草稿里存的是字符串键（"json"/"csv"），未知值按 JSON 处理。
    pub fn from_key(key: &str) -> Self {
        if key.eq_ignore_ascii_case("csv") {
            Self::Csv
        } else {
            Self::Json
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
        }
    }

    pub fn extension(self) -> &'static str {
        self.key()
    }

    pub fn filter_name(self) -> &'static str {
        match self {
            Self::Json => "JSON 文件",
            Self::Csv => "CSV 文件",
        }
    }
}

#[derive(Serialize)]
struct ExportItem<'a> {
    id: u64,
    // 时间在导出时才格式化（MsgEntry.time 是紧凑的 DateTime）
    time: String,
    topic: &'a str,
    payload: &'a str,
    direction: &'static str,
}

impl<'a> From<&'a MsgEntry> for ExportItem<'a> {
    fn from(e: &'a MsgEntry) -> Self {
        Self {
            id: e.id,
            time: e.time.timestamp(),
            topic: &e.topic,
            payload: &e.payload,
            direction: if e.sent { "sent" } else { "received" },
        }
    }
}

/// JSON 数组（pretty 格式，UTF-8 无 BOM），流式写入 `w`：
/// 序列化直接进 writer，不在内存里拼整份大字符串（日志最大 16MB 级）。
pub fn write_json(
    w: &mut impl std::io::Write,
    entries: &VecDeque<MsgEntry>,
) -> serde_json::Result<()> {
    let items: Vec<ExportItem<'_>> = entries.iter().map(ExportItem::from).collect();
    serde_json::to_writer_pretty(w, &items)
}

/// JSON 全量拼到 String（仅测试断言用；正式导出走 write_json 流式写文件）。
#[cfg(test)]
pub fn to_json(entries: &VecDeque<MsgEntry>) -> String {
    let mut buf = Vec::new();
    if write_json(&mut buf, entries).is_err() {
        return "[]".to_string();
    }
    String::from_utf8(buf).unwrap_or_else(|_| "[]".to_string())
}

/// CSV 字段转义（追加式，不拷贝整段字段）：
/// 含逗号/双引号/换行时整体加引号，内部双引号翻倍。
fn write_escaped_csv(w: &mut impl std::io::Write, field: &str) -> std::io::Result<()> {
    if field.contains([',', '"', '\n', '\r']) {
        w.write_all(b"\"")?;
        let bytes = field.as_bytes();
        let mut start = 0;
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'"' {
                w.write_all(&bytes[start..=i])?;
                w.write_all(b"\"")?; // " → ""
                start = i + 1;
            }
        }
        w.write_all(&bytes[start..])?;
        w.write_all(b"\"")?;
    } else {
        w.write_all(field.as_bytes())?;
    }
    Ok(())
}

/// CSV 流式写入：带 UTF-8 BOM（Excel 直接打开不乱码），CRLF 行尾。
pub fn write_csv(
    w: &mut impl std::io::Write,
    entries: &VecDeque<MsgEntry>,
) -> std::io::Result<()> {
    w.write_all("\u{feff}id,time,direction,topic,payload\r\n".as_bytes())?;
    for e in entries {
        write!(w, "{},", e.id)?;
        write_escaped_csv(w, &e.time.timestamp())?;
        w.write_all(b",")?;
        w.write_all(if e.sent { b"sent" } else { b"received" })?;
        w.write_all(b",")?;
        write_escaped_csv(w, &e.topic)?;
        w.write_all(b",")?;
        write_escaped_csv(w, &e.payload)?;
        w.write_all(b"\r\n")?;
    }
    Ok(())
}

/// CSV 全量拼到 String（仅测试断言用；正式导出走 write_csv 流式写文件）。
#[cfg(test)]
pub fn to_csv(entries: &VecDeque<MsgEntry>) -> String {
    let mut buf = Vec::new();
    let _ = write_csv(&mut buf, entries);
    // write_csv 只写合法 UTF-8 字节（BOM + 原文字段），转换不会失败
    String::from_utf8(buf).unwrap_or_default()
}

/// 导出到文件；保存对话框未写扩展名时补默认扩展名。
pub fn with_default_extension(path: &mut std::path::PathBuf, format: ExportFormat) {
    if path.extension().is_none() {
        path.set_extension(format.extension());
    }
}

/// 流式写入文件，返回导出的消息条数：
/// 序列化经 BufWriter 直接落盘，内存峰值与日志总量无关（原来要整份拼出大字符串，
/// 最坏 16MB 级，且发生在 UI 线程上）。
pub fn export_to_file(
    path: &Path,
    entries: &VecDeque<MsgEntry>,
    format: ExportFormat,
) -> anyhow::Result<usize> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file = std::fs::File::create(path)?;
    let mut w = std::io::BufWriter::new(file);
    match format {
        ExportFormat::Json => write_json(&mut w, entries)?,
        ExportFormat::Csv => write_csv(&mut w, entries)?,
    }
    w.flush()?;
    let n = entries.len();
    log::info!(
        "导出 {} 条消息至 {} ({})",
        n,
        path.display(),
        format.key()
    );
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::{
        export_to_file, to_csv, to_json, with_default_extension, ExportFormat,
    };
    use crate::state::MsgEntry;
    use std::collections::VecDeque;
    use std::path::PathBuf;

    fn entry(id: u64, sent: bool, topic: &str, payload: &str) -> MsgEntry {
        MsgEntry {
            id,
            time: crate::time_util::DateTime {
                year: 2026,
                month: 12,
                day: 18,
                hour: 10,
                minute: 0,
                second: 0,
                millis: 0,
            },
            topic: topic.to_string(),
            payload: payload.to_string(),
            sent,
        }
    }

    #[test]
    fn json_exports_all_fields_and_keeps_unicode() {
        let mut entries = VecDeque::new();
        entries.push_back(entry(1, true, "cmd/request", "{\"a\":\"中文\"}"));
        entries.push_back(entry(2, false, "cmd/request/result", "ok"));
        let text = to_json(&entries);
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        let arr = parsed.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["id"], 1);
        assert_eq!(arr[0]["direction"], "sent");
        assert_eq!(arr[0]["payload"], "{\"a\":\"中文\"}");
        assert_eq!(arr[1]["direction"], "received");
        assert_eq!(arr[1]["topic"], "cmd/request/result");
    }

    #[test]
    fn csv_has_bom_header_and_escapes_fields() {
        let mut entries = VecDeque::new();
        entries.push_back(entry(7, false, "a/b", "line1\nline2"));
        entries.push_back(entry(8, true, "t/\"q\"", "x,y"));
        let text = to_csv(&entries);
        assert!(text.starts_with('\u{feff}'), "CSV 应以 UTF-8 BOM 开头");
        let body = text.trim_start_matches('\u{feff}');
        let mut lines = body.split("\r\n");
        assert_eq!(lines.next(), Some("id,time,direction,topic,payload"));
        assert_eq!(
            lines.next(),
            Some("7,2026-12-18 10:00:00,received,a/b,\"line1\nline2\"")
        );
        assert_eq!(
            lines.next(),
            Some("8,2026-12-18 10:00:00,sent,\"t/\"\"q\"\"\",\"x,y\"")
        );
        assert_eq!(lines.next(), Some(""));
    }

    #[test]
    fn export_to_file_writes_json_and_csv() {
        let dir = std::env::temp_dir().join("rs_dash_test_export");
        std::fs::create_dir_all(&dir).unwrap();
        let mut entries = VecDeque::new();
        entries.push_back(entry(1, false, "t", "p"));

        let json_path = dir.join("out.json");
        assert_eq!(export_to_file(&json_path, &entries, ExportFormat::Json).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(&json_path).unwrap(), to_json(&entries));

        let csv_path = dir.join("out.csv");
        assert_eq!(export_to_file(&csv_path, &entries, ExportFormat::Csv).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(&csv_path).unwrap(), to_csv(&entries));

        // 缺失扩展名时补默认扩展名；已有扩展名保持不动
        let mut no_ext = PathBuf::from("report");
        with_default_extension(&mut no_ext, ExportFormat::Csv);
        assert_eq!(no_ext.extension().and_then(|e| e.to_str()), Some("csv"));
        let mut typed = PathBuf::from("report.txt");
        with_default_extension(&mut typed, ExportFormat::Json);
        assert_eq!(typed.extension().and_then(|e| e.to_str()), Some("txt"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_key_roundtrip() {
        assert_eq!(ExportFormat::from_key("json"), ExportFormat::Json);
        assert_eq!(ExportFormat::from_key("CSV"), ExportFormat::Csv);
        assert_eq!(ExportFormat::from_key(""), ExportFormat::Json);
        assert_eq!(ExportFormat::Csv.key(), "csv");
        assert_eq!(ExportFormat::Json.extension(), "json");
    }
}
