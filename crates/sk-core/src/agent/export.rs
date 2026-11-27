//! 把 AI 的提案列表写成 CSV / JSON 报告（docs/agent-plan.md §6.3）。
//!
//! 与 `crate::export` 的文件树列不同，提案是「理由 + 类别」的清单，列专门定义在这里。
//! 纯展示数据：不含任何删除执行信息。

use std::io::Write;
use std::path::Path;

use sk_protocol::agent::ProposalItem;

/// CSV 列（含 UTF-8 BOM，RFC 4180，CRLF）。
const CSV_COLUMNS: [&str; 13] = [
    "path",
    "name",
    "type",
    "class",
    "tag",
    "size",
    "disk_size",
    "files",
    "folders",
    "cleanup",
    "confidence",
    "reason",
    "command",
];

/// 转义一个 CSV 字段：含分隔符、引号或换行时用双引号包裹并把内部引号 doubling。
fn csv_field(out: &mut String, value: &str) {
    if value.contains(|c: char| matches!(c, ',' | '"' | '\r' | '\n')) {
        out.push('"');
        for c in value.chars() {
            if c == '"' {
                out.push('"');
            }
            out.push(c);
        }
        out.push('"');
    } else {
        out.push_str(value);
    }
}

/// 生成 CSV 文本（带 BOM；调用方按字节写入）。
fn to_csv(proposals: &[ProposalItem]) -> Vec<u8> {
    let mut s = String::new();
    s.push_str(&CSV_COLUMNS.join(","));
    s.push_str("\r\n");
    for p in proposals {
        let fields = [
            p.path.as_str(),
            p.name.as_str(),
            "提案",
            p.class_name.as_str(),
            p.tag.as_deref().unwrap_or(""),
            &p.size.to_string(),
            &p.alloc.to_string(),
            &p.files.to_string(),
            &p.dirs.to_string(),
            p.cleanup.as_str(),
            p.confidence.as_str(),
            if p.reason.is_empty() { p.note.as_str() } else { p.reason.as_str() },
            p.command.as_str(),
        ];
        for (i, f) in fields.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            csv_field(&mut s, f);
        }
        s.push_str("\r\n");
    }
    let mut out = Vec::with_capacity(s.len() + 3);
    out.extend_from_slice(&[0xEF, 0xBB, 0xBF]); // UTF-8 BOM
    out.extend_from_slice(s.as_bytes());
    out
}

/// 生成 JSON 文本（提案数组，紧凑）。
fn to_json(proposals: &[ProposalItem]) -> Vec<u8> {
    serde_json::to_vec(proposals).unwrap_or_default()
}

/// 按格式把提案写成文件，返回写入字节数。
pub fn write_proposals(
    proposals: &[ProposalItem],
    format: &str,
    path: &Path,
) -> std::io::Result<u64> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = match format {
        "csv" => to_csv(proposals),
        "json" => to_json(proposals),
        "html" => to_html(proposals),
        _ => to_csv(proposals), // 未知格式按 CSV 兜底
    };
    let mut file = std::fs::File::create(path)?;
    file.write_all(&bytes)?;
    Ok(bytes.len() as u64)
}

/// 生成自包含 HTML 报告（内联样式，无脚本）。
fn to_html(proposals: &[ProposalItem]) -> Vec<u8> {
    let mut s = String::from(
        "<!doctype html><meta charset=\"utf-8\"><title>SpaceKnife 清理提案</title>\
<style>body{font:14px system-ui;margin:2rem;color:#222}table{border-collapse:collapse;width:100%}\
th,td{border:1px solid #ccc;padding:6px 8px;text-align:left;vertical-align:top}th{background:#f4f4f4}\
code{font-size:12px}.muted{color:#888}</style><h1>清理提案</h1><table>\
<tr><th>路径</th><th>大小</th><th>类别</th><th>标签</th><th>建议</th><th>理由</th><th>状态</th></tr>",
    );
    for p in proposals {
        let reason = if p.reason.is_empty() { p.note.as_str() } else { p.reason.as_str() };
        let size = format_size(p.alloc);
        let status = if p.staged { "已入篮" } else { "未入篮" };
        let _ = std::fmt::Write::write_fmt(
            &mut s,
            format_args!(
                "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                html_escape(&p.path), size, html_escape(&p.class_name),
                html_escape(p.tag.as_deref().unwrap_or("")), html_escape(&p.cleanup),
                html_escape(reason), status,
            ),
        );
    }
    s.push_str("</table><p class=\"muted\">由 SpaceKnife AI 助手生成；清理命令仅展示，不会执行。</p>");
    s.into_bytes()
}

/// 人类可读的大小（与界面口径一致：1024 进制）。
fn format_size(n: i64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{:.1} {}", v, UNITS[i])
}

/// HTML 文本转义。
fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}
