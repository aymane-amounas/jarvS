//! The one network connection jarvS makes: plain HTTP to a model server on this
//! machine. No proxy, no redirects, no cloud-backed models.

use std::io::{BufRead, BufReader};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use serde_json::{Value, json};

use crate::{Error, Result, err};

const RESPONSE_LIMIT: u64 = 4_000_000;

/// Turn a configured endpoint into a loopback base URL, or refuse it.
pub fn local_url(endpoint: &str) -> Result<String> {
    let refused = || {
        Error(format!(
            "endpoint {endpoint:?} refused: only http://<loopback address>:<port> is allowed"
        ))
    };
    let rest = endpoint.strip_prefix("http://").ok_or_else(refused)?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let rest = match rest.strip_prefix("localhost:") {
        Some(port) => format!("127.0.0.1:{port}"),
        None => rest.to_string(),
    };
    let addr: SocketAddr = rest.parse().map_err(|_| refused())?;
    let loopback = match addr.ip() {
        IpAddr::V4(ip) => ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback(),
    };
    if !loopback || addr.port() == 0 {
        return Err(refused());
    }
    Ok(format!("http://{addr}"))
}

fn is_remote(name: &str, details: &Value) -> bool {
    let set = |key: &str| {
        details
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty())
    };
    set("remote_host")
        || set("remote_model")
        || name.ends_with("-cloud")
        || name.ends_with(":cloud")
}

#[derive(Clone)]
pub struct Ollama {
    base: String,
    agent: ureq::Agent,
}

impl Ollama {
    pub fn new(endpoint: &str) -> Result<Self> {
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into();
        Ok(Self {
            base: local_url(endpoint)?,
            agent,
        })
    }

    fn request(&self, path: &str, body: Option<&Value>) -> Result<Value> {
        let url = format!("{}{path}", self.base);
        let response = match body {
            Some(body) => self
                .agent
                .post(&url)
                .config()
                // Generating is slow on small machines; the run's own budget
                // stops it. Everything else must answer quickly.
                .timeout_global(Some(Duration::from_secs(if path == "/api/chat" {
                    86_400
                } else {
                    15
                })))
                .build()
                .header("content-type", "application/json")
                .send(body.to_string()),
            None => self.agent.get(&url).call(),
        };
        let mut response = response.map_err(|e| {
            Error(format!(
                "cannot reach Ollama at {}: {e}. Is it running (`ollama serve`)?",
                self.base
            ))
        })?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(RESPONSE_LIMIT)
            .read_to_string()
            .map_err(|e| Error(format!("bad response from Ollama: {e}")))?;
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status != 200 {
            let why = value["error"].as_str().unwrap_or("no detail");
            return err(format!("Ollama returned HTTP {status}: {why}"));
        }
        if value.is_null() {
            return err("Ollama returned something that is not JSON");
        }
        Ok(value)
    }

    /// Names of the models stored on this machine.
    pub fn local_models(&self) -> Result<Vec<String>> {
        let tags = self.request("/api/tags", None)?;
        let models = tags["models"]
            .as_array()
            .ok_or_else(|| Error("Ollama did not return a model list".into()))?;
        Ok(models
            .iter()
            .filter_map(|m| {
                let name = m["name"].as_str()?;
                (!is_remote(name, m)).then(|| name.to_string())
            })
            .collect())
    }

    /// Fails unless `model` is present and runs on this machine.
    pub fn check_model(&self, model: &str) -> Result<()> {
        let details = self
            .request("/api/show", Some(&json!({"model": model})))
            .map_err(|e| Error(format!("model {model:?}: {e}")))?;
        if is_remote(model, &details) {
            return err(format!(
                "model {model:?} runs in the cloud; jarvS only uses local models"
            ));
        }
        Ok(())
    }

    /// One reply constrained to `schema`. The text is still untrusted.
    pub fn chat(&self, model: &str, messages: &[Value], schema: &Value) -> Result<String> {
        let body = json!({
            "model": model,
            "messages": messages,
            "stream": false,
            "think": false,
            "format": schema,
            "options": {"temperature": 0, "num_ctx": 16384, "num_predict": 4096},
        });
        let reply = self.request("/api/chat", Some(&body))?;
        if is_remote(model, &reply) {
            return err("the reply came from a remote model; refused");
        }
        reply["message"]["content"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| Error("Ollama reply has no message".into()))
    }

    /// Download a model, reporting each status line.
    pub fn pull(&self, model: &str, mut progress: impl FnMut(&str, u64, u64)) -> Result<()> {
        let mut response = self
            .agent
            .post(&format!("{}/api/pull", self.base))
            .config()
            .timeout_global(None)
            .build()
            .header("content-type", "application/json")
            .send(json!({"model": model}).to_string())
            .map_err(|e| Error(format!("cannot reach Ollama: {e}")))?;
        let reader = BufReader::new(response.body_mut().as_reader());
        let mut last = String::new();
        for line in reader.lines() {
            let value: Value = serde_json::from_str(&line?)?;
            if let Some(error) = value["error"].as_str() {
                return err(format!("pull failed: {error}"));
            }
            last = value["status"].as_str().unwrap_or("").to_string();
            progress(
                &last,
                value["completed"].as_u64().unwrap_or(0),
                value["total"].as_u64().unwrap_or(0),
            );
        }
        if last != "success" {
            return err("pull ended before it succeeded");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_endpoints() {
        assert_eq!(
            local_url("http://localhost:11434/").unwrap(),
            "http://127.0.0.1:11434"
        );
        assert!(local_url("http://127.0.0.5:1").is_ok());
        assert!(local_url("http://[::1]:11434").is_ok());
        for bad in [
            "https://127.0.0.1:11434",
            "http://10.0.0.1:11434",
            "http://169.254.169.254:80",
            "http://example.com:11434",
            "http://localhost.evil.com:80",
            "http://127.0.0.1",
            "http://127.0.0.1:11434/api",
            "http://user@127.0.0.1:11434",
            "http://0.0.0.0:11434",
        ] {
            assert!(local_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn cloud_models_are_remote() {
        assert!(is_remote("gpt-oss:120b-cloud", &json!({})));
        assert!(is_remote("x:cloud", &json!({})));
        assert!(is_remote(
            "x",
            &json!({"remote_host": "https://ollama.com"})
        ));
        assert!(!is_remote("qwen2.5-coder:3b", &json!({"remote_host": ""})));
    }
}
