// SPDX-License-Identifier: AGPL-3.0-only
//! Approve only the installed Tandem commands, using Codex's own hashes and config writer.
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn pending(list: &Value, file: &Path, command: &str) -> Result<Map<String, Value>> {
    let hooks = list["data"][0]["hooks"]
        .as_array()
        .context("missing hooks")?;
    let mut edits = Map::new();
    let mut events = vec![
        "preToolUse",
        "postToolUse",
        "permissionRequest",
        "userPromptSubmit",
        "stop",
        "interrupt",
        "sessionEnd",
    ];
    for h in hooks {
        if h["source"] != "user" || h["sourcePath"] != json!(file) || h["command"] != command {
            continue;
        }
        ensure!(h["enabled"] == true && h["handlerType"] == "command" && h["isManaged"] == false);
        let index = events
            .iter()
            .position(|e| h["eventName"] == *e)
            .context("unexpected event")?;
        events.swap_remove(index);
        if h["trustStatus"] == "trusted" {
            continue;
        }
        ensure!(h["trustStatus"] == "untrusted");
        let key = h["key"].as_str().context("missing key")?;
        ensure!(key.starts_with(&format!("{}:", file.display())));
        let hash = h["currentHash"].as_str().context("missing hash")?;
        ensure!(!hash.is_empty());
        ensure!(
            edits
                .insert(key.into(), json!({"trusted_hash":hash}))
                .is_none()
        );
    }
    ensure!(events.is_empty());
    Ok(edits)
}

async fn exchange(
    input: &mut tokio::process::ChildStdin,
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    request: Value,
) -> Result<Value> {
    input.write_all(format!("{request}\n").as_bytes()).await?;
    while let Some(line) = lines.next_line().await? {
        let mut response: Value = serde_json::from_str(&line)?;
        if response["id"] == request["id"] {
            ensure!(response.get("error").is_none());
            return Ok(response["result"].take());
        }
    }
    anyhow::bail!("Codex exited")
}

async fn session(home: &Path, file: &Path, command: &str, write: bool) -> Result<bool> {
    let mut child = tokio::process::Command::new("codex")
        .arg("app-server")
        .current_dir(home)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    exchange(
        &mut input,
        &mut lines,
        json!({
            "id":1,"method":"initialize","params":{
                "clientInfo":{"name":"tandem","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"experimentalApi":true}
            }
        }),
    )
    .await?;
    input.write_all(b"{\"method\":\"initialized\"}\n").await?;
    let list = exchange(
        &mut input,
        &mut lines,
        json!({
            "id":2,"method":"hooks/list","params":{"cwds":[home]}
        }),
    )
    .await?;
    let edits = pending(&list, file, command)?;
    if edits.is_empty() || !write {
        return Ok(edits.is_empty());
    }
    let saved = exchange(
        &mut input,
        &mut lines,
        json!({
            "id":3,"method":"config/batchWrite","params":{
                "edits":[{"keyPath":"hooks.state","mergeStrategy":"upsert","value":edits}],
                "reloadUserConfig":true
            }
        }),
    )
    .await?;
    ensure!(saved["status"] == "ok");
    Ok(false)
}

pub async fn trusted(home: &Path, file: &Path, command: &str, approve: bool) -> Result<bool> {
    let run = async {
        if session(home, file, command, approve).await? {
            return Ok(true);
        }
        if !approve {
            return Ok(false);
        }
        session(home, file, command, false).await
    };
    tokio::time::timeout(Duration::from_secs(8), run).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_enabled_tandem_commands_in_the_user_file_are_approved() {
        let events = [
            "preToolUse",
            "postToolUse",
            "permissionRequest",
            "userPromptSubmit",
            "stop",
            "interrupt",
            "sessionEnd",
        ];
        let mut hooks: Vec<_> = events.iter().map(|event| json!({
            "eventName":event,"key":format!("hooks.json:{event}:0:0"),
            "command":"tandem","handlerType":"command","source":"user","sourcePath":"hooks.json",
            "enabled":true,"isManaged":false,"trustStatus":"untrusted","currentHash":"example"
        })).collect();
        hooks[0]["trustStatus"] = json!("trusted");
        let mut other = hooks[1].clone();
        other["command"] = json!("unrelated");
        hooks.push(other);
        let check = |hooks: &[Value]| {
            pending(
                &json!({"data":[{"hooks":hooks}]}),
                Path::new("hooks.json"),
                "tandem",
            )
        };
        assert_eq!(check(&hooks).unwrap().len(), 6);
        for (key, value) in [
            ("enabled", json!(false)),
            ("isManaged", json!(true)),
            ("command", json!("tandem && other")),
            ("sourcePath", json!("project/hooks.json")),
            ("trustStatus", json!("modified")),
        ] {
            let mut changed = hooks.clone();
            changed[1][key] = value;
            assert!(check(&changed).is_err());
        }
    }
}
