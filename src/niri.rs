use crate::ipc;
use serde_json::{Value, json};
use std::{collections::HashMap, io};

#[derive(Clone)]
pub struct Hint {
    pub id: u64,
    pub output: String,
    pub title: String,
    pub label: String,
    pub is_focused: bool,
}

pub fn read_hints() -> io::Result<Vec<Hint>> {
    let windows = query("Windows")?;
    let windows = windows
        .as_array()
        .ok_or_else(|| invalid_response("Windows"))?;
    let workspaces = query("Workspaces")?;
    let workspaces = workspaces
        .as_array()
        .ok_or_else(|| invalid_response("Workspaces"))?;
    let focused_id = windows
        .iter()
        .find(|window| window.get("is_focused").and_then(Value::as_bool) == Some(true))
        .and_then(|window| window.get("id"))
        .and_then(Value::as_u64)
        .or_else(|| focused_workspace_window(workspaces));
    let outputs = query("Outputs")?;
    let output_x: HashMap<String, i64> = outputs
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, output)| {
            Some((name.clone(), output.get("logical")?.get("x")?.as_i64()?))
        })
        .collect();
    let workspace_info: HashMap<u64, (String, u64)> = workspaces
        .iter()
        .filter_map(|ws| {
            Some((
                ws.get("id")?.as_u64()?,
                (
                    ws.get("output")?.as_str()?.to_owned(),
                    ws.get("idx")?.as_u64()?,
                ),
            ))
        })
        .collect();

    let mut entries: Vec<_> = windows
        .iter()
        .filter_map(|w| {
            let id = w.get("id")?.as_u64()?;
            let ws = w.get("workspace_id")?.as_u64()?;
            let (output, workspace_idx) = workspace_info.get(&ws)?.clone();
            let layout = w.get("layout")?;
            let tile = layout
                .get("pos_in_scrolling_layout")
                .and_then(Value::as_array);
            let column = tile
                .and_then(|t| t.first())
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let row = tile
                .and_then(|t| t.get(1))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let title = w
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| w.get("app_id").and_then(Value::as_str))
                .unwrap_or("Window")
                .to_owned();
            let sort_key = (
                *output_x.get(&output).unwrap_or(&i64::MAX),
                workspace_idx,
                column,
                row,
                id,
            );
            Some((
                sort_key,
                Hint {
                    id,
                    output,
                    title: format!("WS {workspace_idx} · {title}"),
                    label: String::new(),
                    is_focused: focused_id == Some(id),
                },
            ))
        })
        .collect();
    entries.sort_by_key(|(key, _)| *key);
    Ok(entries
        .into_iter()
        .enumerate()
        .map(|(i, (_, mut hint))| {
            hint.label = (i + 1).to_string();
            hint
        })
        .collect())
}

pub fn focus_hint(input: &str, hints: &[Hint]) -> bool {
    let Some(hint) = input
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| hints.get(i))
    else {
        return false;
    };
    match action(json!({"FocusWindow": {"id": hint.id}})) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("niri-hints: could not focus window: {error}");
            false
        }
    }
}

pub fn action(action: Value) -> io::Result<()> {
    if ipc::request(json!({"Action": action}))? != "Handled" {
        return Err(invalid_response("Action"));
    }
    Ok(())
}

fn invalid_response(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid {name} response"),
    )
}

fn query(name: &str) -> io::Result<Value> {
    ipc::request(Value::from(name))?
        .get(name)
        .cloned()
        .ok_or_else(|| invalid_response(name))
}

#[derive(Default)]
pub struct OverviewState {
    active_windows: HashMap<u64, Option<u64>>,
    focused_workspace: Option<u64>,
    pub is_open: Option<bool>,
}

impl OverviewState {
    pub fn current_window(&self) -> Option<u64> {
        self.active_windows
            .get(&self.focused_workspace?)
            .copied()
            .flatten()
    }

    pub fn update(&mut self, event: &Value) {
        if let Some(workspaces) = event
            .get("WorkspacesChanged")
            .and_then(|event| event.get("workspaces"))
            .and_then(Value::as_array)
        {
            self.active_windows.clear();
            self.focused_workspace = None;
            for workspace in workspaces {
                if let Some(id) = workspace.get("id").and_then(Value::as_u64) {
                    self.active_windows.insert(
                        id,
                        workspace.get("active_window_id").and_then(Value::as_u64),
                    );
                    if workspace.get("is_focused").and_then(Value::as_bool) == Some(true) {
                        self.focused_workspace = Some(id);
                    }
                }
            }
        } else if let Some(activated) = event.get("WorkspaceActivated") {
            if activated.get("focused").and_then(Value::as_bool) == Some(true) {
                self.focused_workspace = activated.get("id").and_then(Value::as_u64);
            }
        } else if let Some(changed) = event.get("WorkspaceActiveWindowChanged") {
            if let Some(id) = changed.get("workspace_id").and_then(Value::as_u64) {
                self.active_windows
                    .insert(id, changed.get("active_window_id").and_then(Value::as_u64));
            }
        } else if let Some(overview) = event.get("OverviewOpenedOrClosed") {
            self.is_open = overview.get("is_open").and_then(Value::as_bool);
        }
        // WindowFocusChanged may be null while layer-shell owns keyboard focus.
        // Workspace events still identify the selected native window.
    }
}

fn focused_workspace_window(workspaces: &[Value]) -> Option<u64> {
    workspaces
        .iter()
        .find(|ws| ws.get("is_focused").and_then(Value::as_bool) == Some(true))?
        .get("active_window_id")?
        .as_u64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_follows_workspace_events_even_when_overlay_has_focus() {
        let mut state = OverviewState::default();
        state.update(&json!({"WorkspacesChanged": {"workspaces": [
            {"id": 1, "is_focused": true, "active_window_id": 10},
            {"id": 2, "is_focused": false, "active_window_id": 20}
        ]}}));
        assert_eq!(state.current_window(), Some(10));
        state.update(&json!({"WindowFocusChanged": {"id": null}}));
        state.update(&json!({"WorkspaceActivated": {"id": 2, "focused": false}}));
        assert_eq!(state.current_window(), Some(10));
        state.update(
            &json!({"WorkspaceActiveWindowChanged": {"workspace_id": 2, "active_window_id": 21}}),
        );
        state.update(&json!({"WorkspaceActivated": {"id": 2, "focused": true}}));
        assert_eq!(state.current_window(), Some(21));
        state.update(
            &json!({"WorkspaceActiveWindowChanged": {"workspace_id": 2, "active_window_id": null}}),
        );
        assert_eq!(state.current_window(), None);
        state.update(&json!({"OverviewOpenedOrClosed": {"is_open": false}}));
        assert_eq!(state.is_open, Some(false));
        state.update(&json!({"FutureEvent": {}}));
        assert_eq!(state.is_open, Some(false));
        state.update(&json!({"WorkspacesChanged": {"workspaces": []}}));
        assert_eq!(state.current_window(), None);
    }
}
