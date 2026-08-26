//! SSE-декодинг ответов ACP-A2A_gateway.
//!
//! Шлюз отвечает на message/send потоком text/event-stream:
//! ```text
//! data: {"kind":"task-status-update","task_id":"t-1","status":{"state":"working",
//!        "message":{"role":"agent","parts":[{"kind":"text","text":"Привет"}]}},"final":false}
//! id: 1
//! ```
//! Финальное событие несёт `"final":true` и терминальный state
//! (completed|failed|canceled|rejected). Этот модуль собирает поток обратно
//! в плоский Task-JSON того вида, который ожидает `A2aWire::parse_task`.

use serde_json::{json, Map, Value};

/// true, если тело похоже на SSE-поток (или content-type указывает на него).
pub fn looks_like_sse(content_type: &str, body: &str) -> bool {
    content_type.contains("text/event-stream") || body.trim_start().starts_with("data:")
}

fn data_payloads(body: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for chunk in body.split("\n\n") {
        let data: String = chunk
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .map(|l| l.strip_prefix(' ').unwrap_or(l).to_string())
            .collect::<Vec<_>>()
            .join("");
        if data.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(&data) {
            out.push(v);
        }
    }
    out
}

/// Собирает из SSE-потока плоский Task (spec-wire формат).
/// Возвращает None, если в потоке нет ни одного task-события.
pub fn sse_to_task_result(body: &str) -> Option<Value> {
    // Плоский JSON-ответ (не стриминг) — валидируем и возвращаем как есть.
    if !body.trim_start().starts_with("data:") {
        return serde_json::from_str::<Value>(body.trim()).ok();
    }
    let events = data_payloads(body);
    if events.is_empty() {
        return None;
    }

    let mut task_id: Option<String> = None;
    let mut state: Option<String> = None;
    let mut texts: Vec<String> = Vec::new();
    let mut artifacts: Option<Value> = None;
    let mut saw_task_event = false;

    for ev in &events {
        // JSON-RPC-обёртка {result:{...}} — берём внутренности как есть.
        let inner = match ev.get("result") {
            Some(r) => r.clone(),
            None => ev.clone(),
        };

        if inner.get("id").is_some() && inner.get("status").is_some() {
            // Уже готовый плоский Task (нестриминговый ответ шлюза).
            return Some(inner);
        }

        if inner.get("kind").and_then(Value::as_str) != Some("task-status-update") {
            continue;
        }
        saw_task_event = true;

        if task_id.is_none() {
            task_id = inner
                .get("task_id")
                .or_else(|| inner.get("taskId"))
                .and_then(Value::as_str)
                .map(str::to_string);
        }

        if let Some(status) = inner.get("status") {
            if let Some(st) = status.get("state").and_then(Value::as_str) {
                // Последний нефинальный state может быть working; финальный
                // перезапишет его ниже.
                state = Some(st.to_string());
            }
            if let Some(parts) = status
                .pointer("/message/parts")
                .and_then(Value::as_array)
            {
                for p in parts {
                    if let Some(t) = p.get("text").and_then(Value::as_str) {
                        if !t.is_empty() {
                            texts.push(t.to_string());
                        }
                    }
                }
            }
        }
        if let Some(arts) = inner.get("artifacts") {
            artifacts = Some(arts.clone());
        }
    }

    if !saw_task_event {
        return None;
    }

    let mut status = Map::new();
    status.insert(
        "state".to_string(),
        json!(state.unwrap_or_else(|| "working".to_string())),
    );
    status.insert(
        "message".to_string(),
        json!({ "parts": [{ "kind": "text", "text": texts.join("") }] }),
    );

    let mut task = Map::new();
    task.insert("id".to_string(), json!(task_id.unwrap_or_default()));
    task.insert("status".to_string(), Value::Object(status));
    if let Some(arts) = artifacts {
        task.insert("artifacts".to_string(), arts);
    }
    Some(Value::Object(task))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = concat!(
        "data: {\"kind\":\"task-status-update\",\"task_id\":\"t-1\",\"status\":{\"state\":\"working\",\"message\":{\"role\":\"agent\",\"parts\":[{\"kind\":\"text\",\"text\":\"Привет\"}]}},\"final\":false}\n",
        "id: 1\n",
        "\n",
        "data: {\"kind\":\"task-status-update\",\"task_id\":\"t-1\",\"status\":{\"state\":\"completed\",\"message\":null,\"final\":true}}\n",
        "id: 2\n\n"
    );

    #[test]
    fn detects_sse() {
        assert!(looks_like_sse("text/event-stream", ""));
        assert!(looks_like_sse("", "data: {...}\n"));
        assert!(!looks_like_sse("application/json", "{\"result\":1}"));
    }

    #[test]
    fn reconstructs_flat_task_from_stream() {
        let result = sse_to_task_result(STREAM).expect("task expected");
        assert_eq!(result["id"], "t-1");
        assert_eq!(result["status"]["state"], "completed");
        assert_eq!(result["status"]["message"]["parts"][0]["text"], "Привет");
    }

    #[test]
    fn passthrough_flat_task() {
        let flat = json!({"id":"t-2","context_id":"c","status":{"state":"completed"}});
        let parsed = sse_to_task_result(&serde_json::to_string(&flat).unwrap()).unwrap();
        assert_eq!(parsed["id"], "t-2");
    }

    #[test]
    fn empty_stream_is_none() {
        assert!(sse_to_task_result("").is_none());
    }
}
