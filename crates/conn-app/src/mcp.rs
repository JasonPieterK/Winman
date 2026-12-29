//! AI access: `conn --mcp` answers an assistant on this PC over its standard
//! input and output (the Model Context Protocol). It only reads, it is off
//! until you switch it on, and it never hands out file paths, user names,
//! command lines or network addresses.

use std::io::{self, BufRead, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use conn_core::saved::{self, Settings};
use conn_core::{App, Sampler, history};
use serde_json::{Value, json};

const OFF: &str = "AI access is off. Turn it on in Conn: Settings, AI access.";

/// Name and what it answers. The one argument some take is named after it.
const TOOLS: [(&str, &str, Option<&str>); 11] = [
    (
        "overview",
        "CPU, memory, GPU, disk and network use now",
        None,
    ),
    ("top_cpu", "The apps using the most CPU now", None),
    ("top_memory", "The apps using the most memory now", None),
    (
        "top_disk",
        "The apps reading and writing the most now",
        None,
    ),
    ("top_gpu", "The apps using the most GPU now", None),
    ("find_app", "What one app is using now", Some("name")),
    (
        "app_processes",
        "One app's processes and their use",
        Some("name"),
    ),
    ("hardware", "Processor, memory and graphics card", None),
    ("drives", "Drive sizes, free space and health", None),
    (
        "history",
        "Averages and peaks of the last hours Conn ran",
        Some("hours"),
    ),
    ("saved_limits", "The limits saved for apps in Conn", None),
];

fn allowed() -> bool {
    std::fs::read_to_string(saved::settings_file())
        .is_ok_and(|text| Settings::from_text(&text).ai_access)
}

fn gigabytes(bytes: u64) -> f64 {
    (bytes as f64 / f64::from(1 << 30) * 100.0).round() / 100.0
}

fn percent(value: f32) -> f64 {
    (f64::from(value) * 10.0).round() / 10.0
}

fn app_line(app: &App) -> Value {
    json!({
        "app": app.name,
        "processes": app.procs.len(),
        "cpu_percent": percent(app.cpu),
        "memory_gb": gigabytes(app.ram),
        "disk_bytes_per_second": app.disk,
        "gpu_percent": app.gpu.map(percent),
    })
}

fn top(mut apps: Vec<App>, by: impl Fn(&App) -> f64) -> Value {
    apps.sort_by(|a, b| by(b).total_cmp(&by(a)));
    apps.iter().take(10).map(app_line).collect()
}

fn run_tool(sampler: &mut Sampler, name: &str, args: &Value) -> Result<Value, String> {
    sampler.sample();
    std::thread::sleep(Duration::from_millis(600));
    let (reading, apps) = sampler.sample();
    let wanted = || {
        let text = args["name"].as_str().unwrap_or("").trim().to_lowercase();
        if text.is_empty() {
            return Err("Say which app, in \"name\".".to_owned());
        }
        Ok(apps
            .iter()
            .filter(move |a| a.name.to_lowercase().contains(&text) || a.key.contains(&text)))
    };
    Ok(match name {
        "overview" => json!({
            "cpu_percent": percent(reading.cpu),
            "memory_used_gb": gigabytes(reading.ram),
            "memory_total_gb": gigabytes(reading.ram_total),
            "gpu_percent": reading.gpu.map(percent),
            "gpu_memory_gb": reading.vram.map(gigabytes),
            "disk_bytes_per_second": reading.disk,
            "network_bytes_per_second": reading.net,
        }),
        "top_cpu" => top(apps, |a| f64::from(a.cpu)),
        "top_memory" => top(apps, |a| a.ram as f64),
        "top_disk" => top(apps, |a| a.disk as f64),
        "top_gpu" => top(apps, |a| f64::from(a.gpu.unwrap_or(0.0))),
        "find_app" => wanted()?.take(10).map(app_line).collect(),
        "app_processes" => wanted()?
            .take(3)
            .map(|a| {
                json!({
                    "app": a.name,
                    "processes": a.procs.iter().take(100).map(|p| json!({
                        "pid": p.pid,
                        "cpu_percent": percent(p.cpu),
                        "memory_gb": gigabytes(p.ram),
                    })).collect::<Vec<_>>(),
                })
            })
            .collect(),
        "hardware" => {
            let machine = sampler.machine();
            json!({
                "processor": machine.cpu_name,
                "cores": machine.cores,
                "threads": machine.threads.len(),
                "memory_gb": gigabytes(machine.ram_total),
                "graphics_card": sampler.gpu_name(),
            })
        }
        "drives" => sampler
            .machine()
            .disks
            .iter()
            .map(|d| {
                json!({
                    "drive": d.mount,
                    "kind": d.kind,
                    "size_gb": gigabytes(d.total),
                    "free_gb": gigabytes(d.free),
                    "temperature_c": d.temperature,
                    "life_used_percent": d.health.and_then(|h| h.used),
                    "drive_reports_a_problem": d.health.map(|h| h.warning),
                })
            })
            .collect(),
        "history" => {
            let hours = args["hours"].as_f64().unwrap_or(1.0).clamp(0.1, 720.0);
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let since = now.saturating_sub((hours * 3600.0) as u64);
            let settings = saved::Settings::from_text(
                &std::fs::read_to_string(saved::settings_file()).unwrap_or_default(),
            );
            let file = history::location(&settings.history_folder);
            let records: Vec<_> =
                history::load(&file, now, history::keep_for(settings.history_days))
                    .into_iter()
                    .filter(|r| r.time >= since)
                    .collect();
            let count = records.len().max(1) as f32;
            let average =
                |f: fn(&history::Record) -> f32| records.iter().map(f).sum::<f32>() / count;
            let peak = |f: fn(&history::Record) -> f32| records.iter().map(f).fold(0.0, f32::max);
            json!({
                "readings": records.len(),
                "cpu_percent_average": percent(average(|r| r.cpu)),
                "cpu_percent_peak": percent(peak(|r| r.cpu)),
                "gpu_percent_average": percent(average(|r| r.gpu)),
                "memory_gb_peak": gigabytes(records.iter().map(|r| r.ram).max().unwrap_or(0)),
            })
        }
        "saved_limits" => {
            let cores = sampler.logical_cores();
            let text = std::fs::read_to_string(saved::apps_file()).unwrap_or_default();
            saved::apps_from_text(&text, cores)
                .iter()
                .map(|(key, value)| json!({ "app": key, "limits": value.limits.summary() }))
                .collect()
        }
        other => return Err(format!("There is no tool named {other}.")),
    })
}

fn tool_list() -> Value {
    TOOLS
        .iter()
        .map(|(name, about, argument)| {
            let properties = match argument {
                Some("hours") => json!({ "hours": { "type": "number" } }),
                Some(other) => json!({ *other: { "type": "string" } }),
                None => json!({}),
            };
            json!({
                "name": name,
                "description": about,
                "inputSchema": { "type": "object", "properties": properties },
                "annotations": { "readOnlyHint": true },
            })
        })
        .collect()
}

/// The answer to one message, or `None` for a notice that wants no answer.
fn answer(sampler: &mut Sampler, line: &str, on: bool) -> Option<Value> {
    let message: Value = serde_json::from_str(line).ok()?;
    let id = message.get("id")?.clone();
    let result = match message["method"].as_str()? {
        "initialize" => json!({
            "protocolVersion": message["params"]["protocolVersion"]
                .as_str()
                .unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "conn", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let name = message["params"]["name"].as_str().unwrap_or("");
            let done = if on {
                run_tool(sampler, name, &message["params"]["arguments"])
            } else {
                Err(OFF.to_owned())
            };
            let (text, failed) = match done {
                Ok(value) => (value.to_string(), false),
                Err(why) => (why, true),
            };
            json!({ "content": [{ "type": "text", "text": text }], "isError": failed })
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": "Method not found" },
            }));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

pub fn serve() {
    let mut sampler = Sampler::new();
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        // Asked each time, so switching it off works at once.
        if let Some(reply) = answer(&mut sampler, &line, allowed())
            && writeln!(out, "{reply}").and_then(|()| out.flush()).is_err()
        {
            break;
        }
    }
}

/// What to paste into an assistant's settings.
pub fn setup() -> String {
    let program = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "conn.exe".to_owned());
    let text = json!({ "mcpServers": { "conn": { "command": program, "args": ["--mcp"] } } });
    serde_json::to_string_pretty(&text).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_nothing_until_switched_on() {
        let mut sampler = Sampler::new();
        let ask = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"overview"}}"#;
        let reply = answer(&mut sampler, ask, false).unwrap();
        assert_eq!(reply["result"]["isError"], true);
        assert_eq!(reply["result"]["content"][0]["text"], OFF);
        let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let reply = answer(&mut sampler, list, false).unwrap();
        assert_eq!(reply["result"]["tools"].as_array().unwrap().len(), 11);
        assert!(
            answer(
                &mut sampler,
                r#"{"method":"notifications/initialized"}"#,
                true
            )
            .is_none()
        );
    }

    #[test]
    fn answers_carry_no_paths() {
        let mut sampler = Sampler::new();
        let ask =
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"top_memory"}}"#;
        let reply = answer(&mut sampler, ask, true).unwrap();
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("memory_gb"));
        assert!(!text.contains(":\\") && !text.contains("/usr/"));
    }
}
