//! The only things the model can ask for. Its reply is untrusted data.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Error, Result, err};

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    List { path: String },
    Read { path: String, start_line: usize },
    Search { query: String },
    Propose { summary: String, changes: Vec<Edit> },
    Answer { text: String },
}

/// Either `content` (a new file) or `old` and `new` (an exact replacement).
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    Create {
        path: String,
        content: String,
    },
    Replace {
        path: String,
        old: String,
        new: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    action: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    start_line: Option<u64>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    changes: Option<Vec<RawEdit>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEdit {
    path: String,
    #[serde(default)]
    old: Option<String>,
    #[serde(default)]
    new: Option<String>,
}

/// JSON schema sent to the model server, one shape per action so that a small
/// model cannot leave out a required field. `parse` checks everything again.
pub fn schema() -> Value {
    let shape = |action: &str, fields: Value, required: &[&str]| {
        let mut properties = json!({"action": {"type": "string", "enum": [action]}});
        if let (Some(into), Some(from)) = (properties.as_object_mut(), fields.as_object()) {
            into.extend(from.clone());
        }
        let mut all = vec!["action"];
        all.extend(required);
        json!({"type": "object", "properties": properties, "required": all,
               "additionalProperties": false})
    };
    let text = json!({"type": "string"});
    let change = json!({
        "type": "object",
        "properties": {"path": text, "old": text, "new": text},
        "required": ["path", "old", "new"],
        "additionalProperties": false
    });
    json!({"anyOf": [
        shape("list", json!({"path": text}), &["path"]),
        shape("read", json!({"path": text, "start_line": {"type": "integer"}}), &["path"]),
        shape("search", json!({"query": text}), &["query"]),
        shape("answer", json!({"text": text}), &["text"]),
        shape("propose", json!({
            "text": text,
            "changes": {"type": "array", "minItems": 1, "items": change}
        }), &["text", "changes"]),
    ]})
}

fn need(value: Option<String>, field: &str) -> Result<String> {
    value
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| Error(format!("this action needs {field:?}")))
}

pub fn parse(reply: &str) -> Result<Action> {
    let reply: Reply = serde_json::from_str(reply.trim())
        .map_err(|e| Error(format!("reply is not a valid action: {e}")))?;
    Ok(match reply.action.as_str() {
        "list" => Action::List {
            path: reply.path.unwrap_or_default(),
        },
        "read" => Action::Read {
            path: need(reply.path, "path")?,
            start_line: usize::try_from(reply.start_line.unwrap_or(1).max(1)).unwrap_or(1),
        },
        "search" => Action::Search {
            query: need(reply.query, "query")?,
        },
        "answer" => Action::Answer {
            text: need(reply.text, "text")?,
        },
        "propose" => {
            let changes = reply.changes.unwrap_or_default();
            if changes.is_empty() || changes.len() > 20 {
                return err("a proposal needs 1 to 20 changes");
            }
            let changes = changes
                .into_iter()
                .map(|c| {
                    let new = c
                        .new
                        .ok_or_else(|| Error("each change needs \"new\"".into()))?;
                    Ok(match c.old.filter(|old| !old.is_empty()) {
                        Some(old) => Edit::Replace {
                            path: c.path,
                            old,
                            new,
                        },
                        None => Edit::Create {
                            path: c.path,
                            content: new,
                        },
                    })
                })
                .collect::<Result<_>>()?;
            Action::Propose {
                summary: reply.text.unwrap_or_default(),
                changes,
            }
        }
        other => return err(format!("unknown action {other:?}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_action() {
        assert_eq!(
            parse(r#"{"action":"read","path":"a"}"#).unwrap(),
            Action::Read {
                path: "a".into(),
                start_line: 1
            }
        );
        let proposal = parse(
            r#"{"action":"propose","changes":[{"path":"a","old":"x","new":"y"},{"path":"b","old":"","new":""}]}"#,
        )
        .unwrap();
        assert!(matches!(proposal, Action::Propose { changes, .. } if changes.len() == 2));
    }

    #[test]
    fn rejects_everything_else() {
        for reply in [
            "",
            "ok",
            "[]",
            "null",
            r#"{}"#,
            r#"{"action":"shell","text":"rm -rf /"}"#,
            r#"{"action":"answer"}"#,
            r#"{"action":"read"}"#,
            r#"{"action":"answer","text":"x","approve":true}"#,
            r#"{"action":"propose","changes":[]}"#,
            r#"{"action":"propose","changes":[{"path":"a"}]}"#,
            r#"{"action":"propose","changes":[{"path":"a","new":"b","mode":"777"}]}"#,
            r#"```json {"action":"answer","text":"x"} ```"#,
        ] {
            assert!(parse(reply).is_err(), "{reply}");
        }
    }
}
